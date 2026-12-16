//! The native build serves the local authorization probe or a developer token.
//! Only the wasm build is served to the browser.
#[cfg(not(target_arch = "wasm32"))]
mod assets;
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_arch = "wasm32", test))]
mod probe;
#[cfg(not(target_arch = "wasm32"))]
mod service;
#[cfg(not(target_arch = "wasm32"))]
mod signer;

#[cfg(target_arch = "wasm32")]
fn main() {
    browser::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), &'static str> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command, directory] if command == "local" => {
            service::local(assets::Assets::load(directory.as_ref())?)
        }
        [command, origin, port] if command == "serve-web" => {
            let origin = origin.to_str().ok_or("Expected a canonical HTTPS origin")?;
            signer::validate_origin(origin)?;
            service::serve_web(origin.to_owned(), signer::parse_port(port)?)
        }
        [command, ..] if command == "local" || command == "serve-web" => {
            Err("Expected local DIST_DIRECTORY or serve-web HTTPS_ORIGIN PORT")
        }
        _ => signer::run(&args),
    }
}
