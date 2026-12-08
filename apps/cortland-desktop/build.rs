use std::env;

fn main() {
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let library = env::var("DEP_CORTLAND_SPATIAL_LIBRARY_DIR").expect("macOS audio bridge");
        println!("cargo:rerun-if-env-changed=DEP_CORTLAND_SPATIAL_LIBRARY_DIR");
        println!("cargo:rustc-link-arg=-Wl,-rpath,@executable_path/../Frameworks");
        println!("cargo:rustc-link-arg=-Wl,-rpath,{library}");
    }
}
