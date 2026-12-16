#![cfg(feature = "isolated-session")]

use std::process::Command;

#[test]
fn isolated_launch_accepts_music_links_and_omits_profile_actions() {
    let run = |arg: &str| {
        Command::new(env!("CARGO_BIN_EXE_cortland-desktop"))
            .env_remove("CORTLAND_APPLE_MUSIC_USER_TOKEN")
            .arg(arg)
            .output()
            .unwrap()
    };
    let help = run("--help");
    assert!(help.status.success());
    let usage = String::from_utf8(help.stdout).unwrap();
    assert!(usage.contains("--demo") && usage.contains("MUSIC_URL"));
    assert!(!usage.contains("--connect") && !usage.contains("--check-account"));
    let link = run("https://music.apple.com/us/song/example/123456789");
    let missing = run("--token-session");
    assert!(!link.status.success() && !missing.status.success());
    assert!(String::from_utf8_lossy(&missing.stderr).contains("Music User Token"));
    assert_eq!(link.stderr, missing.stderr);
}
