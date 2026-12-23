//! Apple Music JSON-lines service. Writes require explicit opt-in. No sound device or runtime process.
mod library;
mod playlist;
mod presentation;
mod server;
mod upload;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cortland_apple::{AppleCatalog, MusicSession};
use cortland_audio::streaming::StreamConfig;
use cortland_core::{
    CatalogProvider, Collection, CollectionKind, CoreError, CoreResult, DiscoveryPage, LibraryItem,
    LibraryPage, LibrarySection, MusicLink, SearchResultId, StationStart, Track,
    model::{SearchCursor, SearchSource},
    traits::LibraryRating,
};
use cortland_native::{cloud::CloudLibrary, daap::CloudCursor};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use server::serve;
use std::{io, sync::Arc};

#[derive(Deserialize)]
#[serde(
    tag = "method",
    content = "params",
    rename_all = "camelCase",
    deny_unknown_fields
)]
enum Query {
    Hello {},
    Disconnect {},
    Discovery {
        page: DiscoveryPage,
    },
    LibraryContains {
        item: SearchResultId,
    },
    LibraryRating {
        item: SearchResultId,
    },
    UpdateLibrary {
        change: library::Change,
    },
    EditablePlaylist {
        id: String,
    },
    CreatePlaylist(playlist::Create),
    EditPlaylistDetails(playlist::Edit),
    BeginPlaylistEdit {
        id: String,
    },
    CommitPlaylistEdit {
        ticket: String,
        change: playlist::Change,
    },
    PlaylistEntries {
        id: String,
    },
    PlaylistFeaturedArtists {
        id: Option<String>,
        #[serde(default, rename = "artistIds")]
        artist_ids: Vec<String>,
    },
    PlaylistSongCandidates {
        #[serde(rename = "artistIds")]
        artist_ids: Vec<String>,
    },
    ArtistPresentation {
        id: String,
    },
    ArtistConcerts {
        id: String,
    },
    AlbumPresentation {
        id: String,
    },
    AlbumDiscovery {
        id: String,
    },
    AlbumPopularTracks {
        id: String,
    },
    SimilarArtists {
        id: String,
    },
    SearchArtists {
        query: String,
    },
    ArtistSongCandidates {
        id: Option<String>,
        name: String,
    },

    Library {
        section: LibrarySection,
        cursor: Option<String>,
    },
    Search {
        query: String,
        cursor: Option<SearchCursor>,
    },
    SearchLibrary {
        query: String,
        cursor: Option<SearchCursor>,
    },
    Album {
        id: String,
    },
    Artist {
        id: String,
    },
    Playlist {
        id: String,
    },
    PersonalPlaylist {
        id: String,
    },
    PlaylistFolder {
        id: Option<String>,
    },
    PinnedPlaylists {},
    LinkedMedia {
        #[serde(deserialize_with = "media_link", rename = "url")]
        link: MusicLink,
    },
    StartStation {
        id: String,
    },
    StationTracks {
        id: String,
    },
    RecordingAlbum {
        isrc: String,
    },
    CloudPlaylists {
        cursor: Option<CloudCursor>,
    },
    CloudSongs {
        playlist: Option<u32>,
        cursor: Option<CloudCursor>,
    },
    CloudAttachment {
        #[serde(rename = "cloudId")]
        cloud_id: std::num::NonZeroU64,
    },
    CloudLyrics {
        id: String,
    },
    CloudArtwork {
        id: String,
    },
    LibraryUploads {
        cursor: Option<String>,
        limit: Option<u8>,
    },
    LibraryUpload {
        id: String,
    },
    UploadDetails(upload::Details),
    CloudMetadata {
        id: String,
    },
    Lyrics {
        id: String,
    },
}

impl Query {
    // Personal upload, Store and write requests keep strict request order.
    // They share per-connection state or depend on an earlier write.
    fn is_catalog_read(&self) -> bool {
        matches!(
            self,
            Self::Discovery { .. }
                | Self::LibraryContains { .. }
                | Self::LibraryRating { .. }
                | Self::Library { .. }
                | Self::Search { .. }
                | Self::SearchLibrary { .. }
                | Self::SearchArtists { .. }
                | Self::SimilarArtists { .. }
                | Self::ArtistSongCandidates { .. }
                | Self::PlaylistFeaturedArtists { .. }
                | Self::PlaylistSongCandidates { .. }
                | Self::Artist { .. }
                | Self::ArtistPresentation { .. }
                | Self::ArtistConcerts { .. }
                | Self::Album { .. }
                | Self::AlbumPresentation { .. }
                | Self::AlbumDiscovery { .. }
                | Self::AlbumPopularTracks { .. }
                | Self::Playlist { .. }
                | Self::PersonalPlaylist { .. }
                | Self::PlaylistFolder { .. }
                | Self::RecordingAlbum { .. }
                | Self::Lyrics { .. }
        )
    }

    fn valid(&self) -> bool {
        match self {
            Self::ArtistPresentation { id } | Self::ArtistConcerts { id } => library::numeric(id),
            Self::AlbumPresentation { id } => {
                library::numeric(id) || library::library_key(id, "l.")
            }
            Self::UpdateLibrary { change } => change.valid(),
            Self::LibraryUploads {
                cursor,
                limit: Some(limit),
            } => cursor.is_none() && (1..=100).contains(limit),
            Self::CreatePlaylist(create) => create.valid(),
            Self::EditPlaylistDetails(edit) => edit.valid(),
            Self::BeginPlaylistEdit { id } => library::library_key(id, "p."),
            Self::StartStation { id } => MusicLink::is_station_id(id),
            Self::Search {
                cursor: Some(cursor),
                ..
            } => cursor.offset > 0 && cursor.source != SearchSource::Library,
            Self::SearchLibrary {
                cursor: Some(cursor),
                ..
            } => cursor.offset > 0 && cursor.source == SearchSource::Library,
            _ => true,
        }
    }
}

fn media_link<'de, D: serde::Deserializer<'de>>(input: D) -> Result<MusicLink, D::Error> {
    let raw = String::deserialize(input)?;
    match MusicLink::parse(&raw) {
        Some(link @ (MusicLink::Station(_) | MusicLink::MusicVideo(_))) => Ok(link),
        _ => Err(serde::de::Error::custom(
            "Expected a station or music video",
        )),
    }
}

// Some broadcast URLs carry playback credentials. Keep all of them
// out of persisted JSON replies, including public station responses.
fn station_result(start: StationStart) -> Value {
    match start {
        StationStart::Tracks(tracks) => json!({"mode":"tracks","tracks":tracks}),
        StationStart::Broadcast(_) => json!({"mode":"broadcast"}),
        StationStart::ProtectedStream => json!({"mode":"protectedStream"}),
    }
}

// Convert each library row once instead of copying a finished JSON tree.
#[derive(Serialize)]
#[serde(untagged)]
enum LibraryRow {
    Song {
        song: Track,
    },
    Artist {
        artist: cortland_core::Artist,
        favorite: bool,
    },
    Collection {
        collection: Collection,
    },
}

#[derive(Serialize)]
struct LibraryRows {
    items: Vec<LibraryRow>,
    next: Option<String>,
}

fn library_rows(page: LibraryPage) -> LibraryRows {
    let items = page
        .items
        .into_iter()
        .map(|item| match item {
            LibraryItem::Song(song) => LibraryRow::Song { song },
            LibraryItem::Artist { artist, favorite } => LibraryRow::Artist { artist, favorite },
            LibraryItem::Collection(collection) => LibraryRow::Collection { collection },
        })
        .collect();
    LibraryRows {
        items,
        next: page.next,
    }
}

fn search_results(results: cortland_core::CatalogResults) -> Value {
    let mut favorites: Vec<_> = results.favorite_artist_ids.into_iter().collect();
    let mut playlists: Vec<_> = results.library_playlist_ids.into_iter().collect();
    favorites.sort_unstable();
    playlists.sort_unstable();
    json!({
        "artists":results.artists, "collections":results.collections, "tracks":results.tracks,
        "next":results.next, "topResults":results.top_results,
        "favoriteArtistIds":favorites, "libraryPlaylistIds":playlists
    })
}

const METHODS: &[&str] = &[
    "hello",
    "disconnect",
    "library",
    "search",
    "searchLibrary",
    "album",
    "artist",
    "playlist",
    "personalPlaylist",
    "playlistFolder",
    "pinnedPlaylists",
    "linkedMedia",
    "startStation",
    "stationTracks",
    "recordingAlbum",
    "libraryUploads",
    "libraryUpload",
    "cloudMetadata",
    "cloudArtwork",
    "cloudPlaylists",
    "cloudSongs",
    "cloudAttachment",
    "cloudLyrics",
    "lyrics",
    "artistPresentation",
    "artistConcerts",
    "albumPresentation",
    "discovery",
    "libraryContains",
    "libraryRating",
    "editablePlaylist",
    "playlistEntries",
    "playlistFeaturedArtists",
    "playlistSongCandidates",
    "albumDiscovery",
    "albumPopularTracks",
    "similarArtists",
    "searchArtists",
    "artistSongCandidates",
    "uploadDetails",
];

struct Services {
    // Dropped together with this connection on disconnect or EOF.
    _session: Option<MusicSession>,
    edit_library: bool,
    editor: Option<playlist::Editor>,
    catalog: Arc<AppleCatalog>,
    uploads: StreamConfig,
    cloud: Arc<CloudLibrary>,
    music: Option<std::path::PathBuf>,
}

impl Services {
    #[cfg(all(feature = "saved-profile", not(feature = "isolated-session")))]
    fn open(profile: &std::path::Path, music: Option<std::path::PathBuf>) -> CoreResult<Self> {
        let tokens = Arc::new(cortland_native::ProfileTokens::load(profile)?);
        let uploads = StreamConfig::uploads(tokens.clone());
        uploads.cloud_library().attach_profile_sync(profile)?;
        Ok(Self::new(AppleCatalog::new(tokens, None), uploads, music))
    }

    fn authorized(session: MusicSession) -> Self {
        let uploads = StreamConfig::uploads(session.tokens());
        let services = Self::new(session.catalog(), uploads, None);
        Self {
            _session: Some(session),
            ..services
        }
    }

    fn new(
        catalog: AppleCatalog,
        uploads: StreamConfig,
        music: Option<std::path::PathBuf>,
    ) -> Self {
        let cloud = uploads.cloud_library();
        let catalog = catalog
            .with_lyrics_locale(cortland_platform::preferred_locale())
            .with_upload_source(cortland_native::upload_reader(
                music.clone(),
                Some(cloud.clone()),
            ));
        Self {
            _session: None,
            edit_library: false,
            editor: None,
            catalog: Arc::new(catalog),
            uploads,
            cloud,
            music,
        }
    }

    fn hello(active: Option<&Self>) -> Value {
        let mut methods = if active.is_some() {
            METHODS.to_vec()
        } else {
            vec!["hello", "disconnect"]
        };
        if active.is_some_and(|service| service.edit_library) {
            methods.push("updateLibrary");
        }
        if active.is_some_and(|service| service.editor.is_some()) {
            methods.extend([
                "createPlaylist",
                "editPlaylistDetails",
                "beginPlaylistEdit",
                "commitPlaylistEdit",
            ]);
        }
        json!({"version":1,"capabilities":{
            "sessionActive":active.is_some(),
            "localMetadata":active.is_some_and(|service| service.music.is_some()),
            "storeReader":active.and_then(|service| service.cloud.store_reader_source())
        },"methods":methods})
    }

    fn handler(self) -> Connection {
        Connection(Some(self))
    }

    fn execute(&mut self, query: Query) -> CoreResult<Value> {
        let catalog = &self.catalog;
        let editor = self
            .editor
            .as_mut()
            .ok_or(CoreError::Unavailable("Playlist editing"));
        Ok(match query {
            Query::Hello {} | Query::Disconnect {} => unreachable!("handled by the connection"),
            Query::UpdateLibrary { change } => {
                if !self.edit_library {
                    return Err(CoreError::Unavailable("Library editing"));
                }
                catalog.update_library(change.update())?;
                Value::Bool(true)
            }
            Query::CreatePlaylist(create) => editor?.create(&**catalog, create)?,
            Query::EditPlaylistDetails(edit) => editor?.edit(&**catalog, edit)?,
            Query::BeginPlaylistEdit { id } => editor?.begin(&**catalog, id)?,
            Query::CommitPlaylistEdit { ticket, change } => {
                editor?.commit(&**catalog, &ticket, change)?
            }
            Query::CloudPlaylists { cursor } => json!(self.cloud.playlists(cursor)?),
            Query::CloudSongs { playlist, cursor } => json!(self.cloud.songs(playlist, cursor)?),
            Query::CloudAttachment { cloud_id } => {
                json!(self.cloud.attachment_lyrics(cloud_id.get())?)
            }
            Query::CloudLyrics { id } => json!(self.cloud.require_cloud_lyrics(&id)?),
            Query::CloudArtwork { id } => self
                .cloud
                .artwork(&id, &**catalog)?
                .map_or(Value::Null, |bytes| {
                    Value::String(STANDARD.encode(bytes.as_slice()))
                }),
            Query::LibraryUpload { id } => json!(self.uploads.library_upload(&id)?),
            Query::UploadDetails(request) => self.upload_details(request)?,
            Query::CloudMetadata { id } => json!(self.cloud.recording(&id)?),
            query => read(catalog, query)?,
        })
    }
}

// Catalog requests that depend on nothing but the shared, internally
// synchronized catalog.
fn read(catalog: &AppleCatalog, query: Query) -> CoreResult<Value> {
    Ok(match query {
        Query::Discovery { page } => json!(catalog.discovery(page)?),
        Query::LibraryContains { item } => {
            // The desktop already knows a library ID belongs to its current snapshot.
            // External callers lack that evidence. Only query catalog membership.
            if item.is_library_resource() {
                return Err(CoreError::Unavailable("A catalog ID is required"));
            }
            json!(catalog.library_contains(&item)?)
        }
        Query::LibraryRating { item } => {
            json!(catalog.library_rating(&item)?.map(|rating| match rating {
                LibraryRating::Like => "like",
                LibraryRating::Dislike => "dislike",
            }))
        }
        Query::EditablePlaylist { id } => {
            json!(catalog.editable_library_playlist_for_catalog(&id)?)
        }
        Query::PlaylistEntries { id } => json!(catalog.editable_entries(&id)?),
        Query::PlaylistFeaturedArtists { id, artist_ids } => {
            json!(catalog.playlist_featured_artists(id.as_deref(), &artist_ids)?)
        }
        Query::PlaylistSongCandidates { artist_ids } => {
            json!(catalog.playlist_song_candidates(&artist_ids)?)
        }
        Query::ArtistPresentation { id } => presentation::artist(catalog.artist_presentation(&id)?),
        Query::ArtistConcerts { id } => json!(catalog.artist_concerts(&id)?),
        Query::AlbumPresentation { id } => {
            presentation::album(catalog.fetch_album_presentation(&id)?)
        }
        Query::AlbumDiscovery { id } => json!(catalog.fetch_album_discovery(&id)?),
        Query::AlbumPopularTracks { id } => {
            let mut tracks: Vec<_> = catalog
                .fetch_album_popular_tracks(&id)?
                .into_iter()
                .collect();
            tracks.sort_unstable();
            json!(tracks)
        }
        Query::SimilarArtists { id } => json!(catalog.similar_artists(&id)?),
        Query::SearchArtists { query } => json!(catalog.search_artists(&query)?),
        Query::ArtistSongCandidates { id, name } => {
            json!(catalog.artist_song_candidates(id.as_deref(), &name)?)
        }
        Query::Library { section, cursor } => {
            json!(library_rows(
                catalog.fetch_library_page(section, cursor.as_deref())?
            ))
        }
        Query::Search {
            query,
            cursor: None,
        } => search_results(catalog.search(&query)?),
        Query::SearchLibrary {
            query,
            cursor: None,
        } => search_results(catalog.search_library(&query)?),
        Query::Search {
            query,
            cursor: Some(cursor),
        }
        | Query::SearchLibrary {
            query,
            cursor: Some(cursor),
        } => {
            let page = catalog
                .search_page_while(&query, cursor, &|| true)?
                .ok_or(CoreError::Unavailable("Search page"))?;
            search_results(page)
        }
        Query::Album { id } => json!(catalog.fetch_collection(&id)?),
        Query::Artist { id } => {
            let page = catalog.fetch_artist(&id)?;
            json!({"artist":page.artist,"collections":page.collections,"tracks":page.tracks,"topSongsComplete":page.top_songs_complete})
        }
        Query::Playlist { id } => {
            json!(catalog.fetch_collection_of_kind(&id, CollectionKind::Playlist)?)
        }
        Query::PersonalPlaylist { id } => json!(catalog.fetch_personal_playlist(&id)?),
        Query::PlaylistFolder { id } => {
            let page = catalog.playlist_folder(id.as_deref())?;
            let folders = page
                .folders
                .iter()
                .map(|f| json!({"id":f.id,"title":f.title}))
                .collect::<Vec<_>>();
            json!({"folders":folders, "title":page.folder_title, "playlists":page.playlists, "favoriteSongsId":page.favorite_songs_id})
        }
        Query::PinnedPlaylists {} => json!(catalog.pinned_playlists()?),
        Query::LinkedMedia { link } => json!(catalog.linked_media(&link)?),
        Query::StartStation { id } => station_result(catalog.start_station(&id)?),
        Query::StationTracks { id } => json!(catalog.station_tracks(&id)?),
        Query::RecordingAlbum { isrc } => json!(catalog.recording_album(&isrc)?),
        Query::LibraryUploads { cursor, limit } => {
            json!(catalog.library_uploads(cursor.as_deref(), limit)?)
        }
        Query::Lyrics { id } => json!(catalog.fetch_lyrics(&id)?),
        Query::Hello {}
        | Query::Disconnect {}
        | Query::UpdateLibrary { .. }
        | Query::CreatePlaylist(_)
        | Query::EditPlaylistDetails(_)
        | Query::BeginPlaylistEdit { .. }
        | Query::CommitPlaylistEdit { .. }
        | Query::CloudPlaylists { .. }
        | Query::CloudSongs { .. }
        | Query::CloudAttachment { .. }
        | Query::CloudLyrics { .. }
        | Query::CloudArtwork { .. }
        | Query::LibraryUpload { .. }
        | Query::UploadDetails(_)
        | Query::CloudMetadata { .. } => unreachable!("handled by the connection"),
    })
}

// One owner for the catalog, its private caches and the Store reader.
// Once released, no request on this pipe can reopen the profile.
struct Connection(Option<Services>);

impl server::Handler for Connection {
    fn execute(&mut self, query: Query) -> CoreResult<Value> {
        match query {
            Query::Disconnect {} => {
                self.0 = None;
                Ok(Value::Bool(true))
            }
            Query::Hello {} => Ok(Services::hello(self.0.as_ref())),
            query => self
                .0
                .as_mut()
                .ok_or_else(|| CoreError::AuthRequired("Apple Music disconnected".into()))?
                .execute(query),
        }
    }

    fn reader(&self, query: &Query) -> Option<server::Reader> {
        let catalog = self.0.as_ref()?.catalog.clone();
        query
            .is_catalog_read()
            .then(|| Box::new(move |query| read(&catalog, query)) as _)
    }
}

fn error_code(error: CoreError) -> &'static str {
    match error {
        CoreError::DeveloperAccessDenied(_) => "developerAccessDenied",
        CoreError::AuthRequired(_) => "authRequired",
        CoreError::NotFound(_) => "notFound",
        CoreError::PlaylistChanged => "playlistChanged",
        CoreError::LibraryChanged => "libraryChanged",
        CoreError::Network(_) => "network",
        CoreError::RequestRejected(_) => "rejected",
        CoreError::RegionUnavailable => "regionUnavailable",
        CoreError::ExplicitRestricted => "explicitRestricted",
        _ => "unavailable",
    }
}

fn main() -> io::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let mut session_args = args.as_slice();
    let mut lrclib_enabled = true;
    let mut edit_library = false;
    let mut edit_playlists = false;
    while let [flag, rest @ ..] = session_args {
        if flag == "--no-lrclib" {
            if !lrclib_enabled {
                return Err(io::Error::other("Duplicate --no-lrclib option"));
            }
            lrclib_enabled = false;
        } else if flag == "--edit-library" && !edit_library {
            edit_library = true;
        } else if flag == "--edit-playlists" && !edit_playlists {
            edit_playlists = true;
        } else if flag == "--edit-library" || flag == "--edit-playlists" {
            return Err(io::Error::other("Duplicate edit option"));
        } else {
            break;
        }
        session_args = rest;
    }
    let mut services = match session_args {
        [flag] if flag == "--token-session" => {
            MusicSession::from_environment().map(Services::authorized)
        }
        [flag, _] if flag == "--token-session" => {
            return Err(io::Error::other("Unexpected token session argument"));
        }
        #[cfg(any(not(feature = "saved-profile"), feature = "isolated-session"))]
        _ => {
            return Err(io::Error::other("This build accepts only --token-session"));
        }
        #[cfg(all(feature = "saved-profile", not(feature = "isolated-session")))]
        _ => match session_args {
            [profile] => Services::open(profile.as_ref(), None),
            [profile, music] => Services::open(profile.as_ref(), Some(music.into())),
            _ => {
                return Err(io::Error::other(
                    "Usage: cortland-services [--no-lrclib] [--edit-library] [--edit-playlists] (--token-session | <profile-dir> [music-dir])",
                ));
            }
        },
    }
    .map_err(|e| io::Error::other(error_code(e)))?;
    services.catalog.set_lrclib_enabled(lrclib_enabled);
    services.edit_library = edit_library;
    services.editor = edit_playlists.then(playlist::Editor::default);
    serve(io::stdin().lock(), io::stdout(), services.handler())
}

#[cfg(test)]
mod tests {
    use super::{
        server::{Handler, filter_urls},
        *,
    };
    use std::io::BufRead;

    // Lets a test inspect the connection after the pipe closes.
    impl Handler for &mut Connection {
        fn execute(&mut self, query: Query) -> CoreResult<Value> {
            (**self).execute(query)
        }

        fn reader(&self, query: &Query) -> Option<server::Reader> {
            (**self).reader(query)
        }
    }

    #[test]
    fn library_writes_require_independent_permission_and_an_active_session() {
        for allowed in [false, true] {
            let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
                String::new(),
                None,
            ));
            let mut service = Services::new(
                AppleCatalog::new(tokens.clone(), None),
                StreamConfig::uploads(tokens),
                None,
            );
            service.edit_library = allowed;
            service.editor = (!allowed).then(playlist::Editor::default);
            let input = br#"{"id":1,"method":"hello"}
{"id":2,"method":"updateLibrary","params":{"change":{"add":{"song":"123"}}}}
{"id":3,"method":"updateLibrary","params":{"change":{"rate":{"item":{"song":"123"}}}}}
{"id":4,"method":"disconnect"}
{"id":5,"method":"hello"}
{"id":6,"method":"updateLibrary","params":{"change":{"pin":{"id":"p.list","pinned":true}}}}
"#;
            let mut output = Vec::new();
            serve(input.as_slice(), &mut output, service.handler()).unwrap();
            let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
                .into_iter()
                .map(Result::unwrap)
                .collect();
            let methods = |i: usize| replies[i]["result"]["methods"].as_array().unwrap();
            assert_eq!(methods(0).iter().any(|m| m == "updateLibrary"), allowed);
            assert_eq!(
                methods(0).iter().any(|m| m == "beginPlaylistEdit"),
                !allowed
            );
            assert_eq!(
                replies[1]["error"]["code"],
                if allowed {
                    "authRequired"
                } else {
                    "unavailable"
                }
            );
            assert_eq!(replies[2]["error"]["code"], "invalid");
            assert!(!methods(4).iter().any(|m| m == "updateLibrary"));
            assert_eq!(replies[5]["error"]["code"], "authRequired");
        }
    }

    #[test]
    fn only_explicit_opt_in_enables_playlist_edits() {
        for editing in [false, true] {
            let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
                String::new(),
                None,
            ));
            let mut services = Services::new(
                AppleCatalog::new(tokens.clone(), None),
                StreamConfig::uploads(tokens),
                None,
            );
            services.editor = editing.then(playlist::Editor::default);
            let input = br#"{"id":1,"method":"hello"}
{"id":2,"method":"commitPlaylistEdit","params":{"ticket":"stale","change":{"up":2}}}
{"id":3,"method":"beginPlaylistEdit","params":{"id":"pl.catalog"}}
{"id":8,"method":"createPlaylist","params":{"name":"Mix"}}
{"id":9,"method":"editPlaylistDetails","params":{"id":"p.list","previous":{"name":"Mix","description":""},"details":{"name":"New","description":""}}}
{"id":4,"method":"disconnect"}
{"id":5,"method":"commitPlaylistEdit","params":{"ticket":"stale","change":{"remove":0}}}
{"id":6,"method":"createPlaylist","params":{"name":"Mix"}}
{"id":7,"method":"editPlaylistDetails","params":{"id":"p.list","previous":{"name":"Mix","description":""},"details":{"name":"New","description":""}}}
"#;
            let mut output = Vec::new();
            serve(input.as_slice(), &mut output, services.handler()).unwrap();
            let replies: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&output)
                .into_iter()
                .map(Result::unwrap)
                .collect();
            for method in [
                "createPlaylist",
                "editPlaylistDetails",
                "beginPlaylistEdit",
                "commitPlaylistEdit",
            ] {
                assert_eq!(
                    replies[0]["result"]["methods"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|m| m == method),
                    editing
                );
            }
            assert_eq!(
                replies[1]["error"]["code"],
                if editing {
                    "playlistChanged"
                } else {
                    "unavailable"
                }
            );
            assert_eq!(replies[2]["error"]["code"], "invalid");
            for reply in &replies[3..5] {
                assert_eq!(
                    reply["error"]["code"],
                    if editing {
                        "authRequired"
                    } else {
                        "unavailable"
                    }
                );
            }
            for reply in &replies[6..9] {
                assert_eq!(reply["error"]["code"], "authRequired");
            }
        }
    }

    #[test]
    fn token_service_contract_without_store_authorization() {
        let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
            String::new(),
            None,
        ));
        let services = Services::new(
            AppleCatalog::new(tokens.clone(), None),
            StreamConfig::uploads(tokens),
            None,
        );
        let requests = br#"{"id":1,"method":"hello"}
{"id":2,"method":"cloudLyrics","params":{"id":"i.example"}}
{"id":3,"method":"cloudAttachment","params":{"cloudId":0}}
{"id":4,"method":"cloudAttachment","params":{"cloudId":42}}
{"id":5,"method":"cloudPlaylists"}"#;
        let mut output = Vec::new();
        serve(requests.as_slice(), &mut output, services.handler()).unwrap();
        let replies: Vec<Value> = output
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        assert_eq!(
            replies,
            [
                json!({"id":1,"ok":true,"result":{"version":1,
                    "capabilities":{"sessionActive":true,"localMetadata":false,"storeReader":null},"methods":[
                    "hello","disconnect","library","search","searchLibrary","album","artist","playlist",
                    "personalPlaylist","playlistFolder","pinnedPlaylists","linkedMedia","startStation","stationTracks",
                    "recordingAlbum","libraryUploads","libraryUpload","cloudMetadata","cloudArtwork","cloudPlaylists",
                    "cloudSongs","cloudAttachment","cloudLyrics","lyrics",
                    "artistPresentation","artistConcerts","albumPresentation",
                    "discovery","libraryContains","libraryRating","editablePlaylist","playlistEntries","playlistFeaturedArtists","playlistSongCandidates","albumDiscovery","albumPopularTracks","similarArtists","searchArtists","artistSongCandidates","uploadDetails"
                ]}}),
                json!({"id":2,"ok":false,"error":{"code":"authRequired"}}),
                json!({"id":3,"ok":false,"error":{"code":"invalid"}}),
                json!({"id":4,"ok":false,"error":{"code":"authRequired"}}),
                json!({"id":5,"ok":false,"error":{"code":"authRequired"}}),
            ]
        );
    }

    #[test]
    fn disconnect_drops_all_account_readers_before_the_next_command() {
        let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
            "private".into(),
            Some("private".into()),
        ));
        let uploads = StreamConfig::uploads(tokens.clone());
        #[cfg(feature = "saved-profile")]
        uploads
            .cloud_library()
            .attach_profile_sync(std::path::Path::new("missing-profile"))
            .unwrap();
        let weak = Arc::downgrade(&tokens);
        let services = Services::new(
            AppleCatalog::new(tokens, None),
            uploads,
            Some("music".into()),
        );
        let mut handler = services.handler();
        let input = br#"{"id":1,"method":"disconnect","params":{"delete":true}}
{"id":2,"method":"hello"}
{"id":3,"method":"disconnect"}
{"id":4,"method":"hello"}
{"id":5,"method":"uploadDetails","params":{"id":"i.test"}}
{"id":6,"method":"lyrics","params":{"id":"i.test"}}
{"id":7,"method":"disconnect"}"#;
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, &mut handler).unwrap();
        assert!(weak.upgrade().is_none());
        assert!(!String::from_utf8_lossy(&output).contains("private"));
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(replies[0]["error"]["code"], "invalid");
        assert_eq!(replies[1]["result"]["capabilities"]["sessionActive"], true);
        assert_eq!(replies[2]["result"], true);
        assert_eq!(
            replies[3]["result"],
            json!({"version":1,"methods":["hello","disconnect"],
            "capabilities":{"sessionActive":false,"localMetadata":false,"storeReader":null}})
        );
        for reply in &replies[4..6] {
            assert_eq!(reply["error"]["code"], "authRequired");
        }
        assert_eq!(replies[6]["result"], true);
    }

    #[cfg(feature = "saved-profile")]
    #[test]
    fn discovery_reports_sources_even_before_the_profile_exists() {
        let tokens = Arc::new(cortland_apple::StaticTokenProvider::new(
            String::new(),
            None,
        ));
        let uploads = StreamConfig::uploads(tokens.clone());
        uploads
            .cloud_library()
            .attach_profile_sync(std::path::Path::new("missing-profile"))
            .unwrap();
        let service = Services::new(
            AppleCatalog::new(tokens, None),
            uploads,
            Some("music".into()),
        );
        let reply = service.handler().execute(Query::Hello {}).unwrap();
        assert_eq!(
            reply["capabilities"],
            json!({"sessionActive":true,"localMetadata":true,"storeReader":"profile"})
        );
    }

    #[test]
    fn cloud_only_lyrics_distinguishes_missing_authorization_from_missing_text() {
        let input = br#"{"id":1,"method":"cloudLyrics","params":{"id":"i.test"}}
{"id":2,"method":"cloudLyrics","params":{"id":"i.empty"}}"#;
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| match query {
            Query::CloudLyrics { id } if id == "i.test" => {
                Err(CoreError::AuthRequired("private reason".into()))
            }
            Query::CloudLyrics { id } if id == "i.empty" => Ok(Value::Null),
            _ => panic!("unexpected fallback"),
        })
        .unwrap();
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(
            replies,
            [
                json!({"id":1,"ok":false,"error":{"code":"authRequired"}}),
                json!({"id":2,"ok":true,"result":null})
            ]
        );
    }

    #[test]
    fn rejects_unexpected_fields_and_recovers_after_oversized_input() {
        let mut input = vec![b'a'; cortland_native::protocol::MAX_REQUEST_BYTES + 1];
        input.extend_from_slice(
            br#"
{"id":1,"method":"lyrics","params":{"id":"45","token":"private"}}
{"id":2,"method":"hello","params":[]}
{"id":3,"method":"library","params":{"section":"recently_added"}}"#,
        );
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| {
            assert!(matches!(
                query,
                Query::Library {
                    section: LibrarySection::RecentlyAdded,
                    cursor: None
                }
            ));
            Ok(json!(true))
        })
        .unwrap();
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(replies.len(), 4);
        assert!(
            replies[..3]
                .iter()
                .all(|reply| reply["error"]["code"] == "invalid")
        );
        assert_eq!(replies[3], json!({"id":3,"ok":true,"result":true}));
    }

    #[test]
    fn signed_covers_do_not_escape_nested_results() {
        let mut value = json!({"tracks":[{"artwork_url":"https://example.com/cover?token=private","title":"song"}]});
        filter_urls(&mut value);
        assert_eq!(
            value,
            json!({"tracks":[{"artwork_url":null,"title":"song"}]})
        );
    }

    #[test]
    fn search_continuations_are_scoped_numeric_and_round_trip() {
        let input = br#"{"id":1,"method":"search","params":{"query":"a","cursor":{"source":"library","category":"songs","offset":10}}}
{"id":2,"method":"searchLibrary","params":{"query":"a","cursor":{"source":"catalog","category":"songs","offset":25}}}
{"id":3,"method":"search","params":{"query":"a","cursor":{"source":"ranked","category":"songs","offset":0}}}
{"id":4,"method":"search","params":{"query":"a","cursor":{"source":"catalog","category":"songs","offset":1,"url":"private"}}}
{"id":5,"method":"searchLibrary","params":{"query":"a","cursor":{"source":"library","category":"songs","offset":10}}}"#;
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| {
            let Query::SearchLibrary {
                query,
                cursor: Some(cursor),
            } = query
            else {
                panic!("unexpected request");
            };
            assert_eq!(query, "a");
            assert_eq!(cursor.offset, 10);
            Ok(search_results(cortland_core::CatalogResults {
                next: vec![SearchCursor {
                    offset: 20,
                    ..cursor
                }],
                favorite_artist_ids: ["z".into(), "a".into()].into(),
                library_playlist_ids: ["p.mine".into()].into(),
                top_results: vec![SearchResultId::Song("i.test".into())],
                ..Default::default()
            }))
        })
        .unwrap();
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(replies.len(), 5);
        assert!(replies[..4].iter().all(|r| r["error"]["code"] == "invalid"));
        assert_eq!(
            replies[4]["result"],
            json!({
                "artists":[], "collections":[], "tracks":[],
                "next":[{"source":"library","category":"songs","offset":20}],
                "favoriteArtistIds":["a","z"],"libraryPlaylistIds":["p.mine"],
                "topResults":[{"song":"i.test"}]
            })
        );
    }

    #[test]
    fn library_identity_is_typed_and_requires_a_single_resource() {
        let query = |item: Value| {
            serde_json::from_value::<Query>(json!({
                "method":"libraryRating","params":{"item":item}
            }))
        };
        assert!(
            matches!(query(json!({"musicVideo":"42"})), Ok(Query::LibraryRating {
            item: SearchResultId::MusicVideo(id)
        }) if id == "42")
        );
        assert!(query(json!({"artist":"42","song":"43"})).is_err());
        assert!(query(json!({"unknown":"42"})).is_err());
    }

    #[test]
    fn discovery_permissions_and_private_urls_survive_the_service_boundary_safely() {
        let mut output = Vec::new();
        let request = br#"{"id":1,"method":"discovery","params":{"page":"MadeForYou"}}"#;
        serve(request.as_slice(), &mut output, |query| {
            assert!(matches!(
                query,
                Query::Discovery {
                    page: DiscoveryPage::MadeForYou
                }
            ));
            let mix = cortland_core::DiscoveryMix {
                motion_url: Some("https://example.org/private".into()),
                ..Default::default()
            };
            Ok(
                json!({"account_required":true,"incomplete":true,"sections":[
                    {"url":"https://example.org/private","mix":mix},
                    {"url":"https://music.apple.com/us/song/title/42?token=private"}
                ]}),
            )
        })
        .unwrap();
        let reply: Value = serde_json::from_slice(&output).unwrap();
        assert!(!reply.to_string().contains("private"));
        let result = &reply["result"];
        assert_eq!(result["account_required"], true);
        assert_eq!(result["incomplete"], true);
        assert!(result["sections"][0]["url"].is_null());
        assert_eq!(
            result["sections"][1]["url"],
            "https://music.apple.com/song/42"
        );
    }

    #[test]
    fn media_queries_reject_untrusted_destinations_and_hide_stream_urls() {
        let input = br#"{"id":1,"method":"linkedMedia","params":{"url":"https://music.apple.com.evil.test/music-video/42"}}
{"id":2,"method":"linkedMedia","params":{"url":"https://music.apple.com/album/42"}}
{"id":3,"method":"startStation","params":{"id":"ra.42?token=private"}}
{"id":4,"method":"linkedMedia","params":{"url":"https://music.apple.com/us/music-video/example/42?token=private"}}
{"id":5,"method":"linkedMedia","params":{"url":"https://music.apple.com/station/ra.42"}}
{"id":6,"method":"startStation","params":{"id":"ra.42"}}"#;
        let mut output = Vec::new();
        serve(input.as_slice(), &mut output, |query| match query {
            Query::LinkedMedia { link } => Ok(json!(link.canonical_url())),
            Query::StartStation { id } if id == "ra.42" => Ok(station_result(
                StationStart::Broadcast("https://example.org/private".into()),
            )),
            _ => panic!("unexpected media request"),
        })
        .unwrap();
        assert!(!String::from_utf8_lossy(&output).contains("private"));
        let replies: Vec<Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(replies.len(), 6);
        assert!(
            replies[..3]
                .iter()
                .all(|reply| reply["error"]["code"] == "invalid")
        );
        assert_eq!(
            replies[3]["result"],
            "https://music.apple.com/music-video/42"
        );
        assert_eq!(
            replies[4]["result"],
            "https://music.apple.com/station/ra.42"
        );
        assert_eq!(replies[5]["result"], json!({"mode":"broadcast"}));
        assert_eq!(
            station_result(StationStart::ProtectedStream),
            json!({"mode":"protectedStream"})
        );
        let tracks = cortland_core::sample_library().collections()[0]
            .tracks
            .clone();
        assert_eq!(
            station_result(StationStart::Tracks(tracks.clone())),
            json!({"mode":"tracks","tracks":tracks})
        );
    }

    #[test]
    fn provider_failures_are_redacted() {
        let mut output = Vec::new();
        serve(&br#"{"id":7,"method":"hello"}"#[..], &mut output, |_| {
            Err(CoreError::Network("secret".into()))
        })
        .unwrap();
        assert_eq!(
            serde_json::from_slice::<Value>(&output).unwrap(),
            json!({"id":7,"ok":false,"error":{"code":"network"}})
        );
    }
}
