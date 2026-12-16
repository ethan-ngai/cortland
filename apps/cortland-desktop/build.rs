use std::env;

fn main() {
    // Only expose profile entry points when the audio dependency also
    // compiled them. Another workspace target can request isolated audio.
    let legacy_account = cfg!(feature = "legacy-account")
        && env::var("DEP_CORTLAND_SPATIAL_LEGACY_ACCOUNT").as_deref() == Ok("true");
    println!("cargo::rustc-check-cfg=cfg(legacy_account)");
    if legacy_account {
        println!("cargo::rustc-cfg=legacy_account");
    }
    let target_os = env::var("CARGO_CFG_TARGET_OS");
    if target_os.as_deref() == Ok("macos")
        && let Ok(library) = env::var("DEP_CORTLAND_SPATIAL_LIBRARY_DIR")
    {
        println!("cargo:rerun-if-env-changed=DEP_CORTLAND_SPATIAL_LIBRARY_DIR");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{library}");
    }
    // Keep the packaging decision with the binary, even after copying or stripping it.
    if target_os.as_deref() == Ok("macos") && !legacy_account {
        let marker = std::path::PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("isolated");
        std::fs::write(&marker, b"1").expect("write isolated session marker");
        println!("cargo:rustc-link-arg=-Wl,-sectcreate,__TEXT,__cort_isolated");
        println!("cargo:rustc-link-arg=-Xlinker");
        println!("cargo:rustc-link-arg={}", marker.display());
    }
    if target_os.as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/Cortland.rc");
        println!("cargo:rerun-if-changed=windows/Cortland.ico");
        embed_resource::compile("windows/Cortland.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Cortland's Windows icon");
    }
}
