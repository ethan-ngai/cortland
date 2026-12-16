use std::process::Command;

#[test]
fn isolated_session_requires_subscriber_consent_and_rejects_profile_arguments() {
    for (args, expected) in [
        (vec!["--token-session"], "authRequired"),
        (vec!["--no-lrclib", "--token-session"], "authRequired"),
        (
            vec!["--no-lrclib", "--no-lrclib", "--token-session"],
            "Duplicate --no-lrclib option",
        ),
        (vec!["--edit-playlists", "--token-session"], "authRequired"),
        (vec!["--edit-library", "--token-session"], "authRequired"),
        (
            vec!["--edit-playlists", "--edit-library", "--token-session"],
            "authRequired",
        ),
        (
            vec!["--edit-library", "--edit-library", "--token-session"],
            "Duplicate edit option",
        ),
        #[cfg(all(feature = "saved-profile", not(feature = "isolated-session")))]
        (vec!["--edit-playlists"], "Usage: cortland-services"),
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

#[cfg(any(not(feature = "saved-profile"), feature = "isolated-session"))]
#[test]
fn profile_paths_are_rejected_before_filesystem_access() {
    for args in [vec!["profile"], vec!["profile", "music"]] {
        let output = Command::new(env!("CARGO_BIN_EXE_cortland-services"))
            .args(args)
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(String::from_utf8_lossy(&output.stderr).contains("accepts only --token-session"));
    }
}
