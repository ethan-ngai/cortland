use serde::{Deserialize, Serialize};
use std::{collections::HashSet, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum CollectionKind {
    Album,
    Playlist,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AudioQuality {
    Aac256,
    LossyStereo,
    DolbyAudio,
    Lossless {
        sample_rate_hz: Option<u32>,
        bit_depth: Option<u8>,
    },
    HiResLossless {
        sample_rate_hz: Option<u32>,
        bit_depth: Option<u8>,
    },
    DolbyAtmos,
}

impl AudioQuality {
    pub fn badge_label(&self) -> &'static str {
        match self {
            Self::Aac256 => "AAC",
            Self::LossyStereo => "Stereo",
            Self::DolbyAudio => "Dolby Audio",
            Self::Lossless { .. } => "Lossless",
            Self::HiResLossless { .. } => "Hi-Res Lossless",
            Self::DolbyAtmos => "Dolby Atmos",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    /// Explicitly unavailable in this storefront. Missing playback metadata on
    /// unrelated endpoints and transient request failures do not set this flag.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub unavailable: bool,
    /// Apple supplied library playback parameters without a catalog match.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub cloud_upload: bool,
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub web_url: Option<String>,
    pub number: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub disc_number: Option<u32>,
    pub title: String,
    pub artist: String,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artist_credits: Vec<ArtistCredit>,
    pub album: String,
    #[serde(default)]
    pub album_id: Option<String>,
    #[serde(default)]
    pub artwork_url: Option<String>,
    pub duration: Duration,
    pub explicit: bool,
    pub is_popular: bool,
    pub qualities: Vec<AudioQuality>,
    #[serde(default)]
    pub writers: Vec<String>,
}

impl Track {
    pub fn is_playable(&self) -> bool {
        !self.unavailable && (!self.is_library_only() || self.cloud_upload)
    }

    pub fn is_cloud_id(id: &str) -> bool {
        id.strip_prefix("i.").is_some_and(|key| {
            (1..=128).contains(&key.len()) && key.bytes().all(|b| b.is_ascii_alphanumeric())
        })
    }

    /// Library-only tracks cannot use catalog metadata endpoints.
    pub fn is_library_only(&self) -> bool {
        self.id.starts_with("i.")
    }

    pub fn merge_artist_credits(&mut self, credits: &[ArtistCredit]) {
        for credit in credits {
            if let Some(existing) = self
                .artist_credits
                .iter_mut()
                .find(|item| item.id == credit.id)
            {
                if existing.name.is_empty() {
                    existing.name.clone_from(&credit.name);
                }
            } else {
                self.artist_credits.push(credit.clone());
            }
        }
    }

    pub fn disc(&self) -> u32 {
        self.disc_number.unwrap_or(1).max(1)
    }

    pub fn same_recording(&self, other: &Self) -> bool {
        self.id == other.id
            || self
                .isrc
                .as_deref()
                .is_some_and(|code| !code.is_empty() && other.isrc.as_deref() == Some(code))
    }

    pub fn formatted_duration(&self) -> String {
        let total_secs = self.duration.as_secs();
        let mins = total_secs / 60;
        let secs = total_secs % 60;
        format!("{mins}:{secs:02}")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum LyricVocalist {
    #[default]
    Primary,
    Secondary,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricSubLine {
    pub text: String,
    #[serde(default)]
    pub start: Option<Duration>,
    #[serde(default)]
    pub end: Option<Duration>,
    #[serde(default)]
    pub spans: Vec<LyricSpan>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricBackground {
    #[serde(flatten)]
    pub vocal: LyricSubLine,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub romanization: Option<LyricSubLine>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricLine {
    /// Untimed text has no seek target. A synced line can legitimately start at zero.
    #[serde(default)]
    pub untimed: bool,
    /// Document-wide spatial mix calibration. Only the first timed line carries it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spatial_offset_ms: Option<i32>,
    pub start: Duration,
    pub end: Option<Duration>,
    pub text: String,
    #[serde(default)]
    pub spans: Vec<LyricSpan>,
    #[serde(default)]
    pub vocalist: LyricVocalist,
    #[serde(default)]
    pub background: Vec<LyricBackground>,
    #[serde(default)]
    pub romanization: Option<LyricSubLine>,
    #[serde(default)]
    pub translation: Option<String>,
}

impl LyricLine {
    /// A phrase may include trailing silence. Prefer each voice's last timed
    /// span and use its line end only when that voice lacks word timing.
    pub fn vocal_end(&self) -> Option<Duration> {
        let lead = self.spans.iter().map(|span| span.end).max().or(self.end);
        self.background.iter().fold(lead, |end, voice| {
            end.max(
                voice
                    .vocal
                    .spans
                    .iter()
                    .map(|span| span.end)
                    .max()
                    .or(voice.vocal.end),
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LyricSpan {
    /// UTF-8 byte range in the containing line.
    pub range: std::ops::Range<usize>,
    pub start: Duration,
    pub end: Duration,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Collection {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_editable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_public: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_share_url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_catalog_id: Option<String>,
    pub kind: CollectionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub explicit_rating: Option<bool>,
    pub title: String,
    pub subtitle: String,
    #[serde(default)]
    pub artist_id: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artist_credits: Vec<ArtistCredit>,
    pub genre: Option<String>,
    pub release_year: Option<u16>,
    #[serde(default)]
    pub release_date: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub album_details: Option<Box<AlbumDetails>>,
    pub editorial_notes: Option<String>,
    pub artwork_url: Option<String>,
    pub palette: ArtworkPalette,
    pub qualities: Vec<AudioQuality>,
    pub tracks: Vec<Track>,
}

#[derive(Default, Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AlbumDetails {
    #[serde(default)]
    pub compilation: bool,
    pub record_label: Option<String>,
    pub record_label_url: Option<String>,
    pub copyright: Option<String>,
    pub digital_master: bool,
    pub complete: Option<bool>,
    pub upc: Option<String>,
    pub url: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist_url: Option<String>,
    pub additional_genres: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct AlbumPresentation {
    pub popular_tracks: std::collections::HashSet<String>,
    pub motion_url: Option<String>,
}

impl Collection {
    pub fn has_playable_tracks(&self) -> bool {
        self.tracks.iter().any(Track::is_playable)
    }

    pub fn can_edit_playlist(&self) -> bool {
        self.kind == CollectionKind::Playlist && self.playlist_editable == Some(true)
    }

    pub fn is_explicit(&self) -> bool {
        self.kind == CollectionKind::Album && self.explicit_rating == Some(true)
    }

    pub fn sort_album_tracks(&mut self) {
        if self.kind == CollectionKind::Album {
            self.tracks.sort_by_key(|track| {
                let number = (track.number != 0).then_some(track.number);
                (track.disc(), number.is_none(), number)
            });
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistCredit {
    pub id: String,
    pub name: String,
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

impl ArtistTopSong {
    pub fn playback_id(&self) -> &str {
        self.track_id.as_deref().unwrap_or(&self.id)
    }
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
    pub birth_date: Option<String>,
    pub bio: Option<String>,
    pub portrait_id: String,
    #[serde(default)]
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub web_url: Option<String>,
    pub palette: ArtworkPalette,
    pub latest_release: Option<ArtistReleaseSummary>,
    pub top_songs: Vec<ArtistTopSong>,
    pub albums: Vec<ArtistReleaseSummary>,
    #[serde(default)]
    pub singles_and_eps: Vec<ArtistReleaseSummary>,
    #[serde(default)]
    pub related: Box<ArtistRelated>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRelated {
    pub featured_albums: Vec<ArtistReleaseSummary>,
    pub live_albums: Vec<ArtistReleaseSummary>,
    pub compilation_albums: Vec<ArtistReleaseSummary>,
    pub appears_on_albums: Vec<ArtistReleaseSummary>,
    pub similar_artists: Vec<ArtistRelatedArtist>,
    pub featured_playlists: Vec<String>,
    pub top_music_videos: Vec<crate::DiscoveryLink>,
    pub featured_music_videos: Vec<crate::DiscoveryLink>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ArtistRelatedArtist {
    pub id: String,
    pub name: String,
    pub artwork_url: Option<String>,
    #[serde(default)]
    pub web_url: Option<String>,
}

impl Artist {
    pub fn releases(&self) -> impl Iterator<Item = &ArtistReleaseSummary> + Clone {
        self.albums.iter().chain(&self.singles_and_eps)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum RepeatMode {
    #[default]
    Off,
    All,
    One,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueuedTrack {
    pub id: String,
    pub source_index: usize,
    #[serde(default)]
    pub placement: Option<QueuePlacement>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QueuePlacement {
    Next,
    Append,
    AfterSource,
    Last,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackCollection {
    pub id: String,
    pub kind: CollectionKind,
    pub personal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub track: Track,
    pub collection: Option<(PlaybackCollection, usize)>,
}

pub const HISTORY_LIMIT: usize = 200;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackList {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PlaybackSession {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub history: Vec<HistoryEntry>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub history_cursor: Option<usize>,
    pub track_id: String,
    pub position: Duration,
    pub volume: u8,
    pub last_nonzero_volume: u8,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub queue: Vec<QueuedTrack>,
    pub cursor: Option<usize>,
    #[serde(default)]
    pub collection: Option<PlaybackCollection>,
    #[serde(default)]
    pub loading_playlist_queue: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub playlist_queue_loaded: Option<usize>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub queue_pins: Vec<usize>,
    #[serde(default)]
    pub queue_stopped: bool,
    #[serde(default)]
    pub autoplay_cleared: bool,
    #[serde(default)]
    pub queue_collection: Option<PlaybackCollection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queue_list: Option<PlaybackList>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub station_id: Option<String>,
    pub tracks: Vec<Track>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct PlaybackState {
    pub current_track_id: Option<String>,
    pub is_playing: bool,
    #[serde(default)]
    pub is_buffering: bool,
    #[serde(default)]
    pub finished: bool,
    pub position: Duration,
    pub duration: Duration,
    pub volume: u8,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub active_quality: Option<AudioQuality>,
    #[serde(default)]
    pub pcm_rate: Option<PcmRate>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PcmRate {
    pub source_hz: u32,
    pub output_hz: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_collection_rating_applies_only_to_albums() {
        let mut collection = crate::sample::sample_library().default_collection().clone();
        collection.explicit_rating = Some(true);
        assert!(collection.is_explicit());

        collection.kind = CollectionKind::Playlist;
        assert!(!collection.is_explicit());
    }

    #[test]
    fn matches_recordings_across_editions_with_catalog_evidence() {
        let mut original = crate::sample::sample_library().collections()[0].tracks[0].clone();
        let mut deluxe = original.clone();
        deluxe.id = "deluxe".into();
        assert!(!original.same_recording(&deluxe));
        original.isrc = Some("USABC2600001".into());
        deluxe.isrc.clone_from(&original.isrc);
        assert!(original.same_recording(&deluxe));
        deluxe.isrc = Some("USABC2600002".into());
        assert!(!original.same_recording(&deluxe));
        deluxe.id.clone_from(&original.id);
        deluxe.isrc = None;
        assert!(original.same_recording(&deluxe));
    }

    #[test]
    fn formats_track_duration_with_zero_padded_seconds() {
        let track = Track {
            unavailable: false,
            cloud_upload: false,
            id: "1".into(),
            isrc: None,
            web_url: None,
            number: 1,
            disc_number: None,
            title: "The light in the painting".into(),
            artist: "Lizzy McAlpine".into(),
            artist_id: None,
            artist_credits: Vec::new(),
            album: "Angel".into(),
            album_id: None,
            artwork_url: None,
            duration: Duration::from_secs(225),
            explicit: false,
            is_popular: true,
            qualities: vec![AudioQuality::DolbyAtmos],
            writers: vec!["Lizzy McAlpine".into(), "Mason Stoops".into()],
        };

        assert_eq!(track.formatted_duration(), "3:45");
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchCategory {
    Artists,
    Albums,
    Playlists,
    Songs,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchSource {
    Ranked,
    Catalog,
    Library,
}

/// A provider resumes one category without storing URLs, tokens or the search term.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SearchCursor {
    pub category: SearchCategory,
    pub source: SearchSource,
    pub offset: u32,
}

#[derive(Debug, Clone, Default)]
pub struct CatalogResults {
    pub next: Vec<SearchCursor>,
    pub collections: Vec<Collection>,
    pub artists: Vec<Artist>,
    pub tracks: Vec<Track>,
    pub top_results: Vec<SearchResultId>,
    pub library_matches: HashSet<SearchResultId>,
    pub favorite_artist_ids: HashSet<String>,
    pub library_playlist_ids: HashSet<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum SearchResultId {
    Artist(String),
    Album(String),
    Playlist(String),
    Song(String),
    MusicVideo(String),
}

impl CatalogResults {
    pub fn apply_library_prior(&mut self, library: Self) {
        self.favorite_artist_ids.extend(library.favorite_artist_ids);
        self.library_matches.extend(library.library_matches);
        for artist in library.artists {
            self.library_matches
                .insert(SearchResultId::Artist(artist.id.clone()));
        }
        let mut seen: HashSet<_> = self
            .collections
            .iter()
            .map(SearchResultId::collection_match)
            .collect();
        for collection in library.collections {
            self.library_matches
                .insert(SearchResultId::collection(&collection));
            if library.library_playlist_ids.contains(&collection.id)
                && seen.insert(SearchResultId::collection_match(&collection))
            {
                self.collections.push(collection);
            }
        }
        for track in library.tracks {
            self.library_matches.insert(SearchResultId::Song(track.id));
        }
        self.library_playlist_ids
            .extend(library.library_playlist_ids);
    }

    pub fn is_empty(&self) -> bool {
        self.collections.is_empty() && self.artists.is_empty() && self.tracks.is_empty()
    }
}

impl SearchResultId {
    pub fn is_library_resource(&self) -> bool {
        match self {
            Self::Album(id) => id.starts_with("l."),
            Self::Playlist(id) => id.starts_with("p."),
            Self::Artist(id) => id.starts_with("r."),
            Self::Song(id) | Self::MusicVideo(id) => id.starts_with("i."),
        }
    }

    /// Compare library and catalog hits without changing the resource used for edits.
    pub fn collection_match(collection: &Collection) -> Self {
        match &collection.playlist_catalog_id {
            Some(id) => Self::Playlist(id.clone()),
            None => Self::collection(collection),
        }
    }

    pub fn collection(collection: &Collection) -> Self {
        match collection.kind {
            CollectionKind::Album => Self::Album(collection.id.clone()),
            CollectionKind::Playlist => Self::Playlist(collection.id.clone()),
        }
    }
}

#[derive(Debug, Clone)]
pub struct ArtistPage {
    pub artist: Artist,
    pub collections: Vec<Collection>,
    pub tracks: Vec<Track>,
    pub top_songs_complete: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ArtistPresentation {
    pub logo_url: Option<String>,
    pub wide_image: Option<String>,
    pub motion_poster: Option<String>,
    pub motion_url: Option<String>,
    pub concerts: Vec<ArtistConcert>,
    pub bio: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ArtistConcert {
    pub id: String,
    pub city: String,
    pub details: String,
    pub schedule: Option<ConcertSchedule>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ConcertSchedule {
    /// ISO calendar date at the venue, independent of the listener's time zone.
    pub local_date: String,
    pub venue: String,
    pub local_time: String,
}
