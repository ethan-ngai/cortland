use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionKind {
    Album,
    Playlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioQuality {
    Aac256,
    Lossless { sample_rate_hz: u32, bit_depth: u8 },
    HiResLossless { sample_rate_hz: u32, bit_depth: u8 },
    DolbyAtmos,
}

impl AudioQuality {
    pub fn badge_label(&self) -> &'static str {
        match self {
            Self::Aac256 => "AAC",
            Self::Lossless { .. } => "Lossless",
            Self::HiResLossless { .. } => "Hi-Res Lossless",
            Self::DolbyAtmos => "Dolby Atmos",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ArtworkPalette {
    pub dominant_rgb: [u8; 3],
    pub secondary_rgb: [u8; 3],
    pub accent_rgb: [u8; 3],
}

impl Default for ArtworkPalette {
    fn default() -> Self {
        Self {
            dominant_rgb: [184, 78, 86],
            secondary_rgb: [72, 102, 114],
            accent_rgb: [232, 112, 122],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Track {
    pub id: String,
    pub number: u32,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration: Duration,
    pub explicit: bool,
    pub is_popular: bool,
    pub qualities: Vec<AudioQuality>,
    #[serde(default)]
    pub writers: Vec<String>,
}

impl Track {
    pub fn formatted_duration(&self) -> String {
        let total_secs = self.duration.as_secs();
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}:{secs:02}")
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    pub start: Duration,
    pub end: Option<Duration>,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: String,
    pub kind: CollectionKind,
    pub title: String,
    pub subtitle: String,
    pub genre: Option<String>,
    pub release_year: Option<u16>,
    #[serde(default)]
    pub release_date: Option<String>,
    pub editorial_notes: Option<String>,
    pub artwork_url: Option<String>,
    pub palette: ArtworkPalette,
    pub qualities: Vec<AudioQuality>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistTopSong {
    pub id: String,
    pub title: String,
    pub album_title: String,
    pub album_id: String,
    pub release_year: u16,
    pub duration: Duration,
    pub explicit: bool,
    pub track_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistReleaseSummary {
    pub id: String,
    pub title: String,
    pub release_year: u16,
    pub release_date: Option<String>,
    pub track_count: u32,
    pub explicit: bool,
    pub collection_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Artist {
    pub id: String,
    pub name: String,
    pub genre: Option<String>,
    pub origin: Option<String>,
    pub bio: Option<String>,
    pub has_upcoming_concerts: bool,
    pub portrait_id: String,
    pub palette: ArtworkPalette,
    pub latest_release: Option<ArtistReleaseSummary>,
    pub top_songs: Vec<ArtistTopSong>,
    pub albums: Vec<ArtistReleaseSummary>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlaybackState {
    pub current_track_id: Option<String>,
    pub is_playing: bool,
    pub position: Duration,
    pub duration: Duration,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub active_quality: Option<AudioQuality>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_track_duration_with_zero_padded_seconds() {
        let track = Track {
            id: "1".into(),
            number: 1,
            title: "The light in the painting".into(),
            artist: "Lizzy McAlpine".into(),
            album: "Angel".into(),
            duration: Duration::from_secs(225),
            explicit: false,
            is_popular: true,
            qualities: vec![AudioQuality::DolbyAtmos],
            writers: vec!["Lizzy McAlpine".into(), "Mason Stoops".into()],
        };

        assert_eq!(track.formatted_duration(), "3:45");
    }
}
