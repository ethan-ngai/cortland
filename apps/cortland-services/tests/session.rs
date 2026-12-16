use std::process::Command;

#[test]
fn isolated_session_requires_subscriber_consent_and_rejects_profile_arguments() {
    for (args, expected) in [
        (vec!["--token-session"], "authRequired"),
        (
            vec!["--token-session", "profile"],
            "Unexpected token session argument",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_cortland-services"))
            .args(args)
            .env("CORTLAND_APPLE_PROFILE_DIR", "profile")
            .env("CORTLAND_APPLE_DEVELOPER_TOKEN", "private-developer")
            .env_remove("CORTLAND_APPLE_MUSIC_USER_TOKEN")
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(error.contains(expected));
        assert!(!error.contains("private-developer"));
    }
}
