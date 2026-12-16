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
#[cfg(all(not(target_arch = "wasm32"), feature = "project-signer"))]
mod signer;

#[cfg(target_arch = "wasm32")]
fn main() {
    browser::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), &'static str> {
    const USAGE: &str = "Expected local DIST_DIRECTORY or serve-web HTTPS_ORIGIN PORT";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command, directory] if command == "local" => {
            service::local(assets::Assets::load(directory.as_ref())?)
        }
        [command, origin, port] if command == "serve-web" => {
            let origin = origin.to_str().ok_or("Expected a canonical HTTPS origin")?;
            validate_origin(origin)?;
            service::serve_web(origin.to_owned(), parse_port(port)?)
        }
        [command, ..] if command == "local" || command == "serve-web" => Err(USAGE),
        #[cfg(feature = "project-signer")]
        _ => signer::run(&args),
        #[cfg(not(feature = "project-signer"))]
        _ => Err(USAGE),
    }
}

#[cfg(not(target_arch = "wasm32"))]
fn parse_port(value: &std::ffi::OsStr) -> Result<u16, &'static str> {
    value
        .to_str()
        .and_then(|s| s.parse().ok())
        .filter(|&port| port != 0)
        .ok_or("Expected a nonzero TCP port")
}

#[cfg(not(target_arch = "wasm32"))]
fn validate_origin(origin: &str) -> Result<(), &'static str> {
    if !url::Url::parse(origin)
        .is_ok_and(|url| url.scheme() == "https" && url.origin().ascii_serialization() == origin)
    {
        return Err("Expected a single canonical HTTPS origin without a trailing slash");
    }
    Ok(())
}
