use std::time::Duration;

use crate::{RepeatMode, Track};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum MediaCommand {
    Play,
    Pause,
    Toggle,
    Stop,
    Next,
    Previous,
    SeekTo(Duration),
    SeekBy(f64),
    SetVolume(u8),
    SetShuffle(bool),
    SetRepeat(RepeatMode),
    Raise,
    Quit,
}

pub struct MediaSessionState<'a> {
    pub track: Option<&'a Track>,
    pub artwork_url: Option<&'a str>,
    pub playing: bool,
    pub position: Duration,
    /// Advances on transport discontinuities, including small explicit seeks.
    pub position_epoch: u64,
    pub duration: Duration,
    pub volume: u8,
    pub repeat: RepeatMode,
    pub shuffle: bool,
    pub can_skip: bool,
    pub can_seek: bool,
}
