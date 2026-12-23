use crate::model::{
    ArtistConcert, ArtistPage, ArtistPresentation, CatalogResults, Collection, CollectionKind,
    LyricLine, PlaybackState, SearchResultId, Track,
};
use crate::{
    AlbumDiscovery, AlbumPresentation, LibraryPage, LibrarySection, PlaybackSettings, PlaylistPage,
};
use std::{collections::HashSet, ops::ControlFlow, sync::Arc, time::Duration};
use thiserror::Error;

#[derive(Clone, Debug, Error)]
pub enum CoreError {
    #[error("Apple Music restricts explicit content for this account.")]
    ExplicitRestricted,
    #[error("This item is unavailable in your Apple Music region.")]
    RegionUnavailable,
    #[error("The playlist changed. Reload it before editing again.")]
    PlaylistChanged,
    #[error("Your library changed while loading. Retry to load it from the beginning.")]
    LibraryChanged,
    #[error("Apple Music denied developer access (HTTP {0}). Check the app’s developer token.")]
    DeveloperAccessDenied(u16),
    #[error("authentication required: {0}")]
    AuthRequired(String),
    #[error("Apple Music declined the request (HTTP {0}).")]
    RequestRejected(u16),
    #[error("network request failed: {0}")]
    Network(String),
    #[error("playback backend error: {0}")]
    Playback(String),
    #[error("Could not switch playback format: {0}")]
    PlaybackSwitch(String),
    #[error("settings error: {0}")]
    Settings(String),
    #[error("secret storage error: {0}")]
    SecretStore(String),
    #[error("{0} is unavailable")]
    Unavailable(&'static str),
    #[error("item not found: {0}")]
    NotFound(String),
}

impl CoreError {
    /// Applies only to idempotent reads. A failed mutation may already have taken effect.
    pub fn can_retry_read(&self) -> bool {
        matches!(self, Self::Network(_) | Self::LibraryChanged)
    }
}

pub type CoreResult<T> = Result<T, CoreError>;

pub trait TokenProvider: Send + Sync {
    fn developer_or_web_token(&self) -> CoreResult<String>;
    fn media_user_token(&self) -> CoreResult<Option<String>>;

    /// Check local session lifetime without loading or refreshing credentials.
    /// Providers with no revocable owner remain active.
    fn check_session(&self) -> CoreResult<()> {
        Ok(())
    }

    /// Recheck a rejected developer credential for an idempotent read.
    /// Fixed credentials and providers without renewal keep the original error.
    fn refresh_developer_token(&self, _rejected: &str) -> CoreResult<Option<String>> {
        Ok(None)
    }
}

impl dyn TokenProvider + '_ {
    /// Discard reads that outlive the account, including cache hits and
    /// responses from workers that already had credentials at disconnect.
    pub fn session_read<T>(&self, read: impl FnOnce() -> CoreResult<T>) -> CoreResult<T> {
        self.check_session()?;
        let result = read();
        self.check_session()?;
        result
    }
}

/// Initial collection followed by ordered track batches, including duplicates.
pub enum PlaylistPreview {
    Initial(Box<Collection>),
    Append(Vec<Track>),
}

pub const ARTWORK_RENDITION_SIDES: &[u32] = &[
    48, 64, 80, 96, 112, 128, 144, 176, 224, 240, 288, 352, 384, 480, 544, 640, 720,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LibraryRating {
    Like,
    Dislike,
}

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaylistDetails {
    pub name: String,
    pub description: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_public: Option<bool>,
}

#[derive(Clone, Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaylistEdits {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_public: Option<bool>,
}

impl PlaylistEdits {
    /// The edits that put these fields back to their `current` values.
    pub fn inverse(&self, current: &PlaylistDetails) -> Self {
        Self {
            name: self.name.as_ref().map(|_| current.name.clone()),
            description: self
                .description
                .as_ref()
                .map(|_| current.description.clone()),
            is_public: self.is_public.and(current.is_public),
        }
    }
}

impl From<&Collection> for PlaylistDetails {
    fn from(collection: &Collection) -> Self {
        Self {
            name: collection.title.clone(),
            description: collection.editorial_notes.clone().unwrap_or_default(),
            is_public: collection.playlist_public,
        }
    }
}

impl PlaylistDetails {
    pub fn changes_since(self, previous: &Self) -> Option<PlaylistEdits> {
        let edits = PlaylistEdits {
            name: (self.name != previous.name.trim()).then_some(self.name),
            description: (self.description != previous.description).then_some(self.description),
            is_public: self
                .is_public
                .filter(|public| Some(*public) != previous.is_public),
        };
        (edits.name.is_some() || edits.description.is_some() || edits.is_public.is_some())
            .then_some(edits)
    }
}

pub enum LibraryUpdate {
    Add(SearchResultId),
    Favorite(SearchResultId),
    SetRating(SearchResultId, Option<LibraryRating>),
    SetPlaylistPin {
        id: String,
        pinned: bool,
    },
    ReviseTracks {
        playlist: String,
        draft: Box<crate::PlaylistDraft>,
    },
    AppendTracks {
        snapshot: Option<Vec<crate::PlaylistEntry>>,
        playlist: String,
        tracks: Vec<SearchResultId>,
    },
    EditPlaylist {
        playlist: String,
        previous: PlaylistDetails,
        edits: PlaylistEdits,
    },
    DeletePlaylist {
        playlist: String,
    },
    /// Rewrite the whole track list, but only over the `expected` one.
    ReplaceTracks {
        playlist: String,
        expected: Vec<crate::PlaylistEntry>,
        entries: Vec<crate::PlaylistEntry>,
    },
}

impl LibraryUpdate {
    /// Catalog favorites use a different endpoint from personal library ratings.
    pub fn feedback(item: SearchResultId, rating: Option<LibraryRating>) -> Self {
        if rating == Some(LibraryRating::Like) && !item.is_library_resource() {
            Self::Favorite(item)
        } else {
            Self::SetRating(item, rating)
        }
    }
}

/// Receives the initialization and first media fragment from a still-loading MP4.
pub type ArtworkVideoPreview<'a> = &'a mut dyn FnMut(&[u8]);

pub const DEFAULT_ARTWORK_VIDEO_SIDE: u32 = 486;
pub const HD_ARTWORK_VIDEO_SIZE: (u32, u32) = (1920, 1080);
pub const UHD_ARTWORK_VIDEO_SIZE: (u32, u32) = (3840, 2160);

pub fn artwork_video_dimensions_supported(
    (width, height): (u32, u32),
    (long, short): (u32, u32),
) -> bool {
    width.min(height) > 0 && width.min(height) <= short && width.max(height) <= long
}

pub trait CatalogProvider: Send + Sync {
    fn linked_media(&self, _link: &crate::MusicLink) -> CoreResult<crate::DiscoveryLink> {
        Err(CoreError::Unavailable("Linked media"))
    }

    fn start_station(&self, _id: &str) -> CoreResult<crate::StationStart> {
        Ok(crate::StationStart::ProtectedStream)
    }

    fn station_tracks(&self, _id: &str) -> CoreResult<Vec<crate::Track>> {
        Err(CoreError::Unavailable("Station tracks"))
    }

    fn account_profile(&self) -> CoreResult<Option<crate::AccountProfile>> {
        Ok(None)
    }

    fn discovery(&self, _page: crate::DiscoveryPage) -> CoreResult<crate::DiscoveryFeed> {
        Err(CoreError::Unavailable("Music discovery"))
    }

    /// May publish successively longer prefixes of the final discovery sections while loading.
    fn discovery_progressively(
        &self,
        page: crate::DiscoveryPage,
        _preview: &mut dyn FnMut(Vec<crate::DiscoverySection>),
    ) -> CoreResult<crate::DiscoveryFeed> {
        self.discovery(page)
    }

    /// Warm at most the initial resource for a likely navigation. No pagination or writes.
    fn prefetch_page(&self, _item: &SearchResultId, _personal_playlist: bool) {}

    fn prefetch_library(&self, _section: LibrarySection) {}

    fn prefetch_discovery(&self, _page: crate::DiscoveryPage) {}

    fn fetch_collection(&self, id: &str) -> CoreResult<Collection>;
    /// Control future LRCLIB requests. Embedded lyrics remain available.
    fn set_lrclib_enabled(&self, _enabled: bool) {}

    /// A cache-only identity for lyrics associated with a decoded upload.
    fn upload_revision(&self, _id: &str) -> Option<crate::UploadRevision> {
        None
    }

    fn fetch_lyrics(&self, _track_id: &str) -> CoreResult<Vec<LyricLine>> {
        Err(CoreError::Unavailable("Synced lyrics"))
    }

    /// Publish usable lyrics while a provider is still resolving timing variants.
    fn lyrics_progressively(
        &self,
        track: &Track,
        _publish: &mut (dyn FnMut(&[LyricLine]) + Send),
    ) -> CoreResult<Vec<LyricLine>> {
        self.fetch_lyrics(&track.id)
    }

    fn fetch_collection_of_kind(&self, id: &str, _kind: CollectionKind) -> CoreResult<Collection> {
        self.fetch_collection(id)
    }

    /// A preview with no tracks supplies only a header. A nonempty preview contains
    /// the full ordered track list and may be played while optional links resolve.
    fn fetch_album_progressively(
        &self,
        id: &str,
        _preview: Option<&mut dyn FnMut(Collection)>,
    ) -> CoreResult<Collection> {
        self.fetch_collection_of_kind(id, CollectionKind::Album)
    }

    /// Catalog track IDs highlighted on this album.
    fn fetch_album_popular_tracks(&self, _id: &str) -> CoreResult<HashSet<String>> {
        Ok(HashSet::new())
    }

    fn fetch_album_presentation(&self, id: &str) -> CoreResult<AlbumPresentation> {
        Ok(AlbumPresentation {
            popular_tracks: self.fetch_album_popular_tracks(id)?,
            ..AlbumPresentation::default()
        })
    }

    fn fetch_album_presentation_with_url(
        &self,
        id: &str,
        _web_url: Option<&str>,
    ) -> CoreResult<AlbumPresentation> {
        self.fetch_album_presentation(id)
    }

    fn fetch_album_discovery(&self, _id: &str) -> CoreResult<AlbumDiscovery> {
        Ok(AlbumDiscovery::default())
    }

    /// Signed-in, editable library counterpart of a catalog playlist.
    fn editable_library_playlist_for_catalog(&self, _id: &str) -> CoreResult<Option<Collection>> {
        Ok(None)
    }

    fn fetch_personal_playlists(&self, _publish: &mut dyn FnMut(PlaylistPage)) -> CoreResult<()> {
        Ok(())
    }

    /// Stops publishing when the caller breaks. Paged providers can also stop fetching.
    fn fetch_personal_playlists_while(
        &self,
        publish: &mut dyn FnMut(PlaylistPage) -> ControlFlow<()>,
    ) -> CoreResult<()> {
        let mut status = ControlFlow::Continue(());
        self.fetch_personal_playlists(&mut |page| {
            if status.is_continue() {
                status = publish(page);
            }
        })
    }

    /// Stops a playlist scan when its consumer no longer needs the result.
    fn fetch_personal_playlists_cancellable(
        &self,
        active: &dyn Fn() -> bool,
        publish: &mut dyn FnMut(PlaylistPage) -> ControlFlow<()>,
    ) -> CoreResult<()> {
        if !active() {
            return Ok(());
        }
        let result = self.fetch_personal_playlists_while(&mut |page| {
            if active() {
                publish(page)
            } else {
                ControlFlow::Break(())
            }
        });
        if active() { result } else { Ok(()) }
    }

    /// Returns immediate children of a folder, or of the library root without an ID.
    fn playlist_folder(&self, _id: Option<&str>) -> CoreResult<PlaylistPage> {
        Err(CoreError::Unavailable("Playlist folders"))
    }

    fn pinned_playlists(&self) -> CoreResult<Vec<Collection>> {
        Ok(Vec::new())
    }

    fn playlist_featured_artists(
        &self,
        _catalog_playlist: Option<&str>,
        _artist_ids: &[String],
    ) -> CoreResult<Vec<crate::Artist>> {
        Ok(Vec::new())
    }

    fn playlist_song_candidates(&self, _artist_ids: &[String]) -> CoreResult<Vec<crate::Track>> {
        Err(CoreError::Unavailable("Suggested songs"))
    }

    /// Drop cached subscriber responses before an explicit refresh. Must not perform I/O.
    fn invalidate_library_cache(&self) {}

    /// Pass the opaque continuation from the preceding page unchanged. On
    /// LibraryChanged discard the partial section and start again without a cursor.
    fn fetch_library_page(
        &self,
        _section: LibrarySection,
        _cursor: Option<&str>,
    ) -> CoreResult<LibraryPage> {
        Err(CoreError::Unavailable("Apple Music library"))
    }

    /// Preview the same ordered rows while optional song links are resolved.
    fn fetch_library_page_progressively(
        &self,
        section: LibrarySection,
        cursor: Option<&str>,
        _preview: &mut dyn FnMut(LibraryPage),
    ) -> CoreResult<LibraryPage> {
        self.fetch_library_page(section, cursor)
    }

    fn library_contains(&self, _item: &SearchResultId) -> CoreResult<bool> {
        Err(CoreError::Unavailable("Apple Music library membership"))
    }

    fn library_rating(&self, _item: &SearchResultId) -> CoreResult<Option<LibraryRating>> {
        Err(CoreError::Unavailable("Apple Music ratings"))
    }

    fn create_playlist(
        &self,
        _details: PlaylistDetails,
        _tracks: Vec<SearchResultId>,
    ) -> CoreResult<Collection> {
        Err(CoreError::Unavailable("Creating playlists"))
    }

    fn editable_entries(&self, _id: &str) -> CoreResult<Vec<crate::PlaylistEntry>> {
        Err(CoreError::Unavailable("Playlist editing"))
    }

    fn update_library(&self, _update: LibraryUpdate) -> CoreResult<()> {
        Err(CoreError::Unavailable("Apple Music library actions"))
    }

    fn fetch_personal_playlist(&self, _id: &str) -> CoreResult<Collection> {
        Err(CoreError::Unavailable("Personal playlists"))
    }

    /// Publishes playable tracks during pagination. The result contains the final collection.
    fn fetch_playlist_progressively(
        &self,
        id: &str,
        personal: bool,
        _preview: &mut dyn FnMut(PlaylistPreview),
    ) -> CoreResult<Collection> {
        if personal {
            self.fetch_personal_playlist(id)
        } else {
            self.fetch_collection_of_kind(id, CollectionKind::Playlist)
        }
    }

    fn fetch_artist(&self, _id: &str) -> CoreResult<ArtistPage> {
        Err(CoreError::Unavailable("Artist details"))
    }

    fn artist_concerts(&self, _id: &str) -> CoreResult<Vec<ArtistConcert>> {
        Err(CoreError::Unavailable("Artist concerts"))
    }

    fn artist_presentation(&self, _id: &str) -> CoreResult<ArtistPresentation> {
        Ok(ArtistPresentation::default())
    }

    /// Allows a provider to use the artist URL already returned by its catalog.
    fn artist_presentation_at(
        &self,
        id: &str,
        _web_url: Option<&str>,
    ) -> CoreResult<ArtistPresentation> {
        self.artist_presentation(id)
    }

    /// Returns the silent motion artwork as a fragmented MP4.
    fn artwork_video(&self, _url: &str) -> CoreResult<Arc<Vec<u8>>> {
        Err(CoreError::Unavailable("Motion artwork"))
    }

    /// May publish a complete first fragment while the same file is still downloading.
    fn artwork_video_with_preview(
        &self,
        url: &str,
        _preview: Option<ArtworkVideoPreview<'_>>,
    ) -> CoreResult<Arc<Vec<u8>>> {
        self.artwork_video(url)
    }

    /// Requests motion artwork sized for the view's device-pixel bounds.
    fn artwork_video_for_size(
        &self,
        url: &str,
        _display_size: (u32, u32),
        preview: Option<ArtworkVideoPreview<'_>>,
    ) -> CoreResult<Arc<Vec<u8>>> {
        self.artwork_video_with_preview(url, preview)
    }

    fn similar_artists(&self, id: &str) -> CoreResult<Vec<crate::ArtistRelatedArtist>> {
        self.fetch_artist(id)
            .map(|page| page.artist.related.similar_artists)
    }

    fn artist_song_candidates(&self, id: Option<&str>, name: &str) -> CoreResult<Vec<Track>> {
        self.search(name).map(|results| {
            results
                .tracks
                .into_iter()
                .filter(|track| {
                    id.is_some_and(|id| track.artist_id.as_deref() == Some(id))
                        || track.artist.eq_ignore_ascii_case(name)
                })
                .collect()
        })
    }

    /// Publishes the artist and top songs while the rest of the discography loads.
    fn fetch_artist_progressively(
        &self,
        id: &str,
        _preview: &mut dyn FnMut(ArtistPage),
    ) -> CoreResult<ArtistPage> {
        self.fetch_artist(id)
    }

    fn search(&self, _query: &str) -> CoreResult<CatalogResults> {
        Err(CoreError::Unavailable("Catalog search"))
    }

    /// Stops optional follow-up requests when a preview is superseded.
    fn search_while(
        &self,
        query: &str,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        active().then(|| self.search(query)).transpose()
    }

    fn search_page_while(
        &self,
        _query: &str,
        _cursor: crate::model::SearchCursor,
        _active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        Err(CoreError::Unavailable("Search pagination"))
    }

    fn search_artists(&self, query: &str) -> CoreResult<Vec<crate::Artist>> {
        self.search(query).map(|results| results.artists)
    }

    fn search_library(&self, _query: &str) -> CoreResult<CatalogResults> {
        Ok(CatalogResults::default())
    }

    fn search_library_while(
        &self,
        query: &str,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        active().then(|| self.search_library(query)).transpose()
    }

    /// Publish playable library matches before resolving optional song metadata.
    fn search_library_progressively(
        &self,
        query: &str,
        active: &dyn Fn() -> bool,
        _preview: &mut dyn FnMut(CatalogResults),
    ) -> CoreResult<Option<CatalogResults>> {
        self.search_library_while(query, active)
    }

    fn recording_album(&self, _isrc: &str) -> CoreResult<Option<Collection>> {
        Ok(None)
    }

    fn artwork(&self, _url: &str) -> CoreResult<Vec<u8>> {
        Err(CoreError::Unavailable("Remote artwork"))
    }

    /// Compressed artwork that callers can decode without copying retained bytes.
    fn artwork_shared(&self, url: &str) -> CoreResult<Arc<Vec<u8>>> {
        self.artwork(url).map(Arc::new)
    }

    /// Compressed artwork from the requested locator, preserving its rendition.
    fn artwork_exact(&self, url: &str) -> CoreResult<Arc<Vec<u8>>> {
        self.artwork_shared(url)
    }

    fn artwork_rendition(&self, url: &str, _side: u32) -> String {
        url.to_owned()
    }

    /// Stable in-memory identity for an artwork rendition with a renewable URL.
    fn artwork_identity(&self, url: &str) -> String {
        url.to_owned()
    }

    /// Returns true if the artwork rendition is already available locally without network I/O.
    fn has_cached_artwork(&self, _url: &str) -> bool {
        false
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum PlaybackPreference {
    #[default]
    Automatic,
    Stereo,
    Lossless,
    HiResLossless,
    DolbyAtmos,
}

pub trait PlaybackEngine: Send + Sync {
    fn track_playback(&self) -> crate::TrackPlayback {
        crate::TrackPlayback::Standard
    }

    fn play_track(&mut self, track_id: &str) -> CoreResult<()>;
    /// Decode the opening of the expected next track, or cancel that preparation.
    fn prepare_next_track(&mut self, _track_id: Option<&str>) {}

    fn prepare_transition(&mut self, track_id: Option<&str>, _seconds: u8) {
        self.prepare_next_track(track_id);
    }
    /// Speculatively warms metadata and initial media for an upcoming track.
    fn prefetch_track(&mut self, _track_id: &str) {}
    fn play_broadcast(&mut self, _id: &str, _url: &str) -> CoreResult<()> {
        Err(CoreError::Unavailable("Broadcast playback"))
    }
    fn pause(&mut self) -> CoreResult<()>;
    fn resume(&mut self) -> CoreResult<()>;
    /// Unloads the current track and preserves the output volume.
    fn stop(&mut self) -> CoreResult<()>;
    fn seek(&mut self, position: Duration) -> CoreResult<()>;
    fn set_volume(&mut self, volume: u8) -> CoreResult<()>;
    fn state(&self) -> PlaybackState;

    fn play_track_at(
        &mut self,
        track_id: &str,
        position: Duration,
        playing: bool,
    ) -> CoreResult<()> {
        self.play_track(track_id)?;
        if !playing {
            self.pause()?;
        }
        self.seek(position)
    }

    fn refresh(&mut self) -> CoreResult<PlaybackState> {
        Ok(self.state())
    }

    /// Installs a wake callback for asynchronous transport, format, or error changes.
    /// Engines that return true can be refreshed on wake while their playhead is stationary.
    fn notify_on_state_change(&mut self, _wake: Box<dyn Fn() + Send>) -> bool {
        false
    }

    fn supports_volume(&self) -> bool {
        true
    }

    /// Enumerate routes off the UI thread when the output preferences open.
    fn output_device_query(&self) -> Option<fn() -> Vec<String>> {
        None
    }

    fn set_output_settings(&mut self, _settings: &crate::OutputDspSettings) -> CoreResult<()> {
        Err(CoreError::Unavailable("Stereo output processing"))
    }

    fn set_playback_settings(&mut self, _settings: PlaybackSettings) -> CoreResult<()> {
        Err(CoreError::Unavailable("Playback settings"))
    }

    fn supported_preferences(&self) -> &[PlaybackPreference] {
        &[PlaybackPreference::Automatic]
    }

    fn set_preference(&mut self, preference: PlaybackPreference) -> CoreResult<()> {
        if preference == PlaybackPreference::Automatic {
            Ok(())
        } else {
            Err(CoreError::Unavailable("Selecting this audio format"))
        }
    }
}

pub trait SecretStore: Send + Sync {
    fn get_secret(&self, key: &str) -> CoreResult<Option<String>>;
    fn set_secret(&self, key: &str, value: &str) -> CoreResult<()>;
    fn delete_secret(&self, key: &str) -> CoreResult<()>;
}
