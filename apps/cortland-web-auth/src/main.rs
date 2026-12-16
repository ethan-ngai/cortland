//! The native build prepares a short-lived web developer token offline.
//! Only the wasm build is served to the browser.
#[cfg(target_arch = "wasm32")]
mod browser;
#[cfg(any(target_arch = "wasm32", test))]
mod probe;
#[cfg(not(target_arch = "wasm32"))]
mod signer;

#[cfg(target_arch = "wasm32")]
fn main() {
    browser::start();
}

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), &'static str> {
    signer::run()
}
