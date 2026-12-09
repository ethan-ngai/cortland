fn main() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("macos") {
        return;
    }
    let source = "src/hevc/videotoolbox.c";
    println!("cargo:rerun-if-changed={source}");
    cc::Build::new().file(source).compile("cortland_hevc");
    for framework in ["CoreFoundation", "CoreMedia", "CoreVideo", "VideoToolbox"] {
        println!("cargo:rustc-link-lib=framework={framework}");
    }
}
