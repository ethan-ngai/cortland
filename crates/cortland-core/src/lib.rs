mod catalog;
mod discovery;
pub mod media_session;
pub mod model;
mod music_link;
mod playlist;
pub mod sample;
mod settings;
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
    LyricLine, LyricSpan, LyricSubLine, LyricVocalist, PcmRate, PlaybackCollection,
    PlaybackSession, PlaybackState, QueuePlacement, QueuedTrack, RepeatMode, SearchResultId, Track,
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
pub use traits::{
    CatalogProvider, CoreError, CoreResult, LibraryUpdate, PlaybackEngine, PlaybackPreference,
    PlaylistDetails, PlaylistEdits, PlaylistPreview, SecretStore, TokenProvider,
};

/// Original file tags that Apple's library response can omit.
#[derive(Default)]
pub struct UploadMetadata {
    pub lyrics: Option<String>,
    pub composer: Option<String>,
    pub release_date: Option<String>,
    pub copyright: Option<String>,
}
