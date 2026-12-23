mod arrange;
mod catalog;
mod discovery;
pub mod media_session;
pub mod model;
mod music_access;
mod music_link;
mod playlist;
mod playlist_edit;
pub mod sample;
mod selection;
mod settings;
mod track_playback;
pub mod traits;

pub use arrange::{ListPatch, move_block};
pub use catalog::{
    AccountProfile, AlbumDiscovery, CatalogCache, LibraryItem, LibraryPage, LibrarySection,
    PlaylistFolder, PlaylistPage,
};
pub use discovery::{
    DiscoveryFeature, DiscoveryFeed, DiscoveryItem, DiscoveryLayout, DiscoveryLink, DiscoveryMix,
    DiscoveryPage, DiscoverySection, RecommendationKind, RecommendationSubject, StationStart,
};
pub use model::{
    AlbumDetails, AlbumPresentation, Artist, ArtistConcert, ArtistCredit, ArtistPage,
    ArtistPresentation, ArtistRelated, ArtistRelatedArtist, ArtistReleaseSummary, ArtistTopSong,
    ArtworkPalette, AudioQuality, CatalogResults, Collection, CollectionKind, ConcertSchedule,
    LyricBackground, LyricLine, LyricSpan, LyricSubLine, LyricVocalist, PcmRate,
    PlaybackCollection, PlaybackList, PlaybackSession, PlaybackState, QueuePlacement, QueuedTrack,
    RepeatMode, SearchResultId, Track,
};
pub use music_access::MusicAccessCheck;
pub use music_link::MusicLink;
pub use playlist::{PlaylistChange, PlaylistDraft, PlaylistEntry};
pub use playlist_edit::{
    IncomingTrack, PlaylistGap, PlaylistRevision, TrackEdit, TrackEditOutcome,
};
pub use sample::{SampleCatalogProvider, SampleLibrary, sample_library};
pub use selection::{Selection, SelectionGesture};
pub use settings::{
    AccentMode, AppSettings, AppearanceSettings, AtmosMode, AtmosRenderer, CompanionDefaultTab,
    EqPreset, ExplicitContentMode, FavoriteIconStyle, GeneralSettings, IntegrationsSettings,
    KeybindingSettings, LibrarySettings, LibrarySortOrder, LyricAlignment, LyricHighlightMode,
    LyricTextSize, LyricsSettings, NotificationMode, OutputDspSettings, PlaybackBehaviorSettings,
    PlaybackSettings, SearchScope, SettingsSection, Shortcut, SidebarDefaultState, SidebarItem,
    SidebarVisibility, StartupBehavior, StereoQuality, StorageSettings, ThemePreference,
    TrackClickBehavior,
};
pub use track_playback::{LibraryPlayback, TrackPlayback};
pub use traits::{
    CatalogProvider, CoreError, CoreResult, LibraryUpdate, PlaybackEngine, PlaybackPreference,
    PlaylistDetails, PlaylistEdits, PlaylistPreview, SecretStore, TokenProvider,
};

/// An in-memory marker for a completed upload probe. Clones identify the same
/// decoded asset without retaining its tags or exposing its content hash.
#[derive(Clone, Default)]
pub struct UploadRevision(std::sync::Arc<()>);

impl PartialEq for UploadRevision {
    fn eq(&self, other: &Self) -> bool {
        std::sync::Arc::ptr_eq(&self.0, &other.0)
    }
}

impl Eq for UploadRevision {}

/// Bulk reads may consult the local library or a metadata cache. Only a
/// lyrics request may initiate a separate Cloud Library attachment lookup.
pub trait UploadSource: Send + Sync {
    fn metadata(&self, track: &Track) -> Option<UploadMetadata>;
    /// A verified album relationship can locate compilation originals.
    fn metadata_for_album(
        &self,
        track: &Track,
        _album_artist: Option<&str>,
    ) -> Option<UploadMetadata> {
        self.metadata(track)
    }

    /// Cache-only. None until the decoder has inspected the current stream.
    fn revision(&self, _id: &str) -> Option<UploadRevision> {
        None
    }

    fn cloud_lyrics(&self, _track: &Track) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

impl<F: Fn(&Track) -> Option<UploadMetadata> + Send + Sync> UploadSource for F {
    fn metadata(&self, track: &Track) -> Option<UploadMetadata> {
        self(track)
    }
}

/// Original file tags that Apple's library response can omit.
#[derive(Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UploadMetadata {
    pub lyrics: Option<String>,
    pub composer: Option<String>,
    pub release_date: Option<String>,
    pub copyright: Option<String>,
    pub album_artist: Option<String>,
    pub genre: Option<String>,
    pub grouping: Option<String>,
    pub comment: Option<String>,
    pub lyricist: Option<String>,
    pub isrc: Option<String>,
    pub track_number: Option<String>,
    pub disc_number: Option<String>,
    pub bpm: Option<String>,
    pub rating: Option<String>,
}

impl UploadMetadata {
    /// Fill gaps without replacing tags from a verified original. Keep
    /// tag strings intact, including track numbers such as "03/12".
    pub fn fill_missing(&mut self, other: &Self) {
        self.fill_missing_with(other, |_| {});
    }

    /// Report only the wire fields that actually gained a value. Whitespace
    /// alone is not metadata, but preserve significant spacing in lyrics.
    pub fn fill_missing_with(&mut self, other: &Self, mut filled: impl FnMut(&'static str)) {
        for (name, field, fallback) in [
            ("lyrics", &mut self.lyrics, &other.lyrics),
            ("composer", &mut self.composer, &other.composer),
            ("releaseDate", &mut self.release_date, &other.release_date),
            ("copyright", &mut self.copyright, &other.copyright),
            ("albumArtist", &mut self.album_artist, &other.album_artist),
            ("genre", &mut self.genre, &other.genre),
            ("grouping", &mut self.grouping, &other.grouping),
            ("comment", &mut self.comment, &other.comment),
            ("lyricist", &mut self.lyricist, &other.lyricist),
            ("isrc", &mut self.isrc, &other.isrc),
            ("trackNumber", &mut self.track_number, &other.track_number),
            ("discNumber", &mut self.disc_number, &other.disc_number),
            ("bpm", &mut self.bpm, &other.bpm),
            ("rating", &mut self.rating, &other.rating),
        ] {
            if field.as_ref().is_none_or(|s| s.trim().is_empty())
                && let Some(value) = fallback.as_ref().filter(|s| !s.trim().is_empty())
            {
                *field = Some(value.clone());
                filled(name);
            }
        }
    }
}
