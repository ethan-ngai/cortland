mod catalog;
mod discovery;
pub mod media_session;
pub mod model;
mod music_link;
mod playlist;
pub mod sample;
mod settings;
mod track_playback;
pub mod traits;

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
pub use music_link::MusicLink;
pub use playlist::{PlaylistChange, PlaylistDraft, PlaylistEntry};
pub use sample::{SampleCatalogProvider, SampleLibrary, sample_library};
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

/// Bulk reads may consult the local library or a metadata cache. Only a
/// lyrics request may initiate a separate Cloud Library attachment lookup.
pub trait UploadSource: Send + Sync {
    fn metadata(&self, track: &Track) -> Option<UploadMetadata>;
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
        for (field, fallback) in [
            (&mut self.lyrics, &other.lyrics),
            (&mut self.composer, &other.composer),
            (&mut self.release_date, &other.release_date),
            (&mut self.copyright, &other.copyright),
            (&mut self.album_artist, &other.album_artist),
            (&mut self.genre, &other.genre),
            (&mut self.grouping, &other.grouping),
            (&mut self.comment, &other.comment),
            (&mut self.lyricist, &other.lyricist),
            (&mut self.isrc, &other.isrc),
            (&mut self.track_number, &other.track_number),
            (&mut self.disc_number, &other.disc_number),
            (&mut self.bpm, &other.bpm),
            (&mut self.rating, &other.rating),
        ] {
            if field.is_none() {
                field.clone_from(fallback);
            }
        }
    }
}
