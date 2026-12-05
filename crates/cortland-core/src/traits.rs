use crate::model::{Collection, LyricLine, PlaybackState};
use std::time::Duration;
use thiserror::Error;

#[derive(Debug, Error)]
pub enum CoreError {
    #[error("authentication required: {0}")]
    AuthRequired(String),
    #[error("network request failed: {0}")]
    Network(String),
    #[error("playback backend error: {0}")]
    Playback(String),
    #[error("secret storage error: {0}")]
    SecretStore(String),
    #[error("item not found: {0}")]
    NotFound(String),
}

pub type CoreResult<T> = Result<T, CoreError>;

pub trait TokenProvider: Send + Sync {
    fn developer_or_web_token(&self) -> CoreResult<String>;
    fn media_user_token(&self) -> CoreResult<Option<String>>;
}

pub trait CatalogProvider: Send + Sync {
    fn fetch_collection(&self, id: &str) -> CoreResult<Collection>;
    fn fetch_lyrics(&self, track_id: &str) -> CoreResult<Vec<LyricLine>>;
}

pub trait PlaybackEngine: Send + Sync {
    fn play_track(&mut self, track_id: &str) -> CoreResult<()>;
    fn pause(&mut self) -> CoreResult<()>;
    fn resume(&mut self) -> CoreResult<()>;
    fn seek(&mut self, position: Duration) -> CoreResult<()>;
    fn set_volume(&mut self, volume: u8) -> CoreResult<()>;
    fn state(&self) -> PlaybackState;
}

pub trait SecretStore: Send + Sync {
    fn get_secret(&self, key: &str) -> CoreResult<Option<String>>;
    fn set_secret(&self, key: &str, value: &str) -> CoreResult<()>;
    fn delete_secret(&self, key: &str) -> CoreResult<()>;
}
