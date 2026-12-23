mod album_store;
mod artwork_cache;
mod artwork_motion;
mod catalog;
mod discovery;
mod http;
mod lrclib;
mod lyrics;
mod music_video;
mod response_cache;
mod session;
mod web_token;
mod wire;

pub use catalog::AppleCatalog;
use cortland_core::{CoreError, CoreResult, TokenProvider};
pub use lyrics::embedded::parse as parse_upload_lyrics;
pub use music_video::AppleMusicVideo;
pub use session::{MusicSession, read_with_renewal};
pub use web_token::WebDeveloperToken;
pub use wire::{LibraryUpload, LibraryUploads};

pub struct StaticTokenProvider {
    developer_token: String,
    music_user_token: Option<String>,
}

impl StaticTokenProvider {
    pub fn new(developer_token: String, music_user_token: Option<String>) -> Self {
        Self {
            developer_token,
            music_user_token,
        }
    }
}

impl TokenProvider for StaticTokenProvider {
    fn developer_or_web_token(&self) -> CoreResult<String> {
        if self.developer_token.trim().is_empty() {
            return Err(CoreError::AuthRequired(
                "Set CORTLAND_APPLE_DEVELOPER_TOKEN".into(),
            ));
        }
        Ok(self.developer_token.clone())
    }

    fn media_user_token(&self) -> CoreResult<Option<String>> {
        Ok(self.music_user_token.clone())
    }
}

impl Drop for StaticTokenProvider {
    fn drop(&mut self) {
        use zeroize::Zeroize;
        self.developer_token.zeroize();
        self.music_user_token.zeroize();
    }
}
