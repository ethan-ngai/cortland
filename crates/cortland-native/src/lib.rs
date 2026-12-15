//! Headless Apple Music subscriber services. No sound device or UI is required.
//! Licensed operations stay in the independently installed Apple runtime.
mod auth;
pub mod cloud;
pub mod daap;
mod profile;
pub mod protocol;
mod runtime;
pub mod setup;
mod upload;

pub use auth::{AuthStage, ProfileStatus, SignIn, check_profile, sign_in, sign_in_on_tty};
pub use profile::ProfileTokens;
pub use runtime::{PlaybackRuntime, Runtime, StreamLicense};
pub use upload::{upload_metadata, upload_reader};
