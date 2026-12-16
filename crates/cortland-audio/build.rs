fn main() {
    // Isolation takes precedence when Cargo unifies features across targets.
    let isolated = cfg!(feature = "isolated-session");
    let legacy_account = cfg!(feature = "legacy-account") && !isolated;
    println!("cargo::rustc-check-cfg=cfg(profile_tokens)");
    if cfg!(feature = "profile-tokens") && !isolated {
        println!("cargo::rustc-cfg=profile_tokens");
    }
    println!("cargo::rustc-check-cfg=cfg(legacy_account)");
    if legacy_account {
        println!("cargo::rustc-cfg=legacy_account");
    }
    // The desktop may see a different set of requested features than
    // the shared audio dependency. Export the mode actually compiled.
    println!("cargo::metadata=legacy_account={legacy_account}");
}
