use std::env;

fn main() {
    let target_os = env::var("CARGO_CFG_TARGET_OS");
    if target_os.as_deref() == Ok("macos") {
        let library = env::var("DEP_CORTLAND_SPATIAL_LIBRARY_DIR").expect("macOS audio bridge");
        println!("cargo:rerun-if-env-changed=DEP_CORTLAND_SPATIAL_LIBRARY_DIR");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{library}");
    }
    if target_os.as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=windows/Cortland.rc");
        println!("cargo:rerun-if-changed=windows/Cortland.ico");
        embed_resource::compile("windows/Cortland.rc", embed_resource::NONE)
            .manifest_required()
            .expect("embed Cortland's Windows icon");
    }
}
