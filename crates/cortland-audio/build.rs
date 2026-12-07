fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let bridge = "src/native/macos/spatial.m";
    println!("cargo:rerun-if-changed={bridge}");
    cc::Build::new()
        .file(bridge)
        .flag("-fobjc-arc")
        .compile("cortland_spatial");
    for framework in ["AVFoundation", "CoreAudio", "CoreMedia", "Foundation"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
