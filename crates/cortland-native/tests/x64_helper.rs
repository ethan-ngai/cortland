//! Exercise the actual Rust helper against Native Core's account-free ABI
//! fixture. Build native/x64/mock_sdk.c as a shared library before running.
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io::Write,
    path::Path,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

fn invoke(root: &Path, mode: &str, input: &[Value], vars: &[&str], success: bool) -> Vec<Value> {
    let sdk = std::env::var_os("CORTLAND_TEST_X64_SDK")
        .expect("specify the compiled Native Core mock_sdk.c fixture");
    let mut command = Command::new(env!("CARGO_BIN_EXE_cortland-native-helper"));
    command
        .arg("--client")
        .arg(sdk)
        .arg("--runtime")
        .arg(root)
        .arg("--session")
        .arg(root.join("profile"))
        .args(["--mode", mode]);
    for key in vars {
        command.env(key, "1");
    }
    let mut child = command
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    let mut pipe = child.stdin.take().unwrap();
    for request in input {
        writeln!(pipe, "{request}").unwrap();
    }
    drop(pipe);
    let deadline = Instant::now() + Duration::from_secs(8);
    while child.try_wait().unwrap().is_none() {
        if Instant::now() > deadline {
            let _ = child.kill();
            let _ = child.wait();
            panic!("helper did not exit in {mode}");
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    let output = child.wait_with_output().unwrap();
    assert_eq!(output.status.success(), success, "{mode}");
    assert!(output.stderr.is_empty());
    let stdout = String::from_utf8(output.stdout).unwrap();
    for forbidden in [
        "MOCK_NATIVE_LOG",
        "SYNTHETIC",
        "private_data_must_be_filtered",
        "001234",
        "fixture-secret",
    ] {
        assert!(!stdout.contains(forbidden), "unexpected private output");
    }
    stdout
        .lines()
        .map(|l| serde_json::from_str(l).unwrap())
        .collect()
}

#[test]
fn malformed_arguments_are_redacted_before_sdk_loading() {
    let output = Command::new(env!("CARGO_BIN_EXE_cortland-native-helper"))
        .args(["--mode", "private-value"])
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2));
    let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(reply["reason"], "unknown_mode");
    assert!(!reply.to_string().contains("private-value"));
}

#[test]
#[ignore = "requires the Native Core v0.2.0 synthetic SDK library"]
fn upstream_sdk_lifecycle() {
    let tmp = tempfile::tempdir().unwrap();
    let root = tmp.path();
    for mode in ["selfcheck", "probe", "initialize"] {
        invoke(root, mode, &[], &[], true);
    }
    let preflight = tempfile::tempdir().unwrap();
    invoke(preflight.path(), "auth-preflight", &[], &[], true);
    invoke(preflight.path(), "auth-preflight", &[], &[], false);
    invoke(root, "resume", &[], &[], false);
    let login = json!({"username":"fixture","password":"fixture-secret"});
    let code = json!({"method":"verify-code","challenge":1,"code":"001234"});
    let failed = tempfile::tempdir().unwrap();
    invoke(
        failed.path(),
        "auth",
        &[login.clone(), code.clone()],
        &["MYGO_FIXTURE_NO_TOKENS"],
        false,
    );
    assert!(!failed.path().join("profile/MUSIC_TOKEN").exists());
    let replies = invoke(
        root,
        "auth",
        &[
            login,
            json!({"method":"verify-code","challenge":2,"code":"123456"}),
            code,
        ],
        &[],
        true,
    );
    assert!(replies.iter().any(|r| r["nativeSignInVerified"] == true));
    assert!(root.join("profile/MUSIC_TOKEN").is_file());
    let replies = invoke(
        root,
        "cached-diagnose",
        &[],
        &["MYGO_FIXTURE_CACHED_FAILURE"],
        false,
    );
    assert!(
        replies
            .iter()
            .any(|r| r["externalErrorCode"] == "-9223372036854775808")
    );
    assert!(!replies.iter().any(|r| r["event"] == "twoFactorRequired"));
    let data = STANDARD.encode([0u8; 16]);
    let replies = invoke(
        root,
        "serve",
        &[
            json!({"id":1,"method":"decrypt","data":data}),
            json!({"id":2,"method":"openKey","trackID":"123","uri":"skd://itunes.apple.com/test"}),
            json!({"id":3,"method":"decrypt","data":data}),
            json!({"id":4,"method":"close"}),
        ],
        &[],
        true,
    );
    let replies: Vec<_> = replies.iter().filter(|r| r.get("id").is_some()).collect();
    assert_eq!(replies.len(), 4);
    assert_eq!(replies[0]["ok"], false);
    assert_eq!(replies[1]["ok"], true);
    assert_eq!(replies[2]["data"], STANDARD.encode([0xaa; 16]));
    assert_eq!(replies[3]["ok"], true);
    let replies = invoke(
        root,
        "resume",
        &[],
        &["MYGO_FIXTURE_SHUTDOWN_HANG", "MYGO_FIXTURE_EXIT_HANG"],
        true,
    );
    assert!(replies.iter().any(|r| r["callbacksReset"] == false));
}
