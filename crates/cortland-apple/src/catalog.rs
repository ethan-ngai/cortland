use crate::{
    album_store::AlbumStore,
    artwork_cache::ArtworkCache,
    response_cache::{CATALOG_TTL, ResponseCache, USER_TTL},
    wire::{Page, Resource, Response},
};
use cortland_core::traits::{
    ArtworkVideoPreview, DEFAULT_ARTWORK_VIDEO_SIDE, LibraryRating, UHD_ARTWORK_VIDEO_SIZE,
};
use cortland_core::{
    AccountProfile, AlbumDiscovery, AlbumPresentation, Artist, ArtistConcert, ArtistCredit,
    ArtistPage, ArtistPresentation, CatalogProvider, CatalogResults, Collection, CollectionKind,
    CoreError, CoreResult, LibraryPage, LibrarySection, LibraryUpdate, PlaylistDetails,
    PlaylistEntry, PlaylistPage, PlaylistPreview, SearchResultId, TokenProvider, Track,
};
use page_reader::PageReader;
use serde::de::DeserializeOwned;
use std::{
    borrow::Cow,
    collections::{HashMap, HashSet},
    io::Read,
    ops::ControlFlow,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    thread::Scope,
    time::Duration,
};
use url::Url;
use zeroize::Zeroizing;

#[path = "artist_presentation.rs"]
mod artist_presentation;
#[path = "library.rs"]
mod library;
#[path = "page_reader.rs"]
mod page_reader;
#[path = "playlist_discovery.rs"]
mod playlist_discovery;
#[path = "search.rs"]
mod search;

pub(crate) const API: &str = "https://api.music.apple.com";
pub(crate) const WEB_API_HOST: &str = "amp-api.music.apple.com";
// JPEG decodes faster and stays smaller at icon sizes on Apple's CDN.
const WEBP_MIN_SIDE: u32 = 144;
const MAX_INITIAL_ARTWORK_CAPACITY: u64 = 2 * 1024 * 1024;
const TRACK_FIELDS: &str = "albumName,artistName,artwork,audioVariants,composerName,contentRating,discNumber,durationInMillis,isrc,name,playParams,trackNumber,url";
pub(crate) const LIBRARY_SONG_LINKS: &str = "catalog,albums,artists";
const LIBRARY_CATALOG_TRACK_FIELDS: &str = "albumName,artistName,artwork,composerName,contentRating,discNumber,durationInMillis,isrc,name,playParams,trackNumber,url";
const LIBRARY_PLAYLIST_TAGS: (&str, &str) = ("extend[library-playlists]", "tags");
const LIBRARY_PLAYLIST_OPTIONS: &[(&str, &str)] = &[LIBRARY_PLAYLIST_TAGS, ("limit", "100")];
const LIBRARY_PIN_OPTIONS: &[(&str, &str)] = &[("meta", "libraryPin")];
const LIBRARY_PINS_PATH: &str = "/v1/me/library/pins";
const MAX_ENRICHED_TRACKS: usize = 4096;
pub(crate) const RESPONSE_LIMIT: u64 = 8 * 1024 * 1024;
const ARTIST_VIEWS: &str = concat!(
    "top-songs,full-albums,singles,latest-release,",
    "featured-albums,live-albums,compilation-albums,appears-on-albums,",
    "similar-artists,featured-playlists,top-music-videos,featured-music-videos"
);

enum LibraryWrite<'a> {
    Post,
    Put,
    // The public API does not expose these playlist writes.
    Web(&'a str, WebPlaylistMethod),
    Delete,
}

enum WebPlaylistMethod {
    Put,
    Patch,
    Delete,
}

const PERSONAL_PLAYLIST_TRACK_OPTIONS: &[(&str, &str)] = &[
    ("include[library-music-videos]", "catalog"),
    ("include[library-songs]", crate::catalog::LIBRARY_SONG_LINKS),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
    ("fields[songs]", LIBRARY_CATALOG_TRACK_FIELDS),
];

const PLAYLIST_TRACK_OPTIONS: &[(&str, &str)] = &[
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
    ("fields[songs]", TRACK_FIELDS),
    ("extend[songs]", "audioVariants"),
];
const ALBUM_TRACK_OPTIONS: &[(&str, &str)] = &[
    // Album credits also need the names of the artists featured on individual tracks.
    ("include[songs]", "artists"),
    ("fields[artists]", "name"),
    ("fields[songs]", TRACK_FIELDS),
    ("extend[songs]", "audioVariants"),
];

#[derive(Clone)]
struct EnrichedTrack {
    isrc: Option<String>,
    web_url: Option<String>,
    artist_id: Option<String>,
    artist_credits: Vec<ArtistCredit>,
    album_id: Option<String>,
    artwork_url: Option<String>,
}

pub struct AppleCatalog {
    upload_reader: Option<Box<dyn cortland_core::UploadSource>>,
    pub(crate) agent: ureq::Agent,
    pub(crate) tokens: Arc<dyn TokenProvider>,
    storefront_override: Option<String>,
    lrclib_enabled: AtomicBool,
    pub(crate) lyrics_locale: String,
    developer_checks: crate::session::DeveloperChecks,
    user_storefront: StorefrontLookup,
    artwork: ArtworkCache,
    pub(crate) responses: Arc<ResponseCache>,
    albums: Option<Arc<AlbumStore>>,
    pub(crate) library_run: Mutex<library::LibraryRun>,
    enriched_tracks: Mutex<HashMap<String, EnrichedTrack>>,
    pub(crate) lyrics_cache: Mutex<HashMap<String, Vec<cortland_core::LyricLine>>>,
}

type StorefrontAttempt = OnceLock<CoreResult<String>>;

#[derive(Default)]
struct StorefrontLookup(Mutex<Arc<StorefrontAttempt>>);

impl StorefrontLookup {
    fn resolve(&self, fetch: impl FnOnce() -> CoreResult<String>) -> CoreResult<String> {
        let attempt = {
            let current = self.0.lock().unwrap();
            if let Some(Ok(storefront)) = current.get() {
                return Ok(storefront.clone());
            }
            current.clone()
        };
        let result = attempt.get_or_init(fetch);
        if result.is_err() {
            let mut current = self.0.lock().unwrap();
            // Waiters keep this result. A later caller can start another attempt.
            if Arc::ptr_eq(&current, &attempt) {
                *current = Arc::default();
            }
        }
        result.clone()
    }
}

impl AppleCatalog {
    pub fn new(tokens: Arc<dyn TokenProvider>, storefront: Option<String>) -> Self {
        Self {
            agent: crate::http::agent(),
            tokens,
            upload_reader: None,
            storefront_override: storefront,
            lrclib_enabled: AtomicBool::new(true),
            lyrics_locale: "en-US".into(),
            developer_checks: Default::default(),
            user_storefront: StorefrontLookup::default(),
            artwork: ArtworkCache::default(),
            responses: Arc::default(),
            albums: None,
            library_run: Mutex::default(),
            enriched_tracks: Mutex::default(),
            lyrics_cache: Mutex::default(),
        }
    }

    /// Only unsigned public artwork can outlive the current subscriber session.
    pub fn can_persist_artwork(location: &str) -> bool {
        Url::parse(location).is_ok_and(|url| {
            url.fragment().is_none() && public_artwork_url(&url) && artwork_limit(&url).is_some()
        })
    }

    pub fn with_lyrics_locale(mut self, locale: String) -> Self {
        self.lyrics_locale = locale;
        self
    }

    pub fn with_upload_metadata(
        self,
        read: impl Fn(&Track) -> Option<cortland_core::UploadMetadata> + Send + Sync + 'static,
    ) -> Self {
        self.with_upload_source(read)
    }

    pub fn with_upload_source(mut self, read: impl cortland_core::UploadSource + 'static) -> Self {
        self.upload_reader = Some(Box::new(read));
        self
    }

    fn library_song_resource(&self, id: &str) -> CoreResult<Resource> {
        if !Track::is_cloud_id(id) {
            return Err(CoreError::Unavailable("Apple library song ID"));
        }
        let token = self.library_token()?;
        let url = Self::library_url(
            &["songs", id],
            &[("include", LIBRARY_SONG_LINKS), ("extend", "inFavorites")],
        );
        let page: Page = self.request(&url, Some(&token))?;
        crate::wire::exact_library_song(page, id)
    }

    pub fn library_upload(&self, id: &str) -> CoreResult<crate::LibraryUpload> {
        self.library_song_resource(id)?.try_into()
    }

    fn supplement_lyrics(
        &self,
        track: &Track,
        lines: &mut Vec<cortland_core::LyricLine>,
    ) -> CoreResult<()> {
        self.tokens.check_session()?;
        if self.lrclib_enabled.load(Ordering::Relaxed) {
            crate::lrclib::supplement(&self.agent, track, lines);
            self.tokens.check_session()?;
        }
        Ok(())
    }

    fn upload_lyrics(
        &self,
        track: &Track,
        album_artist: Option<&str>,
        publish: &mut (dyn FnMut(&[cortland_core::LyricLine]) + Send),
    ) -> CoreResult<Vec<cortland_core::LyricLine>> {
        // Apple's catalog hasLyrics flag says nothing about custom uploads.
        self.tokens.check_session()?;
        let mut text = self
            .upload_reader
            .as_ref()
            .and_then(|reader| reader.metadata_for_album(track, album_artist))
            .and_then(|tags| tags.lyrics)
            .filter(|s| !s.trim().is_empty());
        let mut sync_failure = None;
        if text.is_none()
            && let Some(reader) = &self.upload_reader
        {
            self.tokens.check_session()?;
            match reader.cloud_lyrics(track) {
                Ok(lyrics) => text = lyrics,
                Err(error) => sync_failure = Some(error),
            }
        }
        self.tokens.check_session()?;
        let mut lines = text
            .map(|text| crate::lyrics::embedded::parse(&text, track.duration))
            .unwrap_or_default();
        if !lines.is_empty() {
            if lines.iter().all(|line| line.untimed) {
                return Ok(lines);
            }
            publish(&lines);
        }
        self.supplement_lyrics(track, &mut lines)?;
        if lines.is_empty()
            && let Some(error) = sync_failure
        {
            return Err(error);
        }
        Ok(lines)
    }

    fn upload_tags(&self, track: &Track) -> Option<cortland_core::UploadMetadata> {
        if !track.cloud_upload {
            return None;
        }
        self.upload_reader.as_ref()?.metadata(track)
    }

    pub fn with_artwork_cache(mut self, directory: Option<PathBuf>) -> Self {
        // The directory belongs to one account, so stored pages stay separated too.
        self.albums = directory
            .as_ref()
            .map(|directory| Arc::new(AlbumStore::new(directory.join("albums"))));
        self.artwork.directory = directory;
        self.artwork.enable_async_writes();
        self
    }

    pub(crate) fn download_artwork(&self, url: &Url, limit: u64) -> CoreResult<Vec<u8>> {
        // Artwork requests never carry Apple Music credentials.
        let body = self
            .agent
            .get(url.as_str())
            .call()
            .map_err(map_http_error)?
            .into_body();
        let mut bytes = artwork_body_buffer(&body, limit);
        // The declared length sizes the buffer. The reader still enforces the limit.
        body.into_with_config()
            .limit(limit)
            .reader()
            .read_to_end(&mut bytes)
            .map_err(|_| CoreError::Network("Couldn't read Apple artwork".into()))?;
        Ok(bytes)
    }

    fn account_avatar(&self, url: &Url, limit: u64) -> CoreResult<Arc<Vec<u8>>> {
        // Keep these bytes private even when the profile supplies a public CDN URL.
        self.artwork
            .load(&format!("avatar:{url}"), false, limit, [], || {
                self.download_artwork(url, limit)
            })
    }

    pub(crate) fn storefront(&self) -> CoreResult<String> {
        if let Some(storefront) = &self.storefront_override {
            return Ok(storefront.clone());
        }
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok("us".into());
        };
        self.user_storefront.resolve(|| {
            let url = Url::parse(&format!("{API}/v1/me/storefront")).unwrap();
            let page: Page = self.request(&url, Some(&token))?;
            Ok(first(page, "Apple Music storefront")?.id)
        })
    }

    pub(crate) fn catalog_url(&self, segments: &[&str]) -> CoreResult<Url> {
        let storefront = self.storefront()?;
        let mut url = Url::parse(API).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["v1", "catalog", &storefront])
            .extend(segments);
        Ok(url)
    }

    pub(crate) fn request<T: DeserializeOwned>(
        &self,
        url: &Url,
        music_user_token: Option<&str>,
    ) -> CoreResult<T> {
        self.request_with_timeout(url, music_user_token, None)
    }

    pub(crate) fn request_with_timeout<T: DeserializeOwned>(
        &self,
        url: &Url,
        music_user_token: Option<&str>,
        timeout: Option<Duration>,
    ) -> CoreResult<T> {
        let ttl = if music_user_token.is_some() {
            USER_TTL
        } else {
            CATALOG_TTL
        };
        let albums = self
            .albums
            .as_ref()
            .filter(|_| music_user_token.is_none() && AlbumStore::accepts(url));
        self.tokens.session_read(|| {
            let (mut stale, mut fetched) = (false, false);
            let bytes = self
                .responses
                .get_or_fetch(url.as_str(), music_user_token, ttl, || {
                    if let Some(stored) = albums.and_then(|albums| albums.load(url)) {
                        stale = stored.age >= ttl;
                        return Ok(stored.body);
                    }
                    let body = self.response_body(
                        music_user_token,
                        timeout,
                        &|| true,
                        |developer| {
                            send_get(
                                &self.agent,
                                url.as_str(),
                                developer,
                                music_user_token,
                                timeout,
                            )
                        },
                        |body| body,
                    )?;
                    let bytes = read_response_bytes(body)?;
                    self.tokens.check_session()?;
                    fetched = true;
                    Ok(bytes)
                })?;
            let parsed = self.parse_response(url, music_user_token, &bytes);
            if let Some(albums) = albums {
                if parsed.is_err() {
                    albums.remove(url);
                } else if stale {
                    self.refresh_album(albums, url);
                } else if fetched {
                    let (albums, url) = (albums.clone(), url.clone());
                    // Losing this write only costs a later request.
                    let _ = std::thread::Builder::new()
                        .name("cortland-album-save".into())
                        .spawn(move || albums.save(&url, &bytes));
                }
            }
            parsed
        })
    }

    /// Replace a stored page behind the reader that just used it.
    fn refresh_album(&self, albums: &Arc<AlbumStore>, url: &Url) {
        if !albums.begin_refresh(url) {
            return;
        }
        let (agent, tokens, responses) = (
            self.agent.clone(),
            self.tokens.clone(),
            self.responses.clone(),
        );
        let (store, page) = (albums.clone(), url.clone());
        let refresh = move || {
            let response =
                crate::session::read_with_renewal(tokens.as_ref(), &|| true, |developer| {
                    send_get(&agent, page.as_str(), developer, None, None)
                });
            // An offline or rejected refresh leaves the stored page in place.
            if let Ok(response) = response {
                match response.status().as_u16() {
                    200 => {
                        if let Ok(bytes) = read_response_bytes(response.into_body())
                            && serde_json::from_slice::<Page>(&bytes).is_ok()
                            && tokens.check_session().is_ok()
                        {
                            store.save(&page, &bytes);
                            responses.put(page.as_str(), None, 0, CATALOG_TTL, Arc::new(bytes));
                        }
                    }
                    404 | 410 => {
                        store.remove(&page);
                        responses.remove(page.as_str(), None);
                    }
                    _ => {}
                }
            }
            store.finish_refresh(&page);
        };
        if std::thread::Builder::new()
            .name("cortland-album-refresh".into())
            .spawn(refresh)
            .is_err()
        {
            albums.finish_refresh(url);
        }
    }

    fn parse_response<T: DeserializeOwned>(
        &self,
        url: &Url,
        token: Option<&str>,
        bytes: &Arc<Vec<u8>>,
    ) -> CoreResult<T> {
        serde_json::from_slice(bytes).map_err(|_| {
            self.responses.discard(url.as_str(), token, bytes);
            invalid_response()
        })
    }

    fn request_while<T: DeserializeOwned>(
        &self,
        url: &Url,
        music_user_token: Option<&str>,
        timeout: Option<Duration>,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<T>> {
        if !active() {
            return Ok(None);
        }
        self.tokens.check_session()?;
        let (cached, generation) = self.responses.lookup(url.as_str(), music_user_token);
        if let Some(bytes) = cached {
            return self.parse_response(url, music_user_token, &bytes).map(Some);
        }
        // Headers and body reads block. Leave them on a worker so that a
        // superseded caller returns without waiting for the server.
        let result = self
            .response_body(
                music_user_token,
                timeout,
                active,
                |developer| {
                    let agent = self.agent.clone();
                    let url = url.to_string();
                    let developer = Zeroizing::new(developer.to_owned());
                    let user = music_user_token.map(|token| Zeroizing::new(token.to_owned()));
                    crate::http::run_while(active, move |wanted| {
                        let user = user.as_ref().map(|token| token.as_str());
                        let response = send_get(&agent, &url, &developer, user, timeout)?;
                        Ok(response.map(|body| crate::http::read_body(body, wanted)))
                    })?
                    .unwrap_or_else(|| Err(CoreError::Network("Request superseded".into())))
                },
                // An unreadable error body still reports its HTTP status.
                |bytes| ureq::Body::builder().data(bytes.unwrap_or_default()),
            )
            .and_then(|bytes| bytes.map_err(|_| invalid_response()));
        if !active() {
            return Ok(None);
        }
        self.tokens.check_session()?;
        let bytes = result?;
        let parsed = serde_json::from_slice(&bytes).map_err(|_| invalid_response())?;
        let ttl = if music_user_token.is_some() {
            USER_TTL
        } else {
            CATALOG_TTL
        };
        self.responses.put(
            url.as_str(),
            music_user_token,
            generation,
            ttl,
            Arc::new(bytes),
        );
        Ok(Some(parsed))
    }

    fn response_body<B>(
        &self,
        music_user_token: Option<&str>,
        timeout: Option<Duration>,
        active: &dyn Fn() -> bool,
        send: impl FnMut(&str) -> CoreResult<ureq::http::Response<B>>,
        error_body: impl FnOnce(B) -> ureq::Body,
    ) -> CoreResult<B> {
        let retryable = || timeout.is_none() && active();
        let (response, developer) =
            crate::session::read_with_token(self.tokens.as_ref(), &retryable, send)?;
        if response.status() == 200 {
            return Ok(response.into_body());
        }
        let personalized = music_user_token.is_some();
        let defer = response.headers().contains_key("retry-after");
        let error = read_error(response.map(error_body), personalized);
        if !personalized || defer || !retryable() {
            return Err(error);
        }
        Err(crate::session::diagnose_access(error, || {
            self.developer_checks.check(&developer, || {
                self.tokens
                    .session_read(|| self.check_developer(&developer))
            })
        }))
    }

    // Never use cached catalog successes here. The failed request may have
    // used a different developer token from the one currently configured.
    pub(crate) fn check_developer(&self, developer: &str) -> CoreResult<()> {
        let response = send_get(
            &self.agent,
            cortland_core::MusicAccessCheck::DEVELOPER_URL,
            developer,
            None,
            Some(Duration::from_secs(4)),
        )?;
        if response.status() != 200 {
            return Err(read_error(response, false));
        }
        let bytes = read_response_bytes(response.into_body())?;
        serde_json::from_slice::<serde::de::IgnoredAny>(&bytes)
            .map(|_| ())
            .map_err(|_| invalid_response())
    }

    fn write_library(
        &self,
        segments: &[&str],
        query: Option<(&str, &str)>,
        body: Option<impl serde::Serialize>,
        method: LibraryWrite<'_>,
    ) -> CoreResult<ureq::Body> {
        let user_token = match method {
            LibraryWrite::Web(token, _) => token.to_owned(),
            _ => self.tokens.media_user_token()?.ok_or_else(|| {
                CoreError::AuthRequired("Connect Apple Music to modify your library".into())
            })?,
        };
        let mut url = Url::parse(API).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["v1", "me"])
            .extend(segments);
        route_library_pins(&mut url);
        if matches!(method, LibraryWrite::Web(_, _)) {
            url.set_host(Some(WEB_API_HOST)).unwrap();
        }
        if let Some((name, value)) = query {
            url.query_pairs_mut().append_pair(name, value);
        }
        let token = self.tokens.developer_or_web_token()?;
        let mut request = match method {
            LibraryWrite::Post => self.agent.post(url.as_str()),
            LibraryWrite::Put | LibraryWrite::Web(_, WebPlaylistMethod::Put) => {
                self.agent.put(url.as_str())
            }
            LibraryWrite::Web(_, WebPlaylistMethod::Patch) => self.agent.patch(url.as_str()),
            LibraryWrite::Web(_, WebPlaylistMethod::Delete) => {
                self.agent.delete(url.as_str()).force_send_body()
            }
            LibraryWrite::Delete => self.agent.delete(url.as_str()).force_send_body(),
        }
        .header("Authorization", format!("Bearer {token}"))
        .header("Music-User-Token", &user_token);
        if matches!(method, LibraryWrite::Web(_, _)) {
            request = request
                .header("Origin", "https://music.apple.com")
                .header("Media-User-Token", &user_token)
                .header("Cookie", format!("media-user-token={user_token}"));
        }
        let request = request.config().http_status_as_error(false).build();
        let response = match body {
            Some(body) => request.send_json(body),
            None => request.send_empty(),
        };
        // A transport failure can follow a successful write. Reconciliation
        // must read fresh library state even when the outcome is uncertain.
        self.responses.invalidate_user();
        let response = response.map_err(map_http_error)?;
        if !response.status().is_success() {
            return Err(response_error(response));
        }
        Ok(response.into_body())
    }

    fn get<T: DeserializeOwned>(&self, url: &Url) -> CoreResult<T> {
        self.request(url, None)
    }

    fn resource(&self, segments: &[&str], query: &[(&str, &str)]) -> CoreResult<Resource> {
        let mut url = self.catalog_url(segments)?;
        url.query_pairs_mut().extend_pairs(query.iter().copied());
        first(
            self.get(&url)?,
            segments.last().copied().unwrap_or_default(),
        )
    }

    fn playlist_request(&self, id: &str, personal: bool) -> CoreResult<(Url, Option<String>)> {
        if personal {
            let token = self.tokens.media_user_token()?.ok_or_else(|| {
                CoreError::AuthRequired("Connect Apple Music to view your playlists".into())
            })?;
            return Ok((Self::personal_playlist_url(id), Some(token)));
        }
        // Personalized mixes live in the catalog but belong to the signed-in listener.
        let token = if id.starts_with("pl.pm-") {
            Some(self.tokens.media_user_token()?.ok_or_else(|| {
                CoreError::AuthRequired("Connect Apple Music to view your mixes".into())
            })?)
        } else {
            None
        };
        let mut url = self.catalog_url(&["playlists", id])?;
        url.query_pairs_mut()
            .append_pair("include", "tracks")
            .extend_pairs(PLAYLIST_TRACK_OPTIONS);
        Ok((url, token))
    }

    fn personal_playlist_url(id: &str) -> Url {
        let mut url = Url::parse(API).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["v1", "me", "library", "playlists", id]);
        url.query_pairs_mut()
            .append_pair("include", "tracks,catalog")
            .append_pair("include[playlists]", "tracks")
            .extend_pairs(PERSONAL_PLAYLIST_TRACK_OPTIONS);
        url
    }

    fn album_url(&self, id: &str) -> CoreResult<Url> {
        let mut url = self.catalog_url(&["albums", id])?;
        url.query_pairs_mut()
            .append_pair("include", "artists,tracks,record-labels")
            .append_pair("extend", "audioVariants,artistUrl")
            .extend_pairs(ALBUM_TRACK_OPTIONS);
        Ok(url)
    }

    fn artist_url(&self, id: &str, credits: (&str, &str)) -> CoreResult<Url> {
        let mut url = self.catalog_url(&["artists", id])?;
        url.query_pairs_mut()
            .append_pair("views", ARTIST_VIEWS)
            .append_pair(credits.0, credits.1)
            .append_pair("include[songs]", "artists");
        Ok(url)
    }

    fn warm_first_page(&self, item: &SearchResultId, personal: bool) -> CoreResult<()> {
        let (url, token) = match item {
            SearchResultId::Playlist(id) => self.playlist_request(id, personal)?,
            SearchResultId::Album(id) if id.starts_with("l.") => {
                (Self::library_album_url(id), Some(self.library_token()?))
            }
            SearchResultId::Artist(id) if id.starts_with("r.") => {
                (Self::library_artist_url(id), Some(self.library_token()?))
            }
            SearchResultId::Album(id) => (self.album_url(id)?, None),
            SearchResultId::Artist(id) => {
                (self.artist_url(id, ("include[albums]", "artists"))?, None)
            }
            _ => return Ok(()),
        };
        self.request::<serde::de::IgnoredAny>(&url, token.as_deref())
            .map(|_| ())
    }

    fn editable_playlist(&self, id: &str, include_tracks: bool) -> CoreResult<(Resource, String)> {
        let token = self.library_token()?;
        self.responses.invalidate_user();
        let playlist = if include_tracks {
            first(
                self.request(&Self::personal_playlist_url(id), Some(&token))?,
                id,
            )?
        } else {
            let mut url = Url::parse(API).unwrap();
            url.path_segments_mut()
                .unwrap()
                .extend(["v1", "me", "library", "playlists", id]);
            first(self.request(&url, Some(&token))?, id)?
        };
        if playlist.id != id
            || playlist.kind != "library-playlists"
            || playlist.attributes.can_edit != Some(true)
        {
            return Err(CoreError::Unavailable("Editing this Apple Music playlist"));
        }
        Ok((playlist, token))
    }

    // Consume one catalog slot per raw library entry, including videos and
    // duplicates. The two relationships can have different page boundaries.
    fn playlist_catalog_slots<'scope, 'env>(
        &'env self,
        playlist: &mut Resource,
        library: &Page,
        scope: &'scope Scope<'scope, 'env>,
    ) -> impl Iterator<Item = Resource> + use<'scope, 'env> {
        let page = playlist
            .relationships
            .get_mut("catalog")
            .and_then(|page| page.data.iter_mut().find(|item| item.kind == "playlists"))
            .and_then(|catalog| catalog.relationships.remove("tracks"))
            .unwrap_or_default();
        // Slots mirror raw library rows, so the library's count sizes both.
        let total = page.total().or_else(|| library.total());
        let mut pages = PageReader::new(self, scope, None, PLAYLIST_TRACK_OPTIONS, total);
        if library.next.is_some()
            && let Some(path) = page
                .next
                .as_deref()
                .filter(|path| path.starts_with("/v1/catalog/"))
        {
            pages.start(path);
        }
        let mut entries = page.data.into_iter();
        let mut next = page.next;
        let mut seen = HashSet::new();
        std::iter::from_fn(move || {
            loop {
                if let Some(entry) = entries.next() {
                    return Some(entry);
                }
                let path = next.take()?;
                if !path.starts_with("/v1/catalog/") || !seen.insert(path.clone()) {
                    return None;
                }
                let page = pages.read(&path).ok()?.resolve_resources();
                next = page.next;
                entries = page.data.into_iter();
            }
        })
    }

    fn editable_resources(&self, id: &str) -> CoreResult<(Vec<Resource>, String)> {
        let (mut playlist, token) = self.editable_playlist(id, true)?;
        let page = playlist.relationships.remove("tracks").ok_or_else(|| {
            CoreError::Network("Apple Music did not return the playlist tracks".into())
        })?;
        let raw_tracks = std::thread::scope(|scope| {
            let slots = self.playlist_catalog_slots(&mut playlist, &page, scope);
            let mut raw_tracks =
                self.pages_with_query(page, Some(&token), PERSONAL_PLAYLIST_TRACK_OPTIONS)?;
            attach_playlist_songs(&mut raw_tracks, slots);
            Ok::<_, CoreError>(raw_tracks)
        })?;
        Ok((raw_tracks, token))
    }

    fn replace_tracks(
        &self,
        id: &str,
        expected: &[PlaylistEntry],
        entries: impl Iterator<Item = PlaylistEntry>,
    ) -> CoreResult<()> {
        let (current, token) = self.editable_resources(id)?;
        let current: Vec<_> = current.iter().map(Resource::playlist_entry).collect();
        PlaylistEntry::validate_snapshot(expected, &current)?;
        let entries: Vec<_> = entries.collect();
        if PlaylistEntry::same_order(&current, &entries) {
            return Ok(());
        }
        let body = PlaylistTracks {
            data: entries
                .into_iter()
                .map(|entry| PlaylistTrack {
                    id: entry.id,
                    r#type: entry.kind,
                })
                .collect(),
        };
        self.update_tracks(
            id,
            &[],
            body,
            LibraryWrite::Web(&token, WebPlaylistMethod::Put),
        )
    }

    fn update_tracks(
        &self,
        id: &str,
        prefix: &[PlaylistEntry],
        body: PlaylistTracks,
        method: LibraryWrite<'_>,
    ) -> CoreResult<()> {
        reconcile_tracks(
            prefix,
            &body,
            || {
                self.write_library(
                    &["library", "playlists", id, "tracks"],
                    None,
                    Some(&body),
                    method,
                )
                .map(drop)
            },
            || self.editable_entries(id),
        )
    }

    fn load_playlist<'scope, 'env>(
        &'env self,
        id: &str,
        personal: bool,
        preview: &mut dyn FnMut(PlaylistPreview),
        scope: &'scope Scope<'scope, 'env>,
    ) -> CoreResult<Collection> {
        let (url, token) = self.playlist_request(id, personal)?;
        let mut playlist = first(self.request(&url, token.as_deref())?, id)?;
        let options = if personal {
            PERSONAL_PLAYLIST_TRACK_OPTIONS
        } else {
            PLAYLIST_TRACK_OPTIONS
        };
        let mut page = playlist.relationships.remove("tracks").unwrap_or_default();
        let mut slots = self.playlist_catalog_slots(&mut playlist, &page, scope);
        if personal {
            attach_playlist_songs(&mut page.data, &mut slots);
        }
        let playable = |song: &Resource| {
            if personal || song.kind == "songs" {
                song.playlist_song()
            } else {
                None
            }
        };
        let mut tracks: Vec<_> = page.data.iter().filter_map(playable).collect();
        let mut needs_enrichment = personal && tracks.iter().any(needs_catalog_links);
        if page.next.is_some() || needs_enrichment {
            preview(PlaylistPreview::Initial(Box::new(
                playlist.collection(tracks.clone()),
            )));
        }
        let total = page.total();
        self.visit_continuation(
            (page.next, total),
            token.as_deref(),
            options,
            None,
            |mut page, has_more| {
                if personal {
                    attach_playlist_songs(&mut page, &mut slots);
                }
                let previous_len = tracks.len();
                tracks.extend(page.iter().filter_map(playable));
                let added = &tracks[previous_len..];
                needs_enrichment |= personal && added.iter().any(needs_catalog_links);
                if !added.is_empty() && (has_more || needs_enrichment) {
                    preview(PlaylistPreview::Append(added.to_vec()));
                }
                ControlFlow::Continue(())
            },
        )?;
        if personal {
            self.enrich_library_tracks(&mut tracks);
        }
        Ok(playlist.collection(tracks))
    }

    fn enrich_library_tracks(&self, tracks: &mut [Track]) {
        for track in tracks
            .iter_mut()
            .filter(|t| t.cloud_upload && t.writers.is_empty())
        {
            if let Some(composer) = self.upload_tags(track).and_then(|tags| tags.composer) {
                track.writers.push(composer);
            }
        }
        let mut seen = HashSet::new();
        let mut missing = Vec::new();
        {
            let cached = self.enriched_tracks.lock().unwrap();
            for track in tracks.iter_mut() {
                if !needs_catalog_links(track) {
                    continue;
                }
                if let Some(song) = cached.get(&track.id) {
                    apply_enriched_track(track, song);
                } else if seen.insert(track.id.clone()) {
                    missing.push(track.id.clone());
                }
            }
        }
        if missing.is_empty() {
            return;
        }
        let Ok(base) = self.catalog_url(&["songs"]) else {
            return;
        };
        let chunks: Vec<Vec<String>> = missing.chunks(100).map(|chunk| chunk.to_vec()).collect();
        let fetched: HashMap<String, EnrichedTrack> = if chunks.len() == 1 {
            self.fetch_enriched_chunk(&base, &chunks[0])
        } else {
            std::thread::scope(|scope| {
                let workers: Vec<_> = chunks
                    .iter()
                    .map(|chunk| scope.spawn(|| self.fetch_enriched_chunk(&base, chunk)))
                    .collect();
                let mut merged = HashMap::new();
                for worker in workers {
                    if let Ok(part) = worker.join() {
                        merged.extend(part);
                    }
                }
                merged
            })
        };
        if fetched.is_empty() {
            return;
        }
        {
            let mut cached = self.enriched_tracks.lock().unwrap();
            if cached.len() + fetched.len() > MAX_ENRICHED_TRACKS {
                cached.clear();
            }
            for (id, song) in &fetched {
                cached.insert(id.clone(), song.clone());
            }
        }
        for track in tracks {
            if let Some(song) = fetched.get(&track.id) {
                apply_enriched_track(track, song);
            }
        }
    }

    fn fetch_enriched_chunk(&self, base: &Url, chunk: &[String]) -> HashMap<String, EnrichedTrack> {
        let mut url = base.clone();
        url.query_pairs_mut()
            .append_pair("ids", &chunk.join(","))
            .append_pair("relate", "albums")
            .append_pair("include", "artists")
            .append_pair("fields[artists]", "name")
            .append_pair("fields[songs]", "artistName,isrc,artwork,url");
        let Ok(page) = self.request_with_timeout::<Page>(&url, None, Some(Duration::from_secs(2)))
        else {
            return HashMap::new();
        };
        page.data
            .into_iter()
            .map(|song| {
                let track = song.track();
                (
                    track.id,
                    EnrichedTrack {
                        isrc: track.isrc,
                        web_url: track.web_url,
                        artist_id: track.artist_id,
                        artist_credits: track.artist_credits,
                        album_id: track.album_id,
                        artwork_url: track.artwork_url,
                    },
                )
            })
            .collect()
    }

    fn pages(&self, page: Page, token: Option<&str>) -> CoreResult<Vec<Resource>> {
        self.pages_with_query(page, token, &[])
    }

    fn pages_with_query(
        &self,
        page: Page,
        token: Option<&str>,
        include: &[(&str, &str)],
    ) -> CoreResult<Vec<Resource>> {
        let total = page.total();
        let mut data = page.data;
        drop(page.resources);
        self.visit_continuation((page.next, total), token, include, None, |page, _| {
            data.extend(page);
            ControlFlow::Continue(())
        })?;
        Ok(data)
    }

    fn visit_continuation(
        &self,
        (mut next, total): (Option<String>, Option<u64>),
        token: Option<&str>,
        include: &[(&str, &str)],
        active: Option<&dyn Fn() -> bool>,
        mut visit: impl FnMut(Vec<Resource>, bool) -> ControlFlow<()>,
    ) -> CoreResult<()> {
        if next.is_none() {
            return Ok(());
        }
        std::thread::scope(|scope| {
            let mut pages = PageReader::new(self, scope, token, include, total);
            let mut seen = HashSet::new();
            while let Some(path) = next {
                let allowed = path.starts_with("/v1/catalog/")
                    || (token.is_some() && path.starts_with("/v1/me/library/"));
                if !allowed || !seen.insert(path.clone()) {
                    return Err(CoreError::Network("Invalid Apple Music pagination".into()));
                }
                let page = match active {
                    Some(active) => {
                        let url = continuation_url(&path, include)?;
                        self.request_while(&url, token, None, active)?
                    }
                    None => Some(pages.read(&path)?),
                };
                let Some(page) = page else {
                    break;
                };
                let page = page.resolve_resources();
                next = page.next;
                if visit(page.data, next.is_some()).is_break() {
                    break;
                }
            }
            Ok(())
        })
    }
}

fn send_get(
    agent: &ureq::Agent,
    url: &str,
    developer: &str,
    user: Option<&str>,
    timeout: Option<Duration>,
) -> CoreResult<ureq::http::Response<ureq::Body>> {
    let mut request = agent
        .get(url)
        .header("Authorization", format!("Bearer {developer}"));
    if let Some(token) = user {
        request = request.header("Music-User-Token", token);
    }
    if let Some(timeout) = timeout {
        request = request.config().timeout_global(Some(timeout)).build();
    }
    request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(map_http_error)
}

fn read_response_bytes(body: ureq::Body) -> CoreResult<Vec<u8>> {
    crate::http::read_body(body, &|| true).map_err(|_| invalid_response())
}

fn invalid_response() -> CoreError {
    CoreError::Network("Invalid Apple Music response".into())
}

fn continuation_url(path: &str, options: &[(&str, &str)]) -> CoreResult<Url> {
    let mut url = Url::parse(&format!("{API}{path}"))
        .map_err(|_| CoreError::Network("Invalid Apple Music pagination URL".into()))?;
    route_library_pins(&mut url);
    for &(key, value) in options {
        if !url.query_pairs().any(|(existing, _)| existing == key) {
            url.query_pairs_mut().append_pair(key, value);
        }
    }
    Ok(url)
}

fn route_library_pins(url: &mut Url) {
    // Pins are served by Apple's web API, including its pagination and mutations.
    if url
        .path()
        .strip_prefix(LIBRARY_PINS_PATH)
        .is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
    {
        url.set_host(Some(WEB_API_HOST)).unwrap();
    }
}

fn needs_catalog_links(track: &Track) -> bool {
    if track.is_library_only() {
        return false;
    }
    track.web_url.is_none()
        || track.isrc.is_none()
        || track.artist_credits.is_empty()
        || track
            .artist_credits
            .iter()
            .any(|credit| credit.name.is_empty())
        || track.album_id.is_none()
}

fn apply_enriched_track(track: &mut Track, song: &EnrichedTrack) {
    track.isrc = track.isrc.take().or_else(|| song.isrc.clone());
    track.web_url = track.web_url.take().or_else(|| song.web_url.clone());
    track.artist_id = track.artist_id.take().or_else(|| song.artist_id.clone());
    track.merge_artist_credits(&song.artist_credits);
    track.album_id = track.album_id.take().or_else(|| song.album_id.clone());
    track.artwork_url = track
        .artwork_url
        .take()
        .or_else(|| song.artwork_url.clone());
}

fn append_artist_songs(page: &mut ArtistPage, songs: Vec<Resource>) {
    for song in songs.iter().filter(|song| song.kind == "songs") {
        let mut track = song.track();
        track.is_popular = true;
        page.artist.top_songs.push(song.top_song(&track));
        page.tracks.push(track);
    }
}

fn append_artist_releases(
    releases: &mut Vec<cortland_core::ArtistReleaseSummary>,
    collections: &mut Vec<Collection>,
    albums: Vec<Resource>,
) {
    releases.extend(albums.iter().map(Resource::release));
    collections.extend(albums.iter().map(|album| album.collection(Vec::new())));
}

fn append_related_artist_view(page: &mut ArtistPage, view: &str, resources: Vec<Resource>) {
    let related = &mut page.artist.related;
    let releases = match view {
        "featured-albums" => &mut related.featured_albums,
        "live-albums" => &mut related.live_albums,
        "compilation-albums" => &mut related.compilation_albums,
        "appears-on-albums" => &mut related.appears_on_albums,
        "similar-artists" => {
            related
                .similar_artists
                .extend(named_resources(&resources, "artists").map(Resource::related_artist));
            return;
        }
        "featured-playlists" => {
            for playlist in named_resources(&resources, "playlists") {
                related.featured_playlists.push(playlist.id.clone());
                page.collections.push(playlist.collection(Vec::new()));
            }
            return;
        }
        "top-music-videos" | "featured-music-videos" => {
            let videos = if view == "top-music-videos" {
                &mut related.top_music_videos
            } else {
                &mut related.featured_music_videos
            };
            videos.extend(
                named_resources(&resources, "music-videos").filter_map(Resource::apple_music_link),
            );
            return;
        }
        _ => return,
    };
    for album in named_resources(&resources, "albums") {
        releases.push(album.release());
        page.collections.push(album.collection(Vec::new()));
    }
}

fn named_resources<'a>(
    resources: &'a [Resource],
    kind: &'a str,
) -> impl Iterator<Item = &'a Resource> {
    resources.iter().filter(move |resource| {
        resource.kind == kind && !resource.attributes.name.trim().is_empty()
    })
}

impl AppleCatalog {
    fn album_discovery_from_views(&self, mut album: Resource) -> AlbumDiscovery {
        let take_view = |album: &mut Resource, name: &str| {
            album
                .views
                .remove(name)
                .unwrap_or_default()
                .resolve_resources()
        };
        let appears_on = take_view(&mut album, "appears-on");
        let related_videos = take_view(&mut album, "related-videos");
        let other_versions = take_view(&mut album, "other-versions");
        let related_albums = take_view(&mut album, "related-albums");
        let load_view = |page: Page| {
            let mut resources = page.data;
            // Optional shelves keep their loaded results if a continuation fails.
            let _ = self.visit_continuation((page.next, None), None, &[], None, |page, _| {
                resources.extend(page);
                ControlFlow::Continue(())
            });
            resources
        };
        let (playlists, videos, other_versions, related_albums) = if appears_on.next.is_some()
            || related_videos.next.is_some()
            || other_versions.next.is_some()
            || related_albums.next.is_some()
        {
            std::thread::scope(|scope| {
                let playlists = scope.spawn(|| load_view(appears_on));
                let videos = scope.spawn(|| load_view(related_videos));
                let other_versions = scope.spawn(|| load_view(other_versions));
                let related_albums = load_view(related_albums);
                (
                    playlists.join().unwrap_or_default(),
                    videos.join().unwrap_or_default(),
                    other_versions.join().unwrap_or_default(),
                    related_albums,
                )
            })
        } else {
            (
                appears_on.data,
                related_videos.data,
                other_versions.data,
                related_albums.data,
            )
        };
        let mut seen_videos = HashSet::new();
        AlbumDiscovery {
            other_versions: Resource::album_listings(&album.id, other_versions),
            related_albums: Resource::album_listings(&album.id, related_albums),
            playlists: named_resources(&playlists, "playlists")
                .map(|playlist| playlist.collection(Vec::new()))
                .collect(),
            music_videos: named_resources(&videos, "music-videos")
                .filter_map(Resource::apple_music_link)
                .filter(|video| !video.id.is_empty() && seen_videos.insert(video.id.clone()))
                .collect(),
        }
    }
}

impl CatalogProvider for AppleCatalog {
    fn linked_media(
        &self,
        link: &cortland_core::MusicLink,
    ) -> CoreResult<cortland_core::DiscoveryLink> {
        use cortland_core::MusicLink;
        let (kind, id) = match link {
            MusicLink::Station(id) => ("stations", id),
            MusicLink::MusicVideo(id) => ("music-videos", id),
            _ => return Err(CoreError::Unavailable("Linked media")),
        };
        let url = self.catalog_url(&[kind, id])?;
        let resource = first(self.request(&url, None)?, id)?;
        if resource.kind != kind || resource.id != *id {
            return Err(CoreError::NotFound(id.clone()));
        }
        resource
            .apple_music_link()
            .ok_or_else(|| CoreError::NotFound(id.clone()))
    }

    fn start_station(&self, id: &str) -> CoreResult<cortland_core::StationStart> {
        self.resolve_station(id)
    }

    fn station_tracks(&self, id: &str) -> CoreResult<Vec<Track>> {
        self.next_station_tracks(id)
    }

    fn account_profile(&self) -> CoreResult<Option<AccountProfile>> {
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok(None);
        };
        // The social profile is served by Apple Music's web API.
        let url = Url::parse(&format!("https://{WEB_API_HOST}/v1/me/social-profile")).unwrap();
        let page: Page = self.request(&url, Some(&token))?;
        let Some(profile) = page.resolve_resources().data.into_iter().next() else {
            return Ok(None);
        };
        let avatar = profile
            .attributes
            .artwork_url(96)
            .and_then(|url| Url::parse(&url.replace("{c}", "bb")).ok())
            .and_then(|url| {
                let limit = artwork_limit(&url)?;
                self.account_avatar(&url, limit)
                    .ok()
                    .map(Arc::unwrap_or_clone)
            });
        Ok(Some(AccountProfile {
            name: profile.attributes.name,
            avatar,
        }))
    }

    fn discovery(
        &self,
        page: cortland_core::DiscoveryPage,
    ) -> CoreResult<cortland_core::DiscoveryFeed> {
        self.discovery_feed(page, None)
    }

    fn discovery_progressively(
        &self,
        page: cortland_core::DiscoveryPage,
        preview: &mut dyn FnMut(Vec<cortland_core::DiscoverySection>),
    ) -> CoreResult<cortland_core::DiscoveryFeed> {
        self.discovery_feed(page, Some(preview))
    }

    fn set_lrclib_enabled(&self, enabled: bool) {
        self.lrclib_enabled.store(enabled, Ordering::Relaxed);
    }

    fn upload_revision(&self, id: &str) -> Option<cortland_core::UploadRevision> {
        self.upload_reader.as_ref()?.revision(id)
    }

    fn fetch_lyrics(&self, track_id: &str) -> CoreResult<Vec<cortland_core::LyricLine>> {
        if Track::is_cloud_id(track_id) {
            let song = self.library_song_resource(track_id)?;
            let track = song.library_song();
            if track.cloud_upload {
                let upload = crate::LibraryUpload::try_from(song)?;
                return self.upload_lyrics(&track, upload.album_artist.as_deref(), &mut |_| {});
            }
            return self.lyrics_progressively(&track, &mut |_| {});
        }
        self.synced_lyrics(track_id, &mut |_| {})
    }

    fn lyrics_progressively(
        &self,
        track: &Track,
        publish: &mut (dyn FnMut(&[cortland_core::LyricLine]) + Send),
    ) -> CoreResult<Vec<cortland_core::LyricLine>> {
        if track.is_library_only() {
            return if track.cloud_upload {
                self.upload_lyrics(track, None, publish)
            } else {
                Ok(Vec::new())
            };
        }
        let mut published = false;
        let mut apple = self.synced_lyrics(&track.id, &mut |lines| {
            published = true;
            publish(lines);
        })?;
        // A cache hit can return without publishing a preview.
        if !published && !apple.is_empty() {
            publish(&apple);
        }
        // Transfer the final result directly instead of cloning every word into
        // the preview channel immediately before returning the same document.
        self.supplement_lyrics(track, &mut apple)?;
        Ok(apple)
    }

    fn recording_album(&self, isrc: &str) -> CoreResult<Option<Collection>> {
        let mut url = self.catalog_url(&["songs"])?;
        let include = [("include", "albums")];
        url.query_pairs_mut()
            .append_pair("filter[isrc]", isrc)
            .extend_pairs(include);
        let songs = self.pages_with_query(self.get(&url)?, None, &include)?;
        Ok(Resource::preferred_album(
            songs.iter().flat_map(|song| song.related("albums")),
        ))
    }

    fn fetch_collection(&self, id: &str) -> CoreResult<Collection> {
        self.fetch_collection_of_kind(id, CollectionKind::Album)
    }

    fn fetch_collection_of_kind(&self, id: &str, kind: CollectionKind) -> CoreResult<Collection> {
        if kind == CollectionKind::Playlist {
            return self.fetch_playlist_progressively(id, false, &mut |_| {});
        }
        self.fetch_album_progressively(id, None)
    }

    fn prefetch_library(&self, section: LibrarySection) {
        if let Ok(token) = self.library_token() {
            let (endpoint, options) = Self::library_endpoint(section);
            let url = Self::library_url(&[endpoint], options);
            let _ = self.request::<serde::de::IgnoredAny>(&url, Some(&token));
        }
    }

    fn prefetch_discovery(&self, page: cortland_core::DiscoveryPage) {
        let _ = self.warm_discovery(page);
    }

    fn prefetch_page(&self, item: &SearchResultId, personal_playlist: bool) {
        let _ = self.warm_first_page(item, personal_playlist);
    }

    fn fetch_album_progressively(
        &self,
        id: &str,
        preview: Option<&mut dyn FnMut(Collection)>,
    ) -> CoreResult<Collection> {
        if id.starts_with("l.") {
            return self.library_album(id, preview);
        }
        let mut collection = first(self.get(&self.album_url(id)?)?, id)?;
        let page = collection
            .relationships
            .remove("tracks")
            .unwrap_or_default();
        if page.next.is_some()
            && let Some(publish) = preview
        {
            publish(collection.collection(Vec::new()));
        }
        let songs = self.pages_with_query(page, None, ALBUM_TRACK_OPTIONS)?;
        Ok(collection.collection_with_tracks(&songs))
    }

    fn fetch_album_popular_tracks(&self, id: &str) -> CoreResult<HashSet<String>> {
        Ok(self.fetch_album_presentation(id)?.popular_tracks)
    }

    fn fetch_album_presentation(&self, id: &str) -> CoreResult<AlbumPresentation> {
        self.fetch_album_presentation_with_url(id, None)
    }

    fn fetch_album_presentation_with_url(
        &self,
        id: &str,
        web_url: Option<&str>,
    ) -> CoreResult<AlbumPresentation> {
        if id.starts_with("l.") {
            return match self.library_album_catalog_id(id)? {
                Some(id) => self.album_presentation(&id, web_url),
                None => Ok(AlbumPresentation::default()),
            };
        }
        self.album_presentation(id, web_url)
    }

    fn fetch_album_discovery(&self, id: &str) -> CoreResult<AlbumDiscovery> {
        let catalog_id;
        let id = if id.starts_with("l.") {
            let Some(resolved_id) = self.library_album_catalog_id(id)? else {
                return Ok(AlbumDiscovery::default());
            };
            catalog_id = resolved_id;
            catalog_id.as_str()
        } else {
            id
        };
        let query = [
            (
                "views",
                "other-versions,related-albums,appears-on,related-videos",
            ),
            ("relate", "tracks"),
        ];
        let album = match self.resource(&["albums", id], &query) {
            Ok(album) => album,
            Err(CoreError::NotFound(_)) => return Ok(AlbumDiscovery::default()),
            Err(error) => return Err(error),
        };
        Ok(self.album_discovery_from_views(album))
    }

    fn editable_library_playlist_for_catalog(&self, id: &str) -> CoreResult<Option<Collection>> {
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok(None);
        };
        let url = self.catalog_url(&["playlists", id, "library"])?;
        let page = match self.request::<Page>(&url, Some(&token)) {
            Ok(page) => page.resolve_resources(),
            Err(CoreError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        let mut playlists = page
            .data
            .into_iter()
            .filter(|item| item.kind == "library-playlists" && item.id.starts_with("p."));
        let Some(mut playlist) = playlists.next() else {
            return Ok(None);
        };
        if playlists.next().is_some() || page.next.is_some() {
            return Ok(None);
        }
        // Relationship responses can contain only a resource identifier.
        if playlist.attributes.can_edit.is_none() {
            let mut url = Url::parse(API).unwrap();
            url.path_segments_mut().unwrap().extend([
                "v1",
                "me",
                "library",
                "playlists",
                &playlist.id,
            ]);
            let details = first(self.request(&url, Some(&token))?, &playlist.id)?;
            if details.id != playlist.id || details.kind != playlist.kind {
                return Ok(None);
            }
            playlist = details;
        }
        let mut collection = playlist.collection(Vec::new());
        if !collection.can_edit_playlist() {
            return Ok(None);
        }
        collection.playlist_catalog_id = Some(id.to_owned());
        Ok(Some(collection))
    }

    fn fetch_personal_playlists(&self, publish: &mut dyn FnMut(PlaylistPage)) -> CoreResult<()> {
        self.fetch_personal_playlists_while(&mut |page| {
            publish(page);
            ControlFlow::Continue(())
        })
    }

    fn fetch_personal_playlists_while(
        &self,
        publish: &mut dyn FnMut(PlaylistPage) -> ControlFlow<()>,
    ) -> CoreResult<()> {
        self.fetch_personal_playlists_cancellable(&|| true, publish)
    }

    fn fetch_personal_playlists_cancellable(
        &self,
        active: &dyn Fn() -> bool,
        publish: &mut dyn FnMut(PlaylistPage) -> ControlFlow<()>,
    ) -> CoreResult<()> {
        if !active() {
            return Ok(());
        }
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok(());
        };
        let mut url = Url::parse(&format!("{API}/v1/me/library/playlists")).unwrap();
        url.query_pairs_mut().extend_pairs(LIBRARY_PLAYLIST_OPTIONS);
        let Some(page) = self.request_while::<Page>(&url, Some(&token), None, active)? else {
            return Ok(());
        };
        let mut publish_page = |data| {
            if active() {
                publish(Resource::playlist_page(data))
            } else {
                ControlFlow::Break(())
            }
        };
        let page = page.resolve_resources();
        if publish_page(page.data).is_break() {
            return Ok(());
        }
        self.visit_continuation(
            (page.next, None),
            Some(&token),
            LIBRARY_PLAYLIST_OPTIONS,
            Some(active),
            |data, _| publish_page(data),
        )
    }

    fn playlist_folder(&self, id: Option<&str>) -> CoreResult<PlaylistPage> {
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok(PlaylistPage::default());
        };
        let mut url = Url::parse(&format!("{API}/v1/me/library/playlist-folders")).unwrap();
        url.path_segments_mut()
            .unwrap()
            .push(id.unwrap_or("p.playlistsroot"));
        let mut folder_title = None;
        let mut relationship = None;
        if let Some(id) = id {
            let mut detail = url.clone();
            // The single-folder endpoint rejects limit, even with included children.
            detail
                .query_pairs_mut()
                .extend_pairs([("include", "children"), LIBRARY_PLAYLIST_TAGS]);
            let page = self
                .request::<Page>(&detail, Some(&token))?
                .resolve_resources();
            let mut folder = first(page, id)?;
            folder_title = Some(folder.named_playlist_folder().title);
            relationship = folder.relationships.remove("children");
        }
        let children = match relationship {
            Some(children) => children,
            None => {
                url.path_segments_mut().unwrap().push("children");
                url.query_pairs_mut().extend_pairs(LIBRARY_PLAYLIST_OPTIONS);
                self.request(&url, Some(&token))?
            }
        };
        let resources = self.pages_with_query(
            children.resolve_resources(),
            Some(&token),
            LIBRARY_PLAYLIST_OPTIONS,
        )?;
        let mut page = Resource::playlist_page(resources);
        page.folder_title = folder_title;
        Ok(page)
    }

    fn pinned_playlists(&self) -> CoreResult<Vec<Collection>> {
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok(Vec::new());
        };
        let mut url = Url::parse(&format!("{API}{LIBRARY_PINS_PATH}")).unwrap();
        route_library_pins(&mut url);
        url.query_pairs_mut().extend_pairs(LIBRARY_PIN_OPTIONS);
        let page = self
            .request::<Page>(&url, Some(&token))?
            .resolve_resources();
        let resources = self.pages_with_query(page, Some(&token), LIBRARY_PIN_OPTIONS)?;
        Ok(Resource::playlist_page(resources).playlists)
    }

    fn playlist_featured_artists(
        &self,
        catalog_playlist: Option<&str>,
        artist_ids: &[String],
    ) -> CoreResult<Vec<Artist>> {
        self.featured_playlist_artists(catalog_playlist, artist_ids)
    }

    fn playlist_song_candidates(&self, artist_ids: &[String]) -> CoreResult<Vec<Track>> {
        self.playlist_candidates(artist_ids)
    }

    fn invalidate_library_cache(&self) {
        self.responses.invalidate_user();
    }

    fn fetch_library_page(
        &self,
        section: LibrarySection,
        cursor: Option<&str>,
    ) -> CoreResult<LibraryPage> {
        self.library_page(section, cursor, None)
    }

    fn fetch_library_page_progressively(
        &self,
        section: LibrarySection,
        cursor: Option<&str>,
        preview: &mut dyn FnMut(LibraryPage),
    ) -> CoreResult<LibraryPage> {
        self.library_page(section, cursor, Some(preview))
    }

    fn library_contains(&self, item: &SearchResultId) -> CoreResult<bool> {
        if item.is_library_resource() {
            return Ok(true);
        }
        let token = self.library_token()?;
        let (kind, id) = resource_parts(item);
        let url = self.catalog_url(&[kind, id, "library"])?;
        match self.request::<Page>(&url, Some(&token)) {
            Ok(page) => Ok(!page.data.is_empty()),
            Err(CoreError::NotFound(_)) => Ok(false),
            Err(error) => Err(error),
        }
    }

    fn library_rating(&self, item: &SearchResultId) -> CoreResult<Option<LibraryRating>> {
        let token = self.library_token()?;
        // Artists expose personalized favorites, not a /ratings resource.
        if let SearchResultId::Artist(id) = item {
            let mut url = if item.is_library_resource() {
                Self::library_url(&["artists", id], &[])
            } else {
                self.catalog_url(&["artists", id])?
            };
            url.query_pairs_mut()
                .append_pair("extend", "inFavorites")
                .append_pair("fields[artists]", "inFavorites");
            let artist = first(self.request(&url, Some(&token))?, id)?;
            return artist
                .attributes
                .in_favorites
                .map(|favorite| favorite.then_some(LibraryRating::Like))
                .ok_or_else(invalid_response);
        }
        let (kind, id) = rating_resource_parts(item)?;
        let mut url = Url::parse(API).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["v1", "me", "ratings", kind, id]);
        let response = match self.request::<RatingResponse>(&url, Some(&token)) {
            Ok(response) => response,
            Err(CoreError::NotFound(_)) => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(response
            .data
            .first()
            .and_then(|rating| match rating.attributes.value {
                1 => Some(LibraryRating::Like),
                -1 => Some(LibraryRating::Dislike),
                _ => None,
            }))
    }

    fn create_playlist(
        &self,
        details: PlaylistDetails,
        tracks: Vec<SearchResultId>,
    ) -> CoreResult<Collection> {
        let mut body = serde_json::json!({ "attributes": details });
        if !tracks.is_empty() {
            let data = tracks
                .iter()
                .map(playlist_track)
                .collect::<CoreResult<Vec<_>>>()?;
            body["relationships"] = serde_json::json!({ "tracks": { "data": data } });
        }
        let response = self
            .write_library(
                &["library", "playlists"],
                None,
                Some(body),
                LibraryWrite::Post,
            )?
            .read_json::<Page>()
            .map_err(map_http_error)?;
        let resource = first(response, "new playlist")?;
        if resource.kind != "library-playlists" || resource.id.is_empty() {
            return Err(CoreError::Network(
                "Apple Music did not return the created playlist".into(),
            ));
        }
        Ok(resource.collection(Vec::new()))
    }

    fn editable_entries(&self, id: &str) -> CoreResult<Vec<PlaylistEntry>> {
        let (entries, _) = self.editable_resources(id)?;
        Ok(entries.iter().map(Resource::playlist_entry).collect())
    }

    fn update_library(&self, update: LibraryUpdate) -> CoreResult<()> {
        match update {
            LibraryUpdate::Add(item) => {
                if item.is_library_resource() {
                    return Err(CoreError::Unavailable("Adding a library ID to Apple Music"));
                }
                let (kind, id) = resource_parts(&item);
                self.write_library(
                    &["library"],
                    Some((&format!("ids[{kind}]"), id)),
                    None::<()>,
                    LibraryWrite::Post,
                )
            }
            LibraryUpdate::Favorite(item) => {
                if item.is_library_resource() {
                    return Err(CoreError::Unavailable(
                        "Favoriting a library ID with the catalog API",
                    ));
                }
                let (kind, id) = resource_parts(&item);
                self.write_library(
                    &["favorites"],
                    Some((&format!("ids[{kind}]"), id)),
                    None::<()>,
                    LibraryWrite::Post,
                )
            }
            LibraryUpdate::SetRating(item, rating) => {
                let (kind, id) = rating_resource_parts(&item)?;
                self.write_library(
                    &["ratings", kind, id],
                    None,
                    rating.map(|rating| Rating {
                        r#type: "rating",
                        attributes: RatingAttributes {
                            value: match rating {
                                LibraryRating::Like => 1,
                                LibraryRating::Dislike => -1,
                            },
                        },
                    }),
                    if rating.is_some() {
                        LibraryWrite::Put
                    } else {
                        LibraryWrite::Delete
                    },
                )
            }
            LibraryUpdate::SetPlaylistPin { id, pinned } => self.write_library(
                &["library", "pins", &id],
                None,
                None::<()>,
                if pinned {
                    LibraryWrite::Post
                } else {
                    LibraryWrite::Delete
                },
            ),
            LibraryUpdate::ReviseTracks { playlist, draft } => {
                let entries = draft.rows().map(|(_, entry)| entry.clone());
                return self.replace_tracks(&playlist, draft.original(), entries);
            }
            LibraryUpdate::ReplaceTracks {
                playlist,
                expected,
                entries,
            } => return self.replace_tracks(&playlist, &expected, entries.into_iter()),
            LibraryUpdate::AppendTracks {
                playlist,
                tracks,
                snapshot,
            } => {
                let current = self.editable_entries(&playlist)?;
                let allowed = match snapshot {
                    Some(snapshot) => PlaylistEntry::same_order(&snapshot, &current),
                    None => {
                        PlaylistEntry::duplicate_count(
                            &current,
                            tracks.iter().map(|item| (item, None)),
                        ) == 0
                    }
                };
                if !allowed {
                    return Err(CoreError::PlaylistChanged);
                }
                let body = PlaylistTracks {
                    data: tracks
                        .iter()
                        .map(playlist_track)
                        .collect::<CoreResult<Vec<_>>>()?,
                };
                return self.update_tracks(&playlist, &current, body, LibraryWrite::Post);
            }
            LibraryUpdate::EditPlaylist {
                playlist,
                previous,
                edits,
            } => {
                let (current, token) = self.editable_playlist(&playlist, false)?;
                validate_playlist_details(&current, &previous)?;
                self.write_library(
                    &["library", "playlists", &playlist],
                    None,
                    Some(serde_json::json!({ "attributes": edits })),
                    LibraryWrite::Web(&token, WebPlaylistMethod::Patch),
                )
            }
            LibraryUpdate::DeletePlaylist { playlist } => {
                let (_, token) = self.editable_playlist(&playlist, false)?;
                self.write_library(
                    &["library", "playlists", &playlist],
                    None,
                    None::<()>,
                    LibraryWrite::Web(&token, WebPlaylistMethod::Delete),
                )
            }
        }
        .map(drop)
    }

    fn fetch_personal_playlist(&self, id: &str) -> CoreResult<Collection> {
        self.fetch_playlist_progressively(id, true, &mut |_| {})
    }

    fn fetch_playlist_progressively(
        &self,
        id: &str,
        personal: bool,
        preview: &mut dyn FnMut(PlaylistPreview),
    ) -> CoreResult<Collection> {
        std::thread::scope(|scope| self.load_playlist(id, personal, preview, scope))
    }

    fn fetch_artist(&self, id: &str) -> CoreResult<ArtistPage> {
        self.fetch_artist_progressively(id, &mut |_| {})
    }

    fn artist_concerts(&self, id: &str) -> CoreResult<Vec<ArtistConcert>> {
        self.fetch_artist_concerts(id)
    }

    fn artist_presentation(&self, id: &str) -> CoreResult<ArtistPresentation> {
        self.fetch_artist_presentation(id, None)
    }

    fn artist_presentation_at(
        &self,
        id: &str,
        web_url: Option<&str>,
    ) -> CoreResult<ArtistPresentation> {
        self.fetch_artist_presentation(id, web_url)
    }

    fn artwork_video(&self, url: &str) -> CoreResult<Arc<Vec<u8>>> {
        self.artwork_video_with_preview(url, None)
    }

    fn artwork_video_with_preview(
        &self,
        url: &str,
        preview: Option<ArtworkVideoPreview<'_>>,
    ) -> CoreResult<Arc<Vec<u8>>> {
        self.artwork_video_for_size(
            url,
            (DEFAULT_ARTWORK_VIDEO_SIDE, DEFAULT_ARTWORK_VIDEO_SIDE),
            preview,
        )
    }

    fn artwork_video_for_size(
        &self,
        url: &str,
        display_size: (u32, u32),
        preview: Option<ArtworkVideoPreview<'_>>,
    ) -> CoreResult<Arc<Vec<u8>>> {
        let (width, height) = (
            display_size.0.clamp(1, UHD_ARTWORK_VIDEO_SIZE.0),
            display_size.1.clamp(1, UHD_ARTWORK_VIDEO_SIZE.0),
        );
        let key = format!("{url}\n{width}x{height}");
        self.artwork.load_motion(&key, preview, |publish| {
            self.download_artwork_video(url, (width, height), Some(publish))
        })
    }

    fn similar_artists(&self, id: &str) -> CoreResult<Vec<cortland_core::ArtistRelatedArtist>> {
        let mut artist = self.resource(&["artists", id], &[("views", "similar-artists")])?;
        let related = artist.views.remove("similar-artists").unwrap_or_default();
        Ok(named_resources(&related.data, "artists")
            .map(Resource::related_artist)
            .collect())
    }

    fn artist_song_candidates(&self, id: Option<&str>, name: &str) -> CoreResult<Vec<Track>> {
        if let Some(id) = id.filter(|id| !id.starts_with("r."))
            && let Ok(mut artist) = self.resource(
                &["artists", id],
                &[("views", "top-songs"), ("include[songs]", "artists")],
            )
            && let Some(songs) = artist.views.remove("top-songs")
            && !songs.data.is_empty()
        {
            return Ok(songs
                .data
                .iter()
                .filter(|song| song.kind == "songs")
                .map(Resource::track)
                .collect());
        }
        let mut url = self.catalog_url(&["search"])?;
        url.query_pairs_mut().extend_pairs([
            ("term", name),
            ("types", "songs"),
            ("limit", "25"),
            ("include[songs]", "artists"),
        ]);
        let response: Response<HashMap<String, Page>> = self.get(&url)?;
        Ok(catalog_search_results(response.results)
            .tracks
            .into_iter()
            .filter(|track| {
                id.is_some_and(|id| track.artist_id.as_deref() == Some(id))
                    || track.artist.eq_ignore_ascii_case(name)
            })
            .collect())
    }

    fn fetch_artist_progressively(
        &self,
        id: &str,
        preview: &mut dyn FnMut(ArtistPage),
    ) -> CoreResult<ArtistPage> {
        if id.starts_with("r.") {
            return self.library_artist(id);
        }
        let album_credits = [("include[albums]", "artists")];
        let mut resource = first(self.get(&self.artist_url(id, album_credits[0])?)?, id)?;
        let songs = resource.views.remove("top-songs").unwrap_or_default();
        let albums = resource.views.remove("full-albums").unwrap_or_default();
        let singles = resource.views.remove("singles").unwrap_or_default();
        let latest = resource
            .views
            .remove("latest-release")
            .and_then(|view| view.data.into_iter().next());
        let mut artist = resource.artist();
        artist.latest_release = latest.as_ref().map(Resource::release);

        let mut page = ArtistPage {
            artist,
            collections: Vec::new(),
            tracks: Vec::new(),
            top_songs_complete: songs.next.is_none(),
        };
        append_artist_songs(&mut page, songs.data);
        append_artist_releases(&mut page.artist.albums, &mut page.collections, albums.data);
        append_artist_releases(
            &mut page.artist.singles_and_eps,
            &mut page.collections,
            singles.data,
        );
        page.collections
            .extend(latest.iter().map(|album| album.collection(Vec::new())));
        let mut related_continuations = Vec::new();
        for (view, data) in ARTIST_VIEWS
            .split(',')
            .filter_map(|view| Some((view, resource.views.remove(view)?.resolve_resources())))
        {
            append_related_artist_view(&mut page, view, data.data);
            if let Some(next) = data.next {
                related_continuations.push((view, next));
            }
        }
        let primary_pending =
            songs.next.is_some() || albums.next.is_some() || singles.next.is_some();
        if primary_pending || !related_continuations.is_empty() {
            preview(page.clone());
            // Apple's artist views start at ten songs. Larger continuation pages reduce round trips.
            let album_continuation_query = [("include[albums]", "artists"), ("limit", "100")];
            let load = |next, query: &[(&str, &str)]| {
                self.pages_with_query(
                    Page {
                        next,
                        ..Default::default()
                    },
                    None,
                    query,
                )
            };
            std::thread::scope(|scope| {
                let album_query = &album_continuation_query;
                let load = &load;
                let related_workers: Vec<_> = related_continuations
                    .into_iter()
                    .map(|(view, next)| {
                        let pending = scope.spawn(move || {
                            // Keep earlier pages if a later supplemental request fails.
                            let mut items = Vec::new();
                            let _ = self.visit_continuation(
                                (Some(next), None),
                                None,
                                album_query,
                                None,
                                |resources, _| {
                                    items.extend(resources);
                                    ControlFlow::Continue(())
                                },
                            );
                            items
                        });
                        (view, pending)
                    })
                    .collect();

                if primary_pending {
                    let albums = albums
                        .next
                        .map(|next| scope.spawn(move || load(Some(next), album_query)));
                    let singles = singles
                        .next
                        .map(|next| scope.spawn(move || load(Some(next), album_query)));
                    let songs = load(
                        songs.next,
                        &[("include[songs]", "artists"), ("limit", "100")],
                    )?;
                    let albums = albums.map_or_else(
                        || Ok(Ok(Vec::new())),
                        |worker| {
                            worker.join().map_err(|_| {
                                CoreError::Network("Album loading worker failed".into())
                            })
                        },
                    )??;
                    let singles = singles.map_or_else(
                        || Ok(Ok(Vec::new())),
                        |worker| {
                            worker.join().map_err(|_| {
                                CoreError::Network("Singles loading worker failed".into())
                            })
                        },
                    )??;
                    append_artist_songs(&mut page, songs);
                    append_artist_releases(&mut page.artist.albums, &mut page.collections, albums);
                    append_artist_releases(
                        &mut page.artist.singles_and_eps,
                        &mut page.collections,
                        singles,
                    );
                    page.top_songs_complete = true;
                    if !related_workers.is_empty() {
                        preview(page.clone());
                    }
                }

                for (view, pending) in related_workers {
                    if let Ok(resources) = pending.join() {
                        append_related_artist_view(&mut page, view, resources);
                    }
                }
                Ok::<_, CoreError>(())
            })?;
        }
        Ok(page)
    }

    fn search(&self, query: &str) -> CoreResult<CatalogResults> {
        self.search_while(query, &|| true)
            .map(Option::unwrap_or_default)
    }

    fn search_while(
        &self,
        query: &str,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        if !active() {
            return Ok(None);
        }
        if let Some(link) = cortland_core::MusicLink::parse(query) {
            use cortland_core::MusicLink;
            let (kind, id) = match link {
                MusicLink::Album { id, song: None } => ("albums", id),
                MusicLink::Artist(id) => ("artists", id),
                MusicLink::Station(_) | MusicLink::MusicVideo(_) => {
                    return Ok(Some(CatalogResults::default()));
                }
                MusicLink::Playlist(id) => ("playlists", id),
                MusicLink::Song(id) | MusicLink::Album { song: Some(id), .. } => ("songs", id),
            };
            let url = self.catalog_url(&[kind, &id])?;
            let page = linked_page(url, kind, &id, |url| {
                self.request_while(url, None, None, active)
            })?;
            return page
                .map(|page| {
                    let mut results = CatalogResults::default();
                    add_catalog_result(&mut results, first(page, &id)?);
                    Ok(results)
                })
                .transpose();
        }
        let (mut url, web_url) = self.search_urls(query, search::ALL_TYPES)?;
        let token = self.tokens.media_user_token().ok().flatten();
        // The web client asks AMP for ranked groups. Keep catalog search available
        // if this first-party variant is unavailable in a storefront.
        if !active() {
            return Ok(None);
        }
        let response: Option<Response<HashMap<String, Page>>> = catalog_search_with_fallback(
            active,
            || {
                self.request_while(
                    &web_url,
                    token.as_deref(),
                    Some(Duration::from_secs(2)),
                    active,
                )
            },
            || {
                url.query_pairs_mut().append_pair("with", "topResults");
                self.request_while(&url, None, None, active)
            },
        )?;
        Ok(response.map(|response| catalog_search_results(response.results)))
    }

    fn search_artists(&self, query: &str) -> CoreResult<Vec<Artist>> {
        let mut url = self.catalog_url(&["search"])?;
        url.query_pairs_mut().extend_pairs([
            ("term", query),
            ("types", "artists"),
            ("limit", "25"),
        ]);
        let response: Response<HashMap<String, Page>> = self.get(&url)?;
        Ok(catalog_search_results(response.results).artists)
    }

    fn search_library(&self, query: &str) -> CoreResult<CatalogResults> {
        self.search_library_while(query, &|| true)
            .map(Option::unwrap_or_default)
    }

    fn search_library_while(
        &self,
        query: &str,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        self.search_library_progressively(query, active, &mut |_| {})
    }

    fn search_library_progressively(
        &self,
        query: &str,
        active: &dyn Fn() -> bool,
        preview: &mut dyn FnMut(CatalogResults),
    ) -> CoreResult<Option<CatalogResults>> {
        self.search_library_page(query, None, active, preview)
    }

    fn search_page_while(
        &self,
        query: &str,
        cursor: cortland_core::model::SearchCursor,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        self.next_search_page(query, cursor, active)
    }

    fn artwork(&self, url: &str) -> CoreResult<Vec<u8>> {
        self.artwork_shared(url).map(Arc::unwrap_or_clone)
    }

    fn artwork_shared(&self, url: &str) -> CoreResult<Arc<Vec<u8>>> {
        let url = Url::parse(url).map_err(|_| CoreError::Network("Invalid artwork URL".into()))?;
        let limit = artwork_limit(&url)
            .ok_or_else(|| CoreError::Network("Invalid Apple artwork host".into()))?;
        let public = public_artwork_url(&url);
        let rendition = public.then(|| artwork_suffix(&url)).flatten();
        let jpeg = public
            .then(|| jpeg_artwork_alternative(url.as_str()))
            .flatten();
        let larger = cortland_core::traits::ARTWORK_RENDITION_SIDES
            .iter()
            .filter_map(|&candidate| {
                let suffix = rendition?;
                if candidate <= suffix.0 {
                    return None;
                }
                resize_artwork_url(&url, suffix, candidate)
            })
            .flat_map(|candidate| {
                let jpeg = jpeg_artwork_alternative(&candidate);
                std::iter::once(candidate).chain(jpeg)
            });
        // Prefer an equivalent JPEG, then the smallest sufficient rendition.
        let cached_alternatives = jpeg.iter().cloned().chain(larger);
        let identity = if public {
            Cow::Borrowed(url.as_str())
        } else {
            Cow::Owned(self.artwork_identity(url.as_str()))
        };
        self.artwork.load_preferred(
            &identity,
            public,
            limit,
            cached_alternatives,
            || self.download_artwork(&url, limit),
            || {
                let jpeg = Url::parse(jpeg.as_deref()?).ok()?;
                Some(self.artwork.load_exact(jpeg.as_str(), true, limit, || {
                    self.download_artwork(&jpeg, limit)
                }))
            },
        )
    }

    fn artwork_exact(&self, url: &str) -> CoreResult<Arc<Vec<u8>>> {
        let url = Url::parse(url).map_err(|_| CoreError::Network("Invalid artwork URL".into()))?;
        let limit = artwork_limit(&url)
            .ok_or_else(|| CoreError::Network("Invalid Apple artwork host".into()))?;
        let public = public_artwork_url(&url);
        let identity = if public {
            Cow::Borrowed(url.as_str())
        } else {
            Cow::Owned(self.artwork_identity(url.as_str()))
        };
        self.artwork.load_exact(&identity, public, limit, || {
            self.download_artwork(&url, limit)
        })
    }

    fn artwork_rendition(&self, url: &str, side: u32) -> String {
        sized_artwork_url(url, side).unwrap_or_else(|| url.to_owned())
    }

    fn artwork_identity(&self, url: &str) -> String {
        library_artwork_identity(url).unwrap_or_else(|| url.to_owned())
    }

    fn has_cached_artwork(&self, url: &str) -> bool {
        let Ok(parsed) = Url::parse(url) else {
            return false;
        };
        let public = public_artwork_url(&parsed);
        let identity = if public {
            Cow::Borrowed(parsed.as_str())
        } else {
            Cow::Owned(self.artwork_identity(parsed.as_str()))
        };
        self.artwork.is_cached(&identity, public)
    }
}

pub(crate) fn artwork_body_buffer(body: &ureq::Body, limit: u64) -> Vec<u8> {
    let capacity = body
        .content_length()
        .filter(|&length| length <= limit.min(MAX_INITIAL_ARTWORK_CAPACITY))
        .and_then(|length| usize::try_from(length).ok())
        .unwrap_or(0);
    Vec::with_capacity(capacity)
}

fn catalog_search_with_fallback<T>(
    active: &dyn Fn() -> bool,
    ranked: impl FnOnce() -> CoreResult<Option<T>>,
    fallback: impl FnOnce() -> CoreResult<Option<T>>,
) -> CoreResult<Option<T>> {
    match ranked() {
        Ok(response) => Ok(response),
        Err(_) if active() => fallback(),
        Err(_) => Ok(None),
    }
}

fn resource_parts(item: &SearchResultId) -> (&'static str, &str) {
    match item {
        SearchResultId::Album(id) => ("albums", id),
        SearchResultId::Artist(id) => ("artists", id),
        SearchResultId::Playlist(id) => ("playlists", id),
        SearchResultId::Song(id) => ("songs", id),
        SearchResultId::MusicVideo(id) => ("music-videos", id),
    }
}

fn rating_resource_parts(item: &SearchResultId) -> CoreResult<(&'static str, &str)> {
    let (kind, id) = resource_parts(item);
    let kind = match item {
        SearchResultId::Artist(_) => {
            return Err(CoreError::Unavailable("Apple Music artist ratings"));
        }
        SearchResultId::Album(_) if item.is_library_resource() => "library-albums",
        SearchResultId::Playlist(_) if item.is_library_resource() => "library-playlists",
        SearchResultId::Song(_) if item.is_library_resource() => "library-songs",
        SearchResultId::MusicVideo(_) if item.is_library_resource() => "library-music-videos",
        _ => kind,
    };
    Ok((kind, id))
}

#[derive(serde::Deserialize)]
struct RatingResponse {
    #[serde(default)]
    data: Vec<PersonalRating>,
}

#[derive(serde::Deserialize)]
struct PersonalRating {
    attributes: RatingAttributes,
}

#[derive(serde::Serialize)]
struct Rating {
    r#type: &'static str,
    attributes: RatingAttributes,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct RatingAttributes {
    value: i8,
}

#[derive(serde::Serialize)]
struct PlaylistTracks {
    data: Vec<PlaylistTrack>,
}

#[derive(serde::Serialize)]
struct PlaylistTrack {
    id: String,
    r#type: String,
}

// An append returns library IDs even for catalog requests. Replacements keep
// exact library IDs, including duplicates, hidden slots and mixed media.
fn reconcile_tracks(
    prefix: &[PlaylistEntry],
    requested: &PlaylistTracks,
    write: impl FnOnce() -> CoreResult<()>,
    read: impl FnOnce() -> CoreResult<Vec<PlaylistEntry>>,
) -> CoreResult<()> {
    let outcome = write();
    if matches!(&outcome, Err(error) if !error.can_retry_read()) {
        return outcome;
    }
    // A dropped response can follow a successful write. Never submit twice.
    let observed = read()?;
    let matches = observed.len() == prefix.len() + requested.data.len()
        && PlaylistEntry::same_order(prefix, &observed[..prefix.len()])
        && requested
            .data
            .iter()
            .zip(&observed[prefix.len()..])
            .all(|(want, got)| {
                (want.r#type == got.kind && want.id == got.id)
                    || (got.kind.strip_prefix("library-") == Some(want.r#type.as_str())
                        && got.catalog_id.as_ref() == Some(&want.id))
            });
    if matches {
        Ok(())
    } else {
        outcome.and(Err(CoreError::PlaylistChanged))
    }
}

fn validate_playlist_details(current: &Resource, previous: &PlaylistDetails) -> CoreResult<()> {
    if PlaylistDetails::from(&current.collection(Vec::new())) != *previous {
        return Err(CoreError::PlaylistChanged);
    }
    Ok(())
}

fn playlist_track(track: &SearchResultId) -> CoreResult<PlaylistTrack> {
    if !matches!(
        track,
        SearchResultId::Song(_) | SearchResultId::MusicVideo(_)
    ) {
        return Err(CoreError::Unavailable(
            "This item cannot be added to a playlist",
        ));
    }
    let (kind, id) = resource_parts(track);
    Ok(PlaylistTrack {
        id: id.to_owned(),
        r#type: if track.is_library_resource() {
            format!("library-{kind}")
        } else {
            kind.to_owned()
        },
    })
}

fn attach_playlist_songs(entries: &mut [Resource], slots: impl Iterator<Item = Resource>) {
    for (entry, song) in entries.iter_mut().zip(slots) {
        entry.attach_playlist_song(song);
    }
}

fn library_artwork_identity(location: &str) -> Option<String> {
    if !location.contains('?') {
        return None;
    }
    let mut url = Url::parse(location).ok()?;
    artwork_limit(&url)?;
    if !library_artwork_host(url.host_str()?)
        || !url.query_pairs().any(|(name, _)| name == "X-Amz-Signature")
    {
        return None;
    }
    // Ignore signing parameters for decoded artwork identity, keeping version selectors.
    let retained: Vec<_> = url
        .query_pairs()
        .filter(|(name, _)| {
            !matches!(
                name.as_ref(),
                "X-Amz-Algorithm"
                    | "X-Amz-Credential"
                    | "X-Amz-Date"
                    | "X-Amz-Expires"
                    | "X-Amz-Security-Token"
                    | "X-Amz-Signature"
                    | "X-Amz-SignedHeaders"
            )
        })
        .map(|(name, value)| (name.into_owned(), value.into_owned()))
        .collect();
    url.set_query(None);
    if !retained.is_empty() {
        url.query_pairs_mut().extend_pairs(retained);
    }
    Some(url.into())
}

fn public_artwork_url(url: &Url) -> bool {
    url.query().is_none()
        && url
            .host_str()
            .is_some_and(|host| host.ends_with(".mzstatic.com"))
}

fn jpeg_artwork_alternative(url: &str) -> Option<String> {
    url.strip_suffix(".webp").map(|stem| format!("{stem}.jpg"))
}

fn sized_artwork_url(url: &str, side: u32) -> Option<String> {
    let url = Url::parse(url).ok()?;
    if !public_artwork_url(&url) || artwork_limit(&url).is_none() {
        return None;
    }
    resize_artwork_url(&url, artwork_suffix(&url)?, side)
}

fn resize_artwork_url(
    url: &Url,
    (width, height, crop, extension): (u32, u32, &str, &str),
    side: u32,
) -> Option<String> {
    if !matches!(extension, "jpg" | "jpeg" | "png" | "webp") {
        return None;
    }
    let extension = match extension {
        "jpg" | "jpeg" | "webp" if side >= WEBP_MIN_SIDE => "webp",
        "jpg" | "jpeg" | "webp" => "jpg",
        extension => extension,
    };
    // Keep distinct crops distinct and preserve non-square artwork.
    let output_height = (u64::from(side) * u64::from(height) / u64::from(width.max(1))).max(1);
    let filename = format!("{side}x{output_height}{crop}.{extension}");
    let mut url = url.clone();
    url.path_segments_mut().ok()?.pop().push(&filename);
    Some(url.into())
}

fn artwork_suffix(url: &Url) -> Option<(u32, u32, &str, &str)> {
    let filename = url.path_segments()?.next_back()?;
    let (width, rest) = filename.split_once('x')?;
    let width = width.parse::<u32>().ok()?;
    let height_digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let height = rest[..height_digits].parse::<u32>().ok()?;
    let (crop, extension) = rest[height_digits..].rsplit_once('.')?;
    Some((width, height, crop, extension))
}

fn catalog_search_results(mut results: HashMap<String, Page>) -> CatalogResults {
    let top = results
        .remove("top")
        .or_else(|| results.remove("topResults"))
        .unwrap_or_default()
        .data;
    let mut seen = HashSet::new();
    let mut found = CatalogResults {
        next: search::cursors(&results, 0),
        ..Default::default()
    };
    // Prefer category objects, which can carry relationships absent from top hits.
    for item in [
        "artist",
        "artists",
        "album",
        "albums",
        "playlist",
        "playlists",
        "song",
        "songs",
    ]
    .into_iter()
    .flat_map(|kind| results.remove(kind).unwrap_or_default().data)
    {
        if let Some(id) = item.search_id()
            && seen.insert(id)
        {
            add_catalog_result(&mut found, item);
        }
    }
    let mut ranked = HashSet::new();
    for item in top {
        if let Some(id) = item.search_id()
            && ranked.insert(id.clone())
        {
            if seen.insert(id.clone()) {
                add_catalog_result(&mut found, item);
            }
            found.top_results.push(id);
        }
    }
    found
}

pub(crate) fn request_song_equivalent(url: &mut Url, id: &str) {
    url.query_pairs_mut().append_pair("filter[equivalents]", id);
}

fn linked_page(
    mut url: Url,
    kind: &str,
    id: &str,
    mut fetch: impl FnMut(&Url) -> CoreResult<Option<Page>>,
) -> CoreResult<Option<Page>> {
    if kind != "songs" {
        return fetch(&url);
    }
    url.query_pairs_mut()
        .extend_pairs([("relate", "albums"), ("include", "artists")]);
    let regional = match fetch(&url) {
        Err(CoreError::RegionUnavailable) => true,
        Err(CoreError::NotFound(_)) => false,
        Ok(Some(page)) if page.data.is_empty() => false,
        other => return other,
    };
    // Ask Apple for its best available match in the subscriber's storefront.
    // Cancellation, authentication and network failures never trigger substitution.
    url.path_segments_mut().expect("catalog URL").pop();
    request_song_equivalent(&mut url, id);
    match fetch(&url) {
        Ok(Some(page)) if regional && page.data.is_empty() => Err(CoreError::RegionUnavailable),
        Err(CoreError::NotFound(_)) if regional => Err(CoreError::RegionUnavailable),
        other => other,
    }
}

fn add_catalog_result(results: &mut CatalogResults, item: Resource) {
    match item.kind.as_str() {
        "albums" | "playlists" => results.collections.push(item.collection(Vec::new())),
        "artists" => results.artists.push(item.artist()),
        "songs" => results.tracks.push(item.track()),
        _ => {}
    }
}

fn artwork_limit(url: &Url) -> Option<u64> {
    if url.scheme() != "https"
        || url.port().is_some()
        || !url.username().is_empty()
        || url.password().is_some()
    {
        return None;
    }
    let host = url.host_str()?;
    if host.ends_with(".mzstatic.com") {
        return Some(5 * 1024 * 1024);
    }
    library_artwork_host(host).then_some(16 * 1024 * 1024)
}

fn library_artwork_host(host: &str) -> bool {
    // Library playlist covers on blobstore are signed originals.
    host.strip_prefix("store-")
        .and_then(|store| store.strip_suffix(".blobstore.apple.com"))
        .is_some_and(|store| store.len() == 3 && store.bytes().all(|byte| byte.is_ascii_digit()))
}

fn first(page: Page, id: &str) -> CoreResult<Resource> {
    page.data
        .into_iter()
        .next()
        .ok_or_else(|| CoreError::NotFound(id.into()))
}

fn read_error(response: ureq::http::Response<ureq::Body>, personalized: bool) -> CoreError {
    let status = response.status().as_u16();
    match response_error(response) {
        CoreError::AuthRequired(_) if !personalized => CoreError::DeveloperAccessDenied(status),
        other => other,
    }
}

pub(crate) fn response_error(response: ureq::http::Response<ureq::Body>) -> CoreError {
    let status = response.status().as_u16();
    if matches!(status, 400 | 403 | 404 | 410 | 422 | 451)
        && let Ok(bytes) = response
            .into_body()
            .into_with_config()
            .limit(32 * 1024)
            .read_to_vec()
        && let Some(reason) = restriction_reason(&bytes)
    {
        return reason;
    }
    map_http_error(ureq::Error::StatusCode(status))
}

// Never display the server's free-form text. It can include signed request URLs.
fn restriction_reason(bytes: &[u8]) -> Option<CoreError> {
    let body: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    for error in body.get("errors")?.as_array()? {
        for field in ["title", "detail"] {
            let Some(message) = error.get(field).and_then(|v| v.as_str()) else {
                continue;
            };
            let message = message.to_ascii_lowercase();
            if [
                "explicit content is restricted",
                "explicit content is not allowed",
                "explicit content is disabled",
                "explicit content is blocked",
                "explicit content is not permitted",
            ]
            .iter()
            .any(|phrase| message.contains(phrase))
            {
                return Some(CoreError::ExplicitRestricted);
            }
            let normalized = message.replace("not available in ", "unavailable in ");
            let words: Vec<_> = normalized
                .split(|c: char| !c.is_ascii_alphabetic())
                .filter(|word| !word.is_empty())
                .collect();
            if words.windows(4).any(|phrase| {
                matches!(
                    phrase,
                    [
                        "unavailable",
                        "in",
                        "your" | "this" | "the" | "that",
                        "region" | "country" | "storefront"
                    ]
                )
            }) {
                return Some(CoreError::RegionUnavailable);
            }
        }
    }
    None
}

pub(crate) fn map_http_error(error: ureq::Error) -> CoreError {
    match error {
        ureq::Error::StatusCode(401 | 403) => {
            CoreError::AuthRequired("Apple Music rejected the configured credentials".into())
        }
        ureq::Error::StatusCode(404 | 410) => CoreError::NotFound("Apple Music resource".into()),
        ureq::Error::StatusCode(status @ (408 | 429 | 500 | 502 | 503 | 504)) => {
            CoreError::Network(format!("Apple Music returned HTTP {status}"))
        }
        ureq::Error::StatusCode(status) => CoreError::RequestRejected(status),
        _ => CoreError::Network("Couldn't reach Apple Music".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cancelled_library_read_never_launches_a_developer_probe() {
        let active = Arc::new(AtomicBool::new(true));
        let pending = active.clone();
        let mut catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new("dev".into(), None)),
            None,
        );
        catalog.agent = ureq::config::Config::builder()
            .middleware(
                move |_: ureq::http::Request<ureq::SendBody>,
                      _: ureq::middleware::MiddlewareNext| {
                    assert!(
                        pending.swap(false, Ordering::Relaxed),
                        "unexpected extra request"
                    );
                    Ok(ureq::http::Response::builder()
                        .status(401)
                        .body(ureq::Body::builder().data("{}"))
                        .unwrap())
                },
            )
            .build()
            .into();
        let url = Url::parse(API)
            .unwrap()
            .join("/v1/me/library/songs")
            .unwrap();
        let result = catalog.request_while::<u8>(&url, Some("subscriber"), None, &|| {
            active.load(Ordering::Relaxed)
        });
        assert!(matches!(result, Ok(None)));
    }

    #[test]
    fn public_reads_cannot_diagnose_subscriber_expiry() {
        for status in [401, 403] {
            let response = || {
                ureq::http::Response::builder()
                    .status(status)
                    .body(ureq::Body::builder().data("".as_bytes()))
                    .unwrap()
            };
            assert!(
                matches!(read_error(response(), false), CoreError::DeveloperAccessDenied(code) if code == status)
            );
            assert!(matches!(
                read_error(response(), true),
                CoreError::AuthRequired(_)
            ));
        }
    }

    #[test]
    fn restriction_errors_require_specific_evidence_and_redact_details() {
        let classify = |detail: &str| {
            let body =
                serde_json::json!({"errors":[{"title":"Forbidden","detail":detail}]}).to_string();
            let response = ureq::http::Response::builder()
                .status(403)
                .body(ureq::Body::builder().data(body))
                .unwrap();
            response_error(response)
        };
        assert!(matches!(
            classify("Forbidden for this storefront"),
            CoreError::AuthRequired(_)
        ));
        assert!(matches!(
            classify("Explicit content settings missing"),
            CoreError::AuthRequired(_)
        ));
        let restricted = classify("Explicit content is restricted. token=private");
        assert!(matches!(restricted, CoreError::ExplicitRestricted));
        assert!(!restricted.to_string().contains("private"));
        assert!(!restricted.can_retry_read());
        assert!(matches!(
            classify("This item is not available in your country or region."),
            CoreError::RegionUnavailable
        ));
    }

    #[test]
    fn upload_attachment_is_lazy_and_independent_of_catalog_lyrics_flag() {
        struct Source(std::sync::Arc<std::sync::atomic::AtomicUsize>);
        impl cortland_core::UploadSource for Source {
            fn metadata(&self, _: &Track) -> Option<cortland_core::UploadMetadata> {
                None
            }
            fn metadata_for_album(
                &self,
                _: &Track,
                artist: Option<&str>,
            ) -> Option<cortland_core::UploadMetadata> {
                (artist == Some("Ensemble")).then(|| cortland_core::UploadMetadata {
                    lyrics: Some("Original text".into()),
                    ..Default::default()
                })
            }
            fn cloud_lyrics(&self, _: &Track) -> CoreResult<Option<String>> {
                self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                Ok(Some("[00:01.00]One\n[00:02.00]Two".into()))
            }
        }
        let item: Resource = serde_json::from_str(r#"{"type":"library-songs","id":"i.local","attributes":{"name":"Original mix","hasLyrics":false,"durationInMillis":3000,"playParams":{"id":"i.local","kind":"song","isLibrary":true}}}"#).unwrap();
        let mut track = item.library_song();
        // Make this upload eligible for LRCLIB even with no Apple word timing.
        track.artist = "Singer".into();
        track.album = "Record".into();
        let calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let mut catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(String::new(), None)),
            None,
        )
        .with_upload_source(Source(calls.clone()));
        catalog.agent = ureq::config::Config::builder()
            .middleware(
                |_: ureq::http::Request<ureq::SendBody>, _: ureq::middleware::MiddlewareNext| {
                    panic!("disabled LRCLIB must not contact the network")
                },
            )
            .build()
            .into();
        catalog.set_lrclib_enabled(false);
        assert!(catalog.upload_tags(&track).is_none());
        let original = catalog
            .upload_lyrics(&track, Some("Ensemble"), &mut |_| {})
            .unwrap();
        assert_eq!(original.len(), 1);
        assert!(original[0].untimed);
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 0);
        let lines = catalog.lyrics_progressively(&track, &mut |_| {}).unwrap();
        assert_eq!(calls.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[1].start, Duration::from_secs(2));
    }

    #[test]
    fn library_only_songs_retain_metadata_without_catalog_enrichment() {
        let item: Resource = serde_json::from_str(r#"{"type":"library-songs","id":"i.local","attributes":{"name":"Original mix","playParams":{"catalogId":""}}}"#).unwrap();
        let song = item.library_song();
        assert!(song.is_library_only());
        assert_eq!(song.title, "Original mix");
        assert!(!needs_catalog_links(&song));
    }

    #[test]
    fn only_transient_http_failures_offer_another_read() {
        for status in [400, 401, 403, 404, 409, 410, 422, 451, 501] {
            assert!(!map_http_error(ureq::Error::StatusCode(status)).can_retry_read());
        }
        for status in [408, 429, 500, 502, 503, 504] {
            assert!(map_http_error(ureq::Error::StatusCode(status)).can_retry_read());
        }
    }

    #[test]
    fn equivalent_song_uses_the_current_storefront_only_for_missing_items() {
        let url = Url::parse("https://api.music.apple.com/v1/catalog/gb/songs/123").unwrap();
        for first in [
            Ok(None),
            Err(CoreError::ExplicitRestricted),
            Err(CoreError::AuthRequired("expired".into())),
            Err(CoreError::Network("offline".into())),
        ] {
            let mut calls = 0;
            let mut first = Some(first);
            let _ = linked_page(url.clone(), "songs", "123", |_| {
                calls += 1;
                first.take().unwrap()
            });
            assert_eq!(calls, 1);
        }
        let mut calls = 0;
        let page = linked_page(url, "songs", "123", |request| {
            calls += 1;
            if calls == 1 {
                assert_eq!(request.path(), "/v1/catalog/gb/songs/123");
                return Err(CoreError::NotFound("123".into()));
            }
            assert_eq!(request.path(), "/v1/catalog/gb/songs");
            assert!(
                request
                    .query_pairs()
                    .any(|(k, v)| k == "filter[equivalents]" && v == "123")
            );
            Ok(Some(
                serde_json::from_str(r#"{"data":[{"type":"songs","id":"456"}]}"#).unwrap(),
            ))
        })
        .unwrap()
        .unwrap();
        assert_eq!(page.data[0].id, "456");
        assert_eq!(calls, 2);
    }

    #[test]
    fn first_page_requests_keep_user_tokens_off_public_playlists() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(
                "dev".into(),
                Some("listener".into()),
            )),
            Some("us".into()),
        );
        for (id, personal, expected, user) in [
            (
                "pl.catalog",
                false,
                "/v1/catalog/us/playlists/pl.catalog",
                None,
            ),
            (
                "pl.pm-mix",
                false,
                "/v1/catalog/us/playlists/pl.pm-mix",
                Some("listener"),
            ),
            (
                "p.mine",
                true,
                "/v1/me/library/playlists/p.mine",
                Some("listener"),
            ),
        ] {
            let (url, token) = catalog.playlist_request(id, personal).unwrap();
            assert_eq!(url.path(), expected);
            assert_eq!(token.as_deref(), user);
            assert!(url.query_pairs().any(|(key, value)| key == "include"
                && value == if personal { "tracks,catalog" } else { "tracks" }));
            assert_eq!(
                url.query_pairs()
                    .any(|(key, value)| key == "include[playlists]" && value == "tracks"),
                personal
            );
            assert_eq!(
                url.query_pairs()
                    .any(|(key, _)| key == "include[library-songs]"),
                personal
            );
        }
    }

    #[test]
    fn ratings_use_the_namespace_of_the_supplied_id() {
        for (item, kind, id) in [
            (SearchResultId::Album("42".into()), "albums", "42"),
            (
                SearchResultId::Album("l.album".into()),
                "library-albums",
                "l.album",
            ),
            (
                SearchResultId::Playlist("pl.catalog".into()),
                "playlists",
                "pl.catalog",
            ),
            (
                SearchResultId::Playlist("p.saved".into()),
                "library-playlists",
                "p.saved",
            ),
            (
                SearchResultId::Song("i.imported".into()),
                "library-songs",
                "i.imported",
            ),
        ] {
            assert_eq!(rating_resource_parts(&item).unwrap(), (kind, id));
        }
        assert!(rating_resource_parts(&SearchResultId::Artist("42".into())).is_err());
    }

    #[test]
    fn concurrent_storefront_failures_share_one_attempt_and_later_calls_retry() {
        use std::{sync::mpsc, thread, time::Instant};

        let lookup = StorefrontLookup::default();
        thread::scope(|scope| {
            let (started, starting) = mpsc::channel();
            let (finish, finishing) = mpsc::channel();
            let lookup = &lookup;
            let first = scope.spawn(move || {
                lookup.resolve(|| {
                    started.send(()).unwrap();
                    finishing.recv_timeout(Duration::from_secs(5)).unwrap();
                    Err(CoreError::Network("fixture unavailable".into()))
                })
            });
            starting.recv_timeout(Duration::from_secs(5)).unwrap();
            let waiters: Vec<_> = (0..7)
                .map(|_| scope.spawn(|| lookup.resolve(|| panic!("duplicate storefront lookup"))))
                .collect();
            let deadline = Instant::now() + Duration::from_secs(4);
            // Each caller must join the in-flight attempt before it finishes.
            let joined = loop {
                if Arc::strong_count(&lookup.0.lock().unwrap()) == waiters.len() + 2 {
                    break true;
                }
                if Instant::now() >= deadline {
                    break false;
                }
                thread::yield_now();
            };
            finish.send(()).unwrap();
            assert!(joined, "storefront waiters did not join the first attempt");
            for caller in std::iter::once(first).chain(waiters) {
                assert!(
                    matches!(caller.join().unwrap(), Err(CoreError::Network(message)) if message == "fixture unavailable")
                );
            }
        });

        assert_eq!(lookup.resolve(|| Ok("gb".into())).unwrap(), "gb");
        assert_eq!(
            lookup
                .resolve(|| panic!("successful storefront is cached"))
                .unwrap(),
            "gb"
        );
    }

    #[test]
    fn obsolete_ranked_search_skips_fallback_after_failure() {
        let active = std::cell::Cell::new(true);
        let result = catalog_search_with_fallback::<u8>(
            &|| active.get(),
            || {
                active.set(false);
                Err(CoreError::Network("ranked endpoint failed".into()))
            },
            || panic!("obsolete search should skip fallback"),
        );
        assert_eq!(result.unwrap(), None);
    }

    #[test]
    fn current_ranked_search_preserves_fallback_results() {
        let result = catalog_search_with_fallback(
            &|| true,
            || Err(CoreError::Network("ranked endpoint failed".into())),
            || Ok(Some(42)),
        );
        assert_eq!(result.unwrap(), Some(42));
    }

    #[test]
    fn malformed_cached_json_is_discarded_before_retry() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider {
                developer_token: String::new(),
                music_user_token: None,
            }),
            None,
        );
        let url = Url::parse("https://example.org/page").unwrap();
        for size in [1, 128 * 1024] {
            let id = "x".repeat(size);
            let mut body = format!(r#"{{"data":[{{"id":"{id}","type":"songs"}}]}}"#);
            let page = catalog
                .parse_response::<Page>(&url, None, &Arc::new(body.as_bytes().to_vec()))
                .unwrap();
            assert_eq!(page.data[0].id, id);
            body.push('!');
            let bytes = Arc::new(body.into_bytes());
            catalog
                .responses
                .put(url.as_str(), None, 0, CATALOG_TTL, bytes.clone());
            assert!(catalog.parse_response::<Page>(&url, None, &bytes).is_err());
            assert!(catalog.responses.lookup(url.as_str(), None).0.is_none());
        }
    }

    #[test]
    fn thumbnail_reuses_the_smallest_sufficient_cached_rendition() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(String::new(), None)),
            Some("us".into()),
        );
        let url = "https://is2-ssl.mzstatic.com/image/example/96x96bb.jpg";
        for (side, value) in [(80, 1), (128, 2), (720, 3)] {
            let candidate = sized_artwork_url(url, side).unwrap();
            catalog
                .artwork
                .load(&candidate, true, 1024, [], || {
                    Ok(vec![0xff, 0xd8, 0xff, value])
                })
                .unwrap();
        }
        assert_eq!(catalog.artwork_shared(url).unwrap()[3], 2);
    }

    #[test]
    fn shared_artwork_reuses_cached_bytes_across_decoders() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(String::new(), None)),
            Some("us".into()),
        );
        let url = "https://is2-ssl.mzstatic.com/image/example/96x96bb.jpg";
        let original = catalog
            .artwork
            .load(url, false, 1024, [], || Ok(vec![0xff, 0xd8, 0xff, 42]))
            .unwrap();

        let shared = catalog.artwork_shared(url).unwrap();
        assert!(Arc::ptr_eq(&original, &shared));
        let mut owned = catalog.artwork(url).unwrap();
        owned[3] = 0;
        assert_eq!(shared[3], 42);
    }

    #[test]
    fn account_avatar_reuses_one_download_without_persisting() {
        use std::{
            io::{BufRead, BufReader, Write},
            net::TcpListener,
        };

        let directory = tempfile::tempdir().unwrap();
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(String::new(), None)),
            Some("us".into()),
        )
        .with_artwork_cache(Some(directory.path().to_owned()));
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = Url::parse(&format!(
            "http://{}/avatar.jpg",
            listener.local_addr().unwrap()
        ))
        .unwrap();
        let fixture = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut stream = BufReader::new(stream);
            for line in stream.by_ref().lines() {
                if line.unwrap().is_empty() {
                    break;
                }
            }
            stream
                .get_mut()
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n\xff\xd8\xff*")
                .unwrap();
        });

        let first = catalog.account_avatar(&url, 1024).unwrap();
        assert_eq!(*first, [0xff, 0xd8, 0xff, 42]);
        fixture.join().unwrap();
        let second = catalog.account_avatar(&url, 1024).unwrap();
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(directory.path().read_dir().unwrap().count(), 0);
    }

    #[test]
    fn album_music_videos_survive_shelf_pagination_errors() {
        let video = serde_json::json!({
            "id": "1606839682", "type": "music-videos",
            "attributes": {
                "name": "DFMU", "artistName": "Ella Mai",
                "artwork": {"url": "https://is2-ssl.mzstatic.com/image/example/{w}x{h}mv.jpg"},
                "url": "https://music.apple.com/us/music-video/dfmu/1606839682"
            }
        });
        let album = serde_json::from_value(serde_json::json!({
            "id": "1616728060", "type": "albums",
            "views": {
                "appears-on": {"next": "/invalid", "data": []},
                "related-videos": {"next": "/invalid", "data": [video.clone(), video]}
            }
        }))
        .unwrap();
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(String::new(), None)),
            Some("us".into()),
        );
        let discovery = catalog.album_discovery_from_views(album);
        let [video] = discovery.music_videos.as_slice() else {
            panic!("expected one related music video");
        };
        assert_eq!(video.id, "1606839682");
        assert_eq!(video.title, "DFMU");
        assert_eq!(video.subtitle.as_deref(), Some("Ella Mai"));
        assert_eq!(
            video.url,
            "https://music.apple.com/us/music-video/dfmu/1606839682"
        );
        assert_eq!(
            video.artwork_url.as_deref(),
            Some("https://is2-ssl.mzstatic.com/image/example/576x324mv.jpg")
        );
    }

    #[test]
    fn supplemental_artist_views_keep_their_identity_and_navigation_targets() {
        let artist: Resource = serde_json::from_value(serde_json::json!({
            "id": "artist", "type": "artists", "attributes": {"name": "Artist"}
        }))
        .unwrap();
        let mut page = ArtistPage {
            artist: artist.artist(),
            collections: Vec::new(),
            tracks: Vec::new(),
            top_songs_complete: true,
        };
        for (view, kind) in [
            ("featured-albums", "albums"),
            ("live-albums", "albums"),
            ("compilation-albums", "albums"),
            ("appears-on-albums", "albums"),
            ("similar-artists", "artists"),
            ("featured-playlists", "playlists"),
            ("top-music-videos", "music-videos"),
            ("featured-music-videos", "music-videos"),
        ] {
            assert!(ARTIST_VIEWS.split(',').any(|name| name == view));
            let url = if kind == "artists" {
                "https://music.apple.com/us/artist/fixture/42"
            } else {
                "https://music.apple.com/us/music-video/example/1"
            };
            let id = if kind == "artists" { "42" } else { view };
            let items = serde_json::from_value(serde_json::json!([
                {"id": id, "type": kind, "attributes": {
                    "name": view, "artistName": "Credit",
                    "artwork": {"url": "https://is1-ssl.mzstatic.com/image/{w}x{h}bb.{f}"},
                    "url": url
                }},
                {"id": "missing-attributes", "type": kind}
            ]))
            .unwrap();
            append_related_artist_view(&mut page, view, items);
        }
        let related = &page.artist.related;
        assert_eq!(related.featured_albums[0].id, "featured-albums");
        assert_eq!(related.live_albums[0].id, "live-albums");
        assert_eq!(related.compilation_albums[0].id, "compilation-albums");
        assert_eq!(related.appears_on_albums[0].id, "appears-on-albums");
        assert_eq!(related.similar_artists[0].id, "42");
        assert_eq!(
            related.similar_artists[0].web_url.as_deref(),
            Some("https://music.apple.com/us/artist/fixture/42")
        );
        assert_eq!(related.featured_playlists, ["featured-playlists"]);
        assert_eq!(related.top_music_videos[0].id, "top-music-videos");
        assert_eq!(related.featured_music_videos[0].id, "featured-music-videos");
        assert_eq!(
            related.top_music_videos[0].artwork_url.as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/576x324bb.jpg")
        );
        assert_eq!(page.collections.len(), 5);
        assert!(page.collections.iter().any(|collection| {
            collection.id == "appears-on-albums" && collection.subtitle == "Credit"
        }));
        assert!(page.collections.iter().any(|collection| {
            collection.id == "featured-playlists" && collection.kind == CollectionKind::Playlist
        }));
    }

    #[test]
    fn reconcile_lost_append_response_checks_prefix_media_and_occurrence_count() {
        let entry = |kind: &str, id: &str, catalog: &str| PlaylistEntry {
            kind: kind.into(),
            id: id.into(),
            catalog_id: Some(catalog.into()),
            title: String::new(),
            artist: String::new(),
            isrc: None,
        };
        let prefix = [entry("library-songs", "i.1", "1")];
        let video = entry("library-music-videos", "i.2", "2");
        let body = PlaylistTracks {
            data: vec![playlist_track(&SearchResultId::MusicVideo("2".into())).unwrap()],
        };
        let lost = || Err(CoreError::Network("lost response".into()));
        let expected = vec![prefix[0].clone(), video.clone()];
        assert!(reconcile_tracks(&prefix, &body, lost, || Ok(expected.clone())).is_ok());
        for wrong in [
            vec![prefix[0].clone(), entry("library-songs", "i.2", "2")],
            vec![video.clone(), prefix[0].clone()],
            vec![prefix[0].clone(), video.clone(), video],
            prefix.to_vec(),
        ] {
            assert!(matches!(
                reconcile_tracks(&prefix, &body, || Ok(()), || Ok(wrong)),
                Err(CoreError::PlaylistChanged)
            ));
        }
        assert!(matches!(
            reconcile_tracks(&prefix, &body, lost, || Ok(prefix.to_vec())),
            Err(CoreError::Network(_))
        ));
        assert!(matches!(
            reconcile_tracks(
                &prefix,
                &body,
                || Err(CoreError::AuthRequired("expired".into())),
                || panic!("definitive rejection")
            ),
            Err(CoreError::AuthRequired(_))
        ));
    }

    #[test]
    fn personal_playlist_recovers_missing_and_retired_ids_across_pages() {
        let row = |kind: &str, id: &str, title: &str| -> Resource {
            serde_json::from_value(serde_json::json!({
                "type": kind, "id": id,
                "attributes": {"name": title, "artistName": "Artist", "albumName": "Album"}
            }))
            .unwrap()
        };
        let mut library = [
            row("library-songs", "i.a", "A"),
            row("library-music-videos", "i.video", "Video"),
            row("library-songs", "i.b", "B"),
            row("library-songs", "i.a", "A"),
            row("library-songs", "i.other", "Unrelated"),
        ];
        library[2] = serde_json::from_value(serde_json::json!({
            "type": "library-songs", "id": "i.b",
            "attributes": {"name":"B", "albumName":"Album", "artistName":"Artist", "playParams":{"catalogId":"99"}}
        })).unwrap();
        let mut slots = vec![
            row("songs", "1", "A"),
            row("music-videos", "2", "Video"),
            row("songs", "3", "B"),
            row("songs", "1", "A"),
            row("songs", "4", "Different"),
        ]
        .into_iter();
        for page in library.chunks_mut(2) {
            attach_playlist_songs(page, &mut slots);
        }
        assert_eq!(
            library
                .iter()
                .filter_map(|entry| entry.playlist_entry().track_id().map(str::to_owned))
                .collect::<Vec<_>>(),
            ["1", "3", "1", "i.other"]
        );
        assert_eq!(library[2].playlist_entry().catalog_id.as_deref(), Some("3"));
    }

    #[test]
    fn unavailable_songs_keep_their_edit_positions() {
        let raw: Vec<Resource> = serde_json::from_value(serde_json::json!([
            {"id":"i.local","type":"library-songs","attributes":{"name":"Local"}},
            {"id":"i.ok","type":"library-songs","attributes":{"playParams":{"catalogId":"10"}}},
            {"id":"i.old","type":"library-songs","relationships":{"catalog":{"data":[
                {"type":"songs","id":"20","attributes":{"name":"Retired"}}
            ]}}},
            {"id":"i.local","type":"library-songs","attributes":{"name":"Local"}}
        ]))
        .unwrap();
        let visible: Vec<_> = raw.iter().filter_map(Resource::playlist_song).collect();
        assert_eq!(visible.len(), 4);
        assert_eq!(
            visible.iter().map(Track::is_playable).collect::<Vec<_>>(),
            [false, true, false, false]
        );
        for (entry, track) in raw.iter().zip(&visible) {
            assert_eq!(entry.playlist_entry().track_id(), Some(track.id.as_str()));
        }
    }

    #[test]
    fn stale_playlist_details_block_the_patch() {
        let current: Resource = serde_json::from_value(serde_json::json!({
            "type":"library-playlists","id":"p.list",
            "attributes":{"name":"Mix","description":{"standard":"New"},"isPublic":false}
        }))
        .unwrap();
        let mut previous = PlaylistDetails {
            name: "Mix".into(),
            description: "New".into(),
            is_public: Some(false),
        };
        validate_playlist_details(&current, &previous).unwrap();
        previous.description = "Old".into();
        assert!(matches!(
            validate_playlist_details(&current, &previous),
            Err(CoreError::PlaylistChanged)
        ));
        previous.description = "New".into();
        previous.is_public = Some(true);
        assert!(matches!(
            validate_playlist_details(&current, &previous),
            Err(CoreError::PlaylistChanged)
        ));
    }

    #[test]
    fn editable_entries_name_the_same_rows_as_the_track_list() {
        let entries: Vec<Resource> = serde_json::from_value(serde_json::json!([
            {"id": "i.first", "type": "library-songs", "attributes": {"playParams": {"catalogId": "10"}}},
            {"id": "i.video", "type": "library-music-videos", "attributes": {"playParams": {"catalogId": "11"}}},
            {"id": "i.unmatched", "type": "library-songs"},
            {"id": "i.related", "type": "library-songs", "relationships": {"catalog": {"data": [
                {"id": "20", "type": "songs", "attributes": {"name": "Song"}}
            ]}}},
            {"id": "30", "type": "songs"}
        ]))
        .unwrap();
        // Gestures address visible rows, so both views must agree on them.
        for entry in &entries {
            let track = entry.playlist_song();
            assert_eq!(
                entry.playlist_entry().track_id(),
                track.as_ref().map(|track| track.id.as_str())
            );
        }
    }

    #[test]
    fn pin_pagination_stays_on_apples_web_api() {
        let pins = continuation_url("/v1/me/library/pins?offset=10", LIBRARY_PIN_OPTIONS).unwrap();
        let playlists = continuation_url(
            "/v1/me/library/playlists?offset=10",
            LIBRARY_PLAYLIST_OPTIONS,
        )
        .unwrap();
        assert_eq!(pins.host_str(), Some(WEB_API_HOST));
        assert_eq!(playlists.host_str(), Some("api.music.apple.com"));
        assert!(
            pins.query_pairs()
                .any(|(key, value)| key == "meta" && value == "libraryPin")
        );
    }

    #[test]
    fn renewed_playlist_signatures_share_artwork_identity() {
        let base = "https://store-035.blobstore.apple.com/cover.png";
        let first = format!("{base}?X-Amz-Date=first&X-Amz-Signature=one&versionId=42");
        let second = format!("{base}?versionId=42&X-Amz-Signature=two&X-Amz-Date=second");
        let different = format!("{base}?versionId=43&X-Amz-Signature=two");
        assert_eq!(
            library_artwork_identity(&first),
            library_artwork_identity(&second)
        );
        assert_eq!(
            library_artwork_identity(&first).as_deref(),
            Some("https://store-035.blobstore.apple.com/cover.png?versionId=42")
        );
        assert_ne!(
            library_artwork_identity(&first),
            library_artwork_identity(&different)
        );
        assert!(
            library_artwork_identity("https://example.test/cover.png?X-Amz-Signature=one")
                .is_none()
        );
    }

    #[test]
    fn artwork_renditions_preserve_the_source_crop_and_signed_originals() {
        let album = "https://is1-ssl.mzstatic.com/image/thumb/Music200/example.jpg/480x480bb.jpg";
        let editor = "https://is1-ssl.mzstatic.com/image/thumb/Music200/example.png/480x240cc.png";
        let signed = "https://store-035.blobstore.apple.com/image/cover.png?signature=fixture";
        assert!(
            sized_artwork_url(album, 96)
                .unwrap()
                .ends_with("/96x96bb.jpg")
        );
        assert!(
            sized_artwork_url(album, 128)
                .unwrap()
                .ends_with("/128x128bb.jpg")
        );
        let medium = sized_artwork_url(album, 144).unwrap();
        assert!(medium.ends_with("/144x144bb.webp"));
        assert!(
            jpeg_artwork_alternative(&medium)
                .unwrap()
                .ends_with("/144x144bb.jpg")
        );
        assert!(
            sized_artwork_url(editor, 96)
                .unwrap()
                .ends_with("/96x48cc.png")
        );
        assert_eq!(sized_artwork_url(signed, 96), None);
    }
    use cortland_core::SearchResultId;

    #[test]
    fn web_search_keeps_the_mixed_top_order_and_category_details() {
        let results = catalog_search_results(
            serde_json::from_value(serde_json::json!({
                "song": {"data": [{
                    "id": "1", "type": "songs", "attributes": {"name": "Song"},
                    "relationships": {"albums": {"data": [{"id": "2", "type": "albums"}]}}
                }]},
                "top": {"data": [
                    {"id": "radio", "type": "stations"},
                    {"id": "2", "type": "albums", "attributes": {"name": "Album"}},
                    {"id": "1", "type": "songs", "attributes": {"name": "Song"}},
                    {"id": "1", "type": "songs"}
                ]}
            }))
            .unwrap(),
        );

        assert_eq!(
            results.top_results,
            [
                SearchResultId::Album("2".into()),
                SearchResultId::Song("1".into())
            ]
        );
        assert_eq!(results.tracks.len(), 1);
        assert_eq!(results.tracks[0].album_id.as_deref(), Some("2"));
        assert_eq!(results.collections[0].title, "Album");
    }

    #[test]
    fn accepts_signed_playlist_artwork_on_apple_hosts_only() {
        for url in [
            "https://is1-ssl.mzstatic.com/image/cover.jpg",
            "https://store-035.blobstore.apple.com/cover?signature=fixture",
        ] {
            assert!(artwork_limit(&Url::parse(url).unwrap()).is_some());
        }
        for url in [
            "http://store-035.blobstore.apple.com/cover",
            "https://store-035.blobstore.apple.com.evil.test/cover",
            "https://store-abc.blobstore.apple.com/cover",
            "https://user@store-035.blobstore.apple.com/cover",
            "https://store-035.blobstore.apple.com:8080/cover",
        ] {
            assert!(artwork_limit(&Url::parse(url).unwrap()).is_none());
        }
    }

    #[test]
    fn stored_albums_replay_after_relaunch_and_refresh_behind_the_reader() {
        use std::sync::atomic::AtomicUsize;
        use std::time::Instant;

        let page = |name: &str| {
            serde_json::json!({"data":[{"type":"albums","id":"1","attributes":{
                "name":name,"isComplete":true,"releaseDate":"1999-01-01"}}]})
            .to_string()
        };
        let directory = tempfile::tempdir().unwrap();
        let requests = Arc::new(AtomicUsize::new(0));
        let launch = |status: u16, body: String| {
            let mut catalog = AppleCatalog::new(
                Arc::new(crate::StaticTokenProvider::new(
                    "developer-secret".into(),
                    Some("listener-secret".into()),
                )),
                Some("us".into()),
            )
            .with_artwork_cache(Some(directory.path().to_owned()));
            let requests = requests.clone();
            catalog.agent = ureq::config::Config::builder()
                .middleware(
                    move |_: ureq::http::Request<ureq::SendBody>,
                          _: ureq::middleware::MiddlewareNext| {
                        requests.fetch_add(1, Ordering::Relaxed);
                        Ok(ureq::http::Response::builder()
                            .status(status)
                            .body(ureq::Body::builder().data(body.clone()))
                            .unwrap())
                    },
                )
                .build()
                .into();
            catalog
        };
        let name = |catalog: &AppleCatalog, token: Option<&str>| {
            let url = catalog.catalog_url(&["albums", "1"]).unwrap();
            catalog
                .request::<serde_json::Value>(&url, token)
                .map(|page| page["data"][0]["attributes"]["name"].clone())
        };
        let files = || -> Vec<PathBuf> {
            let albums = directory.path().join("albums");
            std::fs::read_dir(albums).map_or(Vec::new(), |entries| {
                entries
                    .map(|entry| entry.unwrap().path())
                    .filter(|path| {
                        path.extension().is_none()
                            && !path
                                .file_name()
                                .unwrap()
                                .to_string_lossy()
                                .starts_with(".tmp")
                    })
                    .collect()
            })
        };
        let wait = |done: &dyn Fn() -> bool| {
            let start = Instant::now();
            while !done() {
                assert!(start.elapsed() < Duration::from_secs(5));
                std::thread::sleep(Duration::from_millis(5));
            }
        };

        // Personalized responses never reach the disk.
        let first = launch(200, page("Old"));
        assert_eq!(name(&first, Some("listener-secret")).unwrap(), "Old");
        assert!(files().is_empty());
        assert_eq!(name(&first, None).unwrap(), "Old");
        wait(&|| !files().is_empty());
        let stored = files().pop().unwrap();
        let text = std::fs::read_to_string(&stored).unwrap();
        assert!(!text.contains("secret"));

        // A page inside its lifetime needs no request after a relaunch.
        let sent = requests.load(Ordering::Relaxed);
        assert_eq!(name(&launch(200, page("New")), None).unwrap(), "Old");
        assert_eq!(requests.load(Ordering::Relaxed), sent);

        let (saved, rest) = text.split_once(' ').unwrap();
        let aged = format!("{} {rest}", saved.parse::<u64>().unwrap() - 3600);
        std::fs::write(&stored, &aged).unwrap();
        let catalog = launch(200, page("New"));
        assert_eq!(name(&catalog, None).unwrap(), "Old");
        wait(&|| name(&catalog, None).unwrap() == "New");
        assert_eq!(requests.load(Ordering::Relaxed), sent + 1);
        assert!(std::fs::read_to_string(&stored).unwrap().contains("New"));

        // A withdrawn album disappears. A failed refresh keeps the page.
        std::fs::write(&stored, &aged).unwrap();
        let catalog = launch(503, String::new());
        assert_eq!(name(&catalog, None).unwrap(), "Old");
        wait(&|| requests.load(Ordering::Relaxed) == sent + 2);
        assert!(stored.exists());
        let catalog = launch(404, String::new());
        assert_eq!(name(&catalog, None).unwrap(), "Old");
        wait(&|| !stored.exists());
        wait(&|| matches!(name(&catalog, None), Err(CoreError::NotFound(_))));
    }
}
