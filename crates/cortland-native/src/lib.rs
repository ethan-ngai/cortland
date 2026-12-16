//! Headless Apple Music subscriber services. No sound device or UI is required.
//! Licensed operations stay in the independently installed Apple runtime.
#[cfg(feature = "legacy-account")]
mod auth;
pub mod cloud;
pub mod daap;
#[cfg(feature = "profile-tokens")]
mod profile;
pub mod protocol;
#[cfg(feature = "playback-runtime")]
mod runtime;
#[cfg(feature = "legacy-account")]
pub mod setup;
mod upload;

#[cfg(feature = "legacy-account")]
pub use auth::{AuthStage, ProfileStatus, SignIn, check_profile, sign_in, sign_in_on_tty};
#[cfg(feature = "profile-tokens")]
pub use profile::ProfileTokens;
#[cfg(feature = "playback-runtime")]
pub use runtime::{PlaybackRuntime, Runtime, StreamLicense};
pub use upload::{upload_metadata, upload_metadata_for_album, upload_reader};
