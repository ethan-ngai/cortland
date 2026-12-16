use std::{env, path::PathBuf};

fn main() {
    // Isolation takes precedence when Cargo unifies features across targets.
    let legacy_account = cfg!(all(
        feature = "legacy-account",
        not(feature = "isolated-session")
    ));
    println!("cargo::rustc-check-cfg=cfg(legacy_account)");
    if legacy_account {
        println!("cargo::rustc-cfg=legacy_account");
    }
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") || cfg!(feature = "rust-spatial") {
        return;
    }
    let bridge = "src/native/macos/spatial.m";
    let output = PathBuf::from(env::var_os("OUT_DIR").expect("Cargo build output"));
    let compiler = cc::Build::new().get_compiler();
    println!("cargo:rerun-if-changed={bridge}");
    let mut command = compiler.to_command();
    command.args([
        "-dynamiclib",
        "-fobjc-arc",
        "-install_name",
        "@rpath/libcortland_spatial.dylib",
        bridge,
    ]);
    for framework in [
        "AudioToolbox",
        "AVFoundation",
        "CoreAudio",
        "CoreMedia",
        "Foundation",
    ] {
        command.args(["-framework", framework]);
    }
    let status = command
        .arg("-o")
        .arg(output.join("libcortland_spatial.dylib"))
        .status()
        .expect("start the macOS audio bridge compiler");
    assert!(status.success(), "build the macOS audio bridge");
    println!("cargo:rustc-link-search=native={}", output.display());
    println!("cargo:rustc-link-lib=dylib=cortland_spatial");
    println!("cargo:rustc-link-arg=-Wl,-rpath,{}", output.display());
    println!("cargo::metadata=library_dir={}", output.display());
}
