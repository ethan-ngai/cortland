//! Headless Apple Music subscriber services. No sound device or UI is required.
//! Licensed operations stay in the independently installed Apple runtime.
mod auth;
pub mod cloud;
mod profile;
mod runtime;

pub use auth::{AuthStage, ProfileStatus, SignIn, check_profile, sign_in};
pub use profile::ProfileTokens;
pub use runtime::{PlaybackRuntime, Runtime, StreamLicense};
