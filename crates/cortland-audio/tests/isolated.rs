#![cfg(feature = "isolated-session")]

use std::{
    io::Write,
    process::{Command, Stdio},
};

#[test]
fn explicit_manifest_runs_without_account_or_profile_commands() {
    let root = tempfile::tempdir().unwrap();
    let manifest = root.path().join("media.json");
    std::fs::write(&manifest, r#"{"1":{"stereo":"one.wav"}}"#).unwrap();
    let player = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_cortland-audio"));
        cmd.current_dir(root.path())
            .env_remove("CORTLAND_APPLE_MUSIC_USER_TOKEN")
            .env_remove("CORTLAND_APPLE_DEVELOPER_TOKEN")
            .env("CORTLAND_APPLE_PROFILE_DIR", root.path());
        cmd
    };
    let mut child = player()
        .arg("serve")
        .arg(&manifest)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(
            br#"{"id":1,"method":"hello"}
{"id":2,"method":"session"}
{"id":3,"method":"close"}
"#,
        )
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success());
    let replies: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&output.stdout)
        .into_iter()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(replies.len(), 3);
    let capabilities = &replies[0]["result"]["capabilities"];
    for key in ["managedAccount", "catalogPlayback", "uploadPlayback"] {
        assert_eq!(capabilities[key], false);
    }
    assert_eq!(replies[1]["error"]["code"], "unsupported");
    assert_eq!(replies[2]["ok"], true);
    for args in [
        ["uploads", "."].as_slice(),
        &["core", ".", "."],
        &["auth", ".", ".", "."],
        &["stream", ".", ".", "."],
    ] {
        let result = player().args(args).output().unwrap();
        assert!(!result.status.success());
        assert!(String::from_utf8_lossy(&result.stderr).contains("Usage: cortland-audio"));
    }
}
