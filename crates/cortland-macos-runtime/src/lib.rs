//! Rust components of the isolated Apple Silicon music runtime host.
//! Adapted from Native Core v0.2.0, native/macos (see LICENSE).
#![cfg(all(target_os = "macos", target_arch = "aarch64"))]

mod formats;
mod indirect;
mod loader;
mod locks;
mod platform;
mod variadic;
