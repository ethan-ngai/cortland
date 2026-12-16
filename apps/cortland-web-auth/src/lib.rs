//! Native host for the Rust/Wasm authorization check. The only information
//! returned to the launcher is the loopback port, before browser consent.
#![cfg(not(target_arch = "wasm32"))]

mod assets;
mod service;
#[cfg(feature = "project-signer")]
mod signer;

use std::{path::Path, time::Duration};

// Never use native session credentials as a browser-visible token.
fn browser_token() -> Result<Option<String>, &'static str> {
    match std::env::var("CORTLAND_WEB_DEVELOPER_TOKEN") {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(_) => Err("Invalid web developer token"),
    }
}

/// Serve a generated page on a fresh IPv4 loopback listener. The callback
/// runs after binding and must return promptly so the browser can connect.
pub fn run_local(
    directory: &Path,
    lifetime: Option<Duration>,
    ready: impl FnOnce(u16) -> Result<(), &'static str>,
) -> Result<(), &'static str> {
    service::local(
        0,
        assets::Assets::load(directory)?,
        browser_token()?,
        lifetime,
        ready,
    )
}

pub fn run_cli() -> Result<(), &'static str> {
    const USAGE: &str = "Expected local DIST_DIRECTORY [PORT] or serve-web HTTPS_ORIGIN PORT";
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    match args.as_slice() {
        [command, directory, ports @ ..] if command == "local" => {
            let port = match ports {
                [] => 0,
                [port] => parse_port(port)?,
                _ => return Err(USAGE),
            };
            service::local(
                port,
                assets::Assets::load(directory.as_ref())?,
                browser_token()?,
                None,
                |port| {
                    println!("http://127.0.0.1:{port}/");
                    Ok(())
                },
            )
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

fn parse_port(value: &std::ffi::OsStr) -> Result<u16, &'static str> {
    value
        .to_str()
        .and_then(|s| s.parse().ok())
        .filter(|&port| port != 0)
        .ok_or("Expected a nonzero TCP port")
}

fn validate_origin(origin: &str) -> Result<(), &'static str> {
    if !url::Url::parse(origin)
        .is_ok_and(|url| url.scheme() == "https" && url.origin().ascii_serialization() == origin)
    {
        return Err("Expected a single canonical HTTPS origin without a trailing slash");
    }
    Ok(())
}
