mod abort;
mod cloud;

pub(super) use abort::{Abort, abortable};
use cortland_core::{
    AudioQuality, CoreError, CoreResult, PlaybackPreference, StereoQuality, TokenProvider,
};
use cortland_native::cloud::response_error;
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    collections::HashMap,
    io::Read,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use ureq::{
    http::{Response, header},
    unversioned::{
        resolver::DefaultResolver,
        transport::{ConnectProxyConnector, Connector, RustlsConnector, TcpConnector},
    },
};
use url::Url;

const API: &str = "https://amp-api.music.apple.com";
const PLAYLIST_LIMIT: u64 = 3 * 1024 * 1024;
const RESOURCE_LIMIT: u64 = 32 * 1024 * 1024;
// Covers the largest cached segment. A shorter reservation would regrow the
// buffer while reading and leave its slack in the segment cache.
const MAX_BODY_RESERVATION: u64 = super::segments::MAX_CACHED_SEGMENT_BYTES as u64;
const MAX_REDIRECTS: u8 = 5;
const STREAM_CACHE_TTL: Duration = Duration::from_secs(600);
const MAX_STREAM_CACHE_ENTRIES: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteRange {
    pub offset: u64,
    pub length: u64,
}

impl ByteRange {
    fn end(self) -> CoreResult<u64> {
        if (1..=RESOURCE_LIMIT).contains(&self.length) {
            self.offset.checked_add(self.length - 1)
        } else {
            None
        }
        .ok_or_else(|| playback("Invalid media byte range"))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub struct MediaResource {
    pub url: Arc<Url>,
    pub byte_range: Option<ByteRange>,
}

#[derive(Clone)]
pub struct Segment {
    pub start_seconds: f64,
    pub duration_seconds: f64,
    pub resource: MediaResource,
    /// Opaque FairPlay URI for the licensed playback backend.
    pub key_uri: Arc<str>,
}

#[derive(Clone, Debug)]
pub struct StreamPlaylist {
    pub init: MediaResource,
    pub segments: Vec<Segment>,
    /// Advertised source format. Confirm it against decoded media before displaying it.
    pub quality: AudioQuality,
    pub protected: bool,
}

// Debug formatting is recursive through StreamPlaylist. Only include
// timing and range information, never signed locations or key identifiers.
impl std::fmt::Debug for MediaResource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaResource")
            .field("byte_range", &self.byte_range)
            .finish_non_exhaustive()
    }
}

impl std::fmt::Debug for Segment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Segment")
            .field("start_seconds", &self.start_seconds)
            .field("duration_seconds", &self.duration_seconds)
            .field("resource", &self.resource)
            .finish_non_exhaustive()
    }
}

#[derive(Clone)]
pub struct StreamSource {
    upload_catalog: Arc<cortland_apple::AppleCatalog>,
    pub(super) cloud: Arc<cortland_native::cloud::CloudLibrary>,
    agent: ureq::Agent,
    tokens: Arc<dyn TokenProvider>,
    storefront_override: Option<String>,
    user_storefront: Arc<Mutex<Option<String>>>,
    master_cache: Arc<Mutex<HashMap<String, (Instant, MasterPlaylist)>>>,
    playlist_cache: Arc<Mutex<HashMap<String, (Instant, StreamPlaylist)>>>,
}

#[derive(Deserialize)]
struct AppleResponse<T> {
    data: Vec<T>,
}

#[derive(Deserialize)]
struct Storefront {
    id: String,
}

fn single_record<T>(mut records: Vec<T>) -> CoreResult<Option<T>> {
    if records.len() > 1 {
        return Err(playback("Ambiguous Apple Music catalog response"));
    }
    Ok(records.pop())
}

fn playback_song(
    storefront: &str,
    id: &str,
    mut get: impl FnMut(&str) -> CoreResult<Option<Song>>,
) -> CoreResult<Song> {
    let songs = format!("/v1/catalog/{storefront}/songs");
    if let Some(song) = get(&format!("{songs}/{id}?extend=extendedAssetUrls"))? {
        if song.id != id {
            return Err(playback("Unexpected Apple Music song ID"));
        }
        return Ok(song);
    }
    // A saved catalog ID can disappear when a release is replaced. Only Apple
    // can identify a playable equivalent in the subscriber's storefront.
    let song = get(&format!(
        "{songs}?filter%5Bequivalents%5D={id}&extend=extendedAssetUrls"
    ))?
    .ok_or(CoreError::Unavailable(
        "This song in your Apple Music storefront",
    ))?;
    if song.id.is_empty() || song.id.len() > 20 || !song.id.bytes().all(|b| b.is_ascii_digit()) {
        return Err(playback("Invalid Apple Music equivalent song ID"));
    }
    Ok(song)
}

#[derive(Deserialize)]
struct Song {
    id: String,
    attributes: SongAttributes,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SongAttributes {
    extended_asset_urls: Option<AssetUrls>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AssetUrls {
    enhanced_hls: Option<String>,
}

impl StreamSource {
    fn client_config() -> ureq::config::Config {
        ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .max_idle_connections(32)
            .max_idle_connections_per_host(16)
            // Apple's audio CDN keeps idle connections for at least 95 seconds. Reuse
            // one for a skip after a pause instead of repeating DNS, TCP and TLS.
            .max_idle_age(Duration::from_secs(90))
            .build()
    }

    pub fn new(tokens: Arc<dyn TokenProvider>, storefront: Option<String>) -> Self {
        // ureq's default chain, with aborts checked between TCP and TLS.
        let connector =
            ().chain(ConnectProxyConnector::default())
                .chain(TcpConnector::default())
                .chain(abort::AbortConnector)
                .chain(RustlsConnector::default());
        let agent =
            ureq::Agent::with_parts(Self::client_config(), connector, DefaultResolver::default());
        Self {
            agent,
            upload_catalog: Arc::new(cortland_apple::AppleCatalog::new(tokens.clone(), None)),
            cloud: Arc::new(cortland_native::cloud::CloudLibrary::new(tokens.clone())),
            tokens,
            storefront_override: storefront,
            user_storefront: Arc::default(),
            master_cache: Arc::default(),
            playlist_cache: Arc::default(),
        }
    }

    /// The production client without TLS, sending every host to one local server.
    #[cfg(test)]
    pub(super) fn loopback(tokens: Arc<dyn TokenProvider>, server: std::net::SocketAddr) -> Self {
        let connector =
            ().chain(TcpConnector::default())
                .chain(abort::AbortConnector)
                .chain(tests::ClearMedia);
        let resolver = tests::Loopback(server);
        Self {
            agent: ureq::Agent::with_parts(Self::client_config(), connector, resolver),
            ..Self::new(tokens, Some("us".into()))
        }
    }

    pub(super) fn prewarm_storefront(&self) {
        if self.storefront_override.is_some()
            || self
                .user_storefront
                .lock()
                .ok()
                .is_some_and(|slot| slot.is_some())
        {
            return;
        }
        let source = self.clone();
        let _ = std::thread::Builder::new()
            .name("cortland-storefront-prewarm".into())
            .spawn(move || {
                let _ = source.storefront();
            });
    }

    pub(super) fn invalidate_song(&self, song_id: &str) {
        if let Ok(mut masters) = self.master_cache.lock()
            && let Some((_, master)) = masters.remove(song_id)
            && let Ok(mut playlists) = self.playlist_cache.lock()
        {
            for rendition in &master.renditions {
                playlists.remove(rendition.url.as_str());
            }
        }
    }

    pub(super) fn master(&self, song_id: &str) -> CoreResult<MasterPlaylist> {
        if !(1..=24).contains(&song_id.len()) || !song_id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return Err(CoreError::Unavailable("Playback for non-catalog songs"));
        }
        if let Some(master) = self.cached_master(song_id) {
            return Ok(master);
        }
        self.fetch_master(song_id)
    }

    pub(super) fn cached_master(&self, song_id: &str) -> Option<MasterPlaylist> {
        if let Ok(mut cache) = self.master_cache.lock()
            && let Some((expires_at, playlist)) = cache.get(song_id)
        {
            if Instant::now() < *expires_at {
                return Some(playlist.clone());
            }
            cache.remove(song_id);
        }
        None
    }

    pub(super) fn fetch_master(&self, song_id: &str) -> CoreResult<MasterPlaylist> {
        let storefront = self.storefront()?;
        let song = playback_song(&storefront, song_id, |path| self.api(path))?;
        let master_uri = song
            .attributes
            .extended_asset_urls
            .and_then(|assets| assets.enhanced_hls)
            .ok_or(CoreError::Unavailable("A stream for this song"))?;
        let (url, body) = self.get_playlist(Url::parse(&master_uri).map_err(|_| bad_url())?)?;
        let master = MasterPlaylist::parse(song.id, &url, &body)?;
        if let Ok(mut cache) = self.master_cache.lock() {
            if cache.len() >= MAX_STREAM_CACHE_ENTRIES
                && let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, (expires_at, _))| *expires_at)
                    .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            }
            cache.insert(
                song_id.to_owned(),
                (Instant::now() + STREAM_CACHE_TTL, master.clone()),
            );
        }
        Ok(master)
    }

    pub(super) fn playlist(&self, rendition: &Rendition) -> CoreResult<StreamPlaylist> {
        let key = rendition.url.as_str();
        if let Ok(mut cache) = self.playlist_cache.lock()
            && let Some((expires_at, playlist)) = cache.get(key)
        {
            if Instant::now() < *expires_at {
                return Ok(playlist.clone());
            }
            cache.remove(key);
        }
        let (media_url, media) = self.get_playlist(rendition.url.clone())?;
        let playlist = parse_media_playlist(&media_url, &media, rendition.quality)?;
        if let Ok(mut cache) = self.playlist_cache.lock() {
            if cache.len() >= MAX_STREAM_CACHE_ENTRIES
                && let Some(oldest) = cache
                    .iter()
                    .min_by_key(|(_, (expires_at, _))| *expires_at)
                    .map(|(key, _)| key.clone())
            {
                cache.remove(&oldest);
            }
            cache.insert(
                key.to_owned(),
                (Instant::now() + STREAM_CACHE_TTL, playlist.clone()),
            );
        }
        Ok(playlist)
    }

    /// Look up new signed URLs for a playlist whose old ones were rejected.
    /// Playback continues only if the segments and their keys are unchanged.
    pub(super) fn renew_playlist(
        &self,
        song_id: &str,
        rendition: &Rendition,
        current: &StreamPlaylist,
    ) -> Option<StreamPlaylist> {
        self.invalidate_song(song_id);
        if let Ok(mut playlists) = self.playlist_cache.lock() {
            playlists.remove(rendition.url.as_str());
        }
        let master = self.fetch_master(song_id).ok()?;
        let renewed = master
            .renditions
            .iter()
            .find(|next| next.quality == rendition.quality && next.bandwidth == rendition.bandwidth)
            .and_then(|next| self.playlist(next).ok())?;
        let same = renewed.init.byte_range == current.init.byte_range
            && renewed.segments.len() == current.segments.len()
            && renewed
                .segments
                .iter()
                .zip(&current.segments)
                .all(|(new, old)| {
                    new.key_uri == old.key_uri
                        && new.start_seconds == old.start_seconds
                        && new.duration_seconds == old.duration_seconds
                        && new.resource.byte_range == old.resource.byte_range
                });
        same.then_some(renewed)
    }

    pub fn fetch(&self, resource: &MediaResource) -> CoreResult<Vec<u8>> {
        match self.fetch_once(resource) {
            Ok(bytes) => Ok(bytes),
            // Retry once on transient transport/CDN errors (e.g. a closed idle keep-alive socket).
            Err(CoreError::Network(_)) => self.fetch_once(resource),
            Err(error) => Err(error),
        }
    }

    pub(super) fn fetch_once(&self, resource: &MediaResource) -> CoreResult<Vec<u8>> {
        let (_, response) = self.cdn_request((*resource.url).clone(), resource.byte_range)?;
        media_bytes(response, resource.byte_range)
    }

    /// Download a segment into `sink`, which can be read before the end.
    pub(super) fn fetch_into(&self, resource: &MediaResource, sink: &dyn Sink) -> CoreResult<()> {
        let range = resource.byte_range;
        let (_, mut response) = self.cdn_request((*resource.url).clone(), range)?;
        let limit = media_limit(&response, range)?;
        let declared = response.body().content_length();
        let expected = range.map(|range| range.length).or(declared);
        if declared.is_some_and(|length| length > limit) {
            return Err(playback("Apple Music response exceeds its size limit"));
        }
        sink.begin(expected.map(|length| length as usize));
        let mut body = response.body_mut().as_reader();
        let mut block = vec![0; 64 * 1024];
        let mut received = 0;
        loop {
            let count = body
                .read(&mut block)
                .map_err(|_| CoreError::Network("Apple Music response interrupted".into()))?;
            if count == 0 {
                break;
            }
            received += count as u64;
            if received > limit {
                return Err(playback("Apple Music response exceeds its size limit"));
            }
            sink.append(&block[..count]);
        }
        if received == 0 || expected.is_some_and(|length| length != received) {
            return Err(CoreError::Network("Incomplete media byte range".into()));
        }
        Ok(())
    }

    fn storefront(&self) -> CoreResult<String> {
        if let Some(storefront) = &self.storefront_override {
            return validate_storefront(storefront);
        }
        if let Some(storefront) = self.user_storefront.lock().unwrap().clone() {
            return Ok(storefront);
        }
        let storefront: Storefront = self
            .api("/v1/me/storefront")?
            .ok_or_else(|| CoreError::NotFound("Apple Music account storefront".into()))?;
        let storefront = validate_storefront(&storefront.id)?;
        *self.user_storefront.lock().unwrap() = Some(storefront.clone());
        Ok(storefront)
    }

    fn api<T: DeserializeOwned>(&self, path: &str) -> CoreResult<Option<T>> {
        let user = self.tokens.media_user_token()?.ok_or_else(sign_in)?;
        playback_record(self.tokens.as_ref(), |developer| {
            self.agent
                .get(format!("{API}{path}"))
                .header(header::AUTHORIZATION, format!("Bearer {developer}"))
                .header("Music-User-Token", user.as_str())
                .call()
                .map_err(|_| CoreError::Network("Apple Music catalog request failed".into()))
        })
    }

    fn get_playlist(&self, url: Url) -> CoreResult<(Url, String)> {
        let (url, mut response) = self.cdn_request(url, None)?;
        if response.status() != 200 {
            return Err(response_error(&response));
        }
        let bytes = limited_body(&mut response, PLAYLIST_LIMIT)?;
        let body =
            String::from_utf8(bytes).map_err(|_| playback("Invalid HLS playlist encoding"))?;
        Ok((url, body))
    }

    fn cdn_request(
        &self,
        mut url: Url,
        range: Option<ByteRange>,
    ) -> CoreResult<(Url, Response<ureq::Body>)> {
        let range_header = range
            .map(|range| Ok::<_, CoreError>(format!("bytes={}-{}", range.offset, range.end()?)))
            .transpose()?;
        // Catalog credentials never enter the CDN request or its redirect chain.
        for _ in 0..=MAX_REDIRECTS {
            check_media_url(&url)?;
            let mut request = self
                .agent
                .get(url.as_str())
                .header(header::ACCEPT_ENCODING, "identity");
            if let Some(range) = &range_header {
                request = request.header(header::RANGE, range.as_str());
            }
            let response = request
                .call()
                .map_err(|_| CoreError::Network("Apple Music media request failed".into()))?;
            if !matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) {
                return Ok((url, response));
            }
            let redirect = response
                .headers()
                .get(header::LOCATION)
                .and_then(|value| value.to_str().ok())
                .ok_or_else(bad_url)?;
            url = media_url(&url, redirect)?;
        }
        Err(playback("Too many Apple Music media redirects"))
    }
}

// A rejected asset or storefront lookup does not establish that library
// access was revoked. Keep the HTTP status for the playback caller.
fn playback_record<T: DeserializeOwned>(
    tokens: &dyn TokenProvider,
    send: impl FnMut(&str) -> CoreResult<Response<ureq::Body>>,
) -> CoreResult<Option<T>> {
    let mut response = cortland_apple::read_with_renewal(tokens, &|| true, send)?;
    match response.status().as_u16() {
        200 => {}
        404 => return Ok(None),
        _ => return Err(response_error(&response)),
    }
    let bytes = limited_body(&mut response, PLAYLIST_LIMIT)?;
    let page: AppleResponse<T> = serde_json::from_slice(&bytes)
        .map_err(|_| playback("Invalid Apple Music catalog response"))?;
    single_record(page.data)
}

fn sign_in() -> CoreError {
    CoreError::AuthRequired("Sign in to the Apple Music subscriber profile".into())
}

fn playback(detail: &str) -> CoreError {
    CoreError::Playback(detail.into())
}

fn bad_url() -> CoreError {
    playback("Invalid Apple Music media URL")
}

// Retry only idempotent foreground reads. Lookahead already falls back to demand
// fetching. A long-running request must not start another full timeout on failure.
pub(super) fn read_for_playback<T>(
    cancelled: &(impl Abort + ?Sized),
    mut read: impl FnMut() -> CoreResult<T>,
) -> CoreResult<T> {
    let check = || {
        if cancelled.aborted() {
            Err(super::stopped())
        } else {
            Ok(())
        }
    };
    check()?;
    let started = std::time::Instant::now();
    let mut result = read();
    check()?;
    if result.as_ref().is_err_and(CoreError::can_retry_read)
        && started.elapsed() < Duration::from_secs(3)
    {
        result = read();
        check()?;
    }
    result
}

/// Receives a media body while it downloads.
pub(super) trait Sink {
    /// Start over with an empty body. A retry replaces every earlier byte.
    fn begin(&self, size: Option<usize>);
    fn append(&self, bytes: &[u8]);
}

fn media_bytes(
    mut response: Response<ureq::Body>,
    range: Option<ByteRange>,
) -> CoreResult<Vec<u8>> {
    let limit = media_limit(&response, range)?;
    let bytes = limited_body(&mut response, limit)?;
    if range.is_some_and(|range| bytes.len() as u64 != range.length) {
        return Err(CoreError::Network("Incomplete media byte range".into()));
    }
    Ok(bytes)
}

/// Check that a response carries the requested media, and return its size limit.
fn media_limit(response: &Response<ureq::Body>, range: Option<ByteRange>) -> CoreResult<u64> {
    if !response.status().is_success() {
        return Err(response_error(response));
    }
    let limit = match range {
        Some(range) => {
            let has_matching_range = response
                .headers()
                .get(header::CONTENT_RANGE)
                .and_then(|value| value.to_str().ok())
                .is_some_and(|value| matches_content_range(value, range));
            if response.status() != 206 || !has_matching_range {
                return Err(playback("Media byte range did not match the request"));
            }
            range.length
        }
        None => {
            if response.status() != 200 {
                return Err(response_error(response));
            }
            RESOURCE_LIMIT
        }
    };
    if response
        .headers()
        .get(header::CONTENT_ENCODING)
        .is_some_and(|value| value != "identity")
    {
        return Err(playback("Unexpected media content encoding"));
    }
    Ok(limit)
}

fn validate_storefront(value: &str) -> CoreResult<String> {
    if value.len() != 2 || !value.bytes().all(|byte| byte.is_ascii_lowercase()) {
        return Err(playback("Invalid Apple Music storefront"));
    }
    Ok(value.into())
}

fn check_media_url(url: &Url) -> CoreResult<()> {
    if !cortland_native::cloud::is_apple_media_url(url) {
        return Err(bad_url());
    }
    Ok(())
}

fn media_url(base: &Url, reference: &str) -> CoreResult<Url> {
    if reference.is_empty() {
        return Err(bad_url());
    }
    let url = base.join(reference).map_err(|_| bad_url())?;
    check_media_url(&url)?;
    Ok(url)
}

fn limited_body(response: &mut Response<ureq::Body>, limit: u64) -> CoreResult<Vec<u8>> {
    // Bound the allocation before reading, even if a fixed-length response stalls.
    let declared = response.body().content_length();
    if declared.is_some_and(|length| length > limit) {
        return Err(playback("Apple Music response exceeds its size limit"));
    }
    let capacity = declared
        .filter(|&length| length <= MAX_BODY_RESERVATION)
        .unwrap_or_default();
    let mut bytes = Vec::with_capacity(capacity as usize);
    response
        .body_mut()
        .as_reader()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| CoreError::Network("Apple Music response interrupted".into()))?;
    if bytes.len() as u64 > limit {
        return Err(playback("Apple Music response exceeds its size limit"));
    }
    if bytes.is_empty() || declared.is_some_and(|length| length != bytes.len() as u64) {
        return Err(CoreError::Network("Incomplete Apple Music response".into()));
    }
    Ok(bytes)
}

fn matches_content_range(header: &str, range: ByteRange) -> bool {
    let Ok(end) = range.end() else {
        return false;
    };
    let Some(total) = header.strip_prefix(&format!("bytes {}-{end}/", range.offset)) else {
        return false;
    };
    total == "*" || total.parse::<u64>().is_ok_and(|total| total > end)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RenditionChoice {
    Exact(PlaybackPreference),
    Preferred { atmos: bool, quality: StereoQuality },
}

impl RenditionChoice {
    fn priority(self, quality: AudioQuality) -> Option<u8> {
        match self {
            Self::Exact(preference) => accepts_quality(preference, quality).then_some(0),
            Self::Preferred {
                atmos,
                quality: stereo,
            } => match quality {
                AudioQuality::DolbyAtmos if atmos => Some(3),
                AudioQuality::HiResLossless { .. } if stereo == StereoQuality::HiResLossless => {
                    Some(2)
                }
                AudioQuality::Lossless { .. } if stereo != StereoQuality::HighQuality => Some(1),
                AudioQuality::Aac256 => Some(0),
                _ => None,
            },
        }
    }

    pub(super) fn prefers_atmos(self) -> bool {
        self.priority(AudioQuality::DolbyAtmos).is_some()
    }

    pub(super) fn accepts_format(self, format: crate::native::StreamFormat) -> bool {
        match self {
            Self::Exact(preference) => format.matches(preference),
            Self::Preferred { .. } => format.quality.is_some_and(|quality| {
                self.priority(if quality == AudioQuality::LossyStereo {
                    AudioQuality::Aac256
                } else {
                    quality
                })
                .is_some()
            }),
        }
    }
}

#[derive(Clone)]
pub(super) struct MasterPlaylist {
    pub(super) song_id: String,
    renditions: Vec<Rendition>,
}

impl MasterPlaylist {
    fn parse(song_id: String, base: &Url, body: &str) -> CoreResult<Self> {
        Ok(Self {
            song_id,
            renditions: parse_renditions(base, body)?,
        })
    }

    pub(super) fn select(&self, choice: RenditionChoice) -> CoreResult<&Rendition> {
        self.renditions
            .iter()
            .rev()
            .filter_map(|rendition| Some((choice.priority(rendition.quality)?, rendition)))
            .max_by_key(|(priority, rendition)| (*priority, rendition.rank()))
            .map(|(_, rendition)| rendition)
            .ok_or(CoreError::Unavailable(
                "The requested audio quality for this song",
            ))
    }
}

#[derive(Clone, PartialEq, Eq)]
pub(super) struct Rendition {
    url: Url,
    quality: AudioQuality,
    bandwidth: u32,
}

fn parse_renditions(base: &Url, master: &str) -> CoreResult<Vec<Rendition>> {
    let mut lines = playlist_lines(master)?;
    let groups = audio_groups(master);
    let mut renditions = Vec::new();
    while let Some(line) = lines.next() {
        let Some(info) = line.strip_prefix("#EXT-X-STREAM-INF:") else {
            continue;
        };
        let Some(next) = lines.peek().copied().filter(|line| !line.starts_with('#')) else {
            continue;
        };
        lines.next();
        let group = attribute(info, "AUDIO").unwrap_or("");
        let audio = groups.get(group);
        let Some(quality) = rendition_quality(info, group, audio.and_then(|group| group.channels))
        else {
            continue;
        };
        let bandwidth = attribute(info, "AVERAGE-BANDWIDTH")
            .or_else(|| attribute(info, "BANDWIDTH"))
            .and_then(|value| value.parse().ok())
            .unwrap_or(0);
        let reference = audio.and_then(|group| group.uri).unwrap_or(next);
        let Ok(url) = media_url(base, reference) else {
            continue;
        };
        renditions.push(Rendition {
            url,
            quality,
            bandwidth,
        });
    }
    Ok(renditions)
}

impl Rendition {
    fn rank(&self) -> (u8, u32, u8, u32) {
        let (format, rate, bits) = match self.quality {
            AudioQuality::Lossless {
                sample_rate_hz,
                bit_depth,
            }
            | AudioQuality::HiResLossless {
                sample_rate_hz,
                bit_depth,
            } => (2, sample_rate_hz.unwrap_or(0), bit_depth.unwrap_or(0)),
            AudioQuality::DolbyAtmos => (1, 0, 0),
            _ => (0, 0, 0),
        };
        (format, rate, bits, self.bandwidth)
    }
}

fn rendition_quality(info: &str, group: &str, channels: Option<&str>) -> Option<AudioQuality> {
    let codecs = attribute(info, "CODECS")?;
    let has_codec = |expected| {
        codecs
            .split(',')
            .any(|codec| codec.trim().eq_ignore_ascii_case(expected))
    };
    if has_codec("alac") {
        let mut group_fields = group.split('-').rev();
        let group_depth = group_fields.next().and_then(|bits| bits.parse::<u8>().ok());
        let group_rate = group_fields
            .next()
            .and_then(|rate| rate.parse::<u32>().ok());
        let alac_group = group.starts_with("audio-alac-");
        let sample_rate_hz = attribute(info, "SAMPLE-RATE")
            .and_then(|rate| rate.parse::<u32>().ok())
            .filter(|rate| *rate != 0)
            .or_else(|| alac_group.then_some(group_rate).flatten())
            .filter(|rate| *rate != 0);
        let bit_depth = attribute(info, "BIT-DEPTH")
            .and_then(|bits| bits.parse::<u8>().ok())
            .filter(|bits| *bits != 0)
            .or_else(|| alac_group.then_some(group_depth).flatten())
            .filter(|bits| *bits != 0);
        return Some(if sample_rate_hz.is_some_and(|rate| rate > 48_000) {
            AudioQuality::HiResLossless {
                sample_rate_hz,
                bit_depth,
            }
        } else {
            AudioQuality::Lossless {
                sample_rate_hz,
                bit_depth,
            }
        });
    }
    // Apple's HLS authoring spec signals Dolby Atmos with EC-3 and the JOC
    // channel marker. Apple Music also uses Atmos group names. Either can
    // select a candidate, which the decoder must confirm from the packets.
    if has_codec("ec-3")
        && (group
            .split('-')
            .any(|part| part.eq_ignore_ascii_case("atmos"))
            || channels
                .or_else(|| attribute(info, "CHANNELS"))
                .is_some_and(|channels| channels.ends_with("/JOC")))
        && !group.split('-').any(|part| {
            part.eq_ignore_ascii_case("downmix") || part.eq_ignore_ascii_case("binaural")
        })
    {
        return Some(AudioQuality::DolbyAtmos);
    }
    (has_codec("mp4a.40.2") && group == "audio-stereo-256").then_some(AudioQuality::Aac256)
}

fn accepts_quality(preference: PlaybackPreference, quality: AudioQuality) -> bool {
    match preference {
        PlaybackPreference::Automatic => quality != AudioQuality::DolbyAtmos,
        PlaybackPreference::Stereo => quality == AudioQuality::Aac256,
        PlaybackPreference::Lossless => matches!(quality, AudioQuality::Lossless { .. }),
        PlaybackPreference::HiResLossless => matches!(quality, AudioQuality::HiResLossless { .. }),
        PlaybackPreference::DolbyAtmos => quality == AudioQuality::DolbyAtmos,
    }
}

struct AudioGroup<'a> {
    uri: Option<&'a str>,
    channels: Option<&'a str>,
    default: bool,
}

fn audio_groups(master: &str) -> HashMap<&str, AudioGroup<'_>> {
    let mut groups = HashMap::<_, AudioGroup<'_>>::new();
    for line in master
        .lines()
        .filter_map(|line| line.trim().strip_prefix("#EXT-X-MEDIA:"))
        .filter(|line| attribute(line, "TYPE") == Some("AUDIO"))
    {
        let Some(id) = attribute(line, "GROUP-ID") else {
            continue;
        };
        let default = attribute(line, "DEFAULT") == Some("YES");
        if groups.get(id).is_none_or(|entry| default && !entry.default) {
            groups.insert(
                id,
                AudioGroup {
                    uri: attribute(line, "URI"),
                    channels: attribute(line, "CHANNELS"),
                    default,
                },
            );
        }
    }
    groups
}

fn attribute<'a>(mut attributes: &'a str, name: &str) -> Option<&'a str> {
    while !attributes.is_empty() {
        let (key, rest) = attributes.split_once('=')?;
        let rest = rest.trim_start();
        let (value, tail) = if let Some(quoted) = rest.strip_prefix('"') {
            quoted.split_once('"')?
        } else {
            rest.split_once(',').unwrap_or((rest, ""))
        };
        if key.trim() == name {
            return Some(value.trim());
        }
        attributes = tail.trim_start().trim_start_matches(',');
    }
    None
}

fn playlist_lines(body: &str) -> CoreResult<std::iter::Peekable<impl Iterator<Item = &str>>> {
    let mut lines = body.lines().map(str::trim).filter(|line| !line.is_empty());
    if lines.next() != Some("#EXTM3U") {
        return Err(playback("Missing HLS playlist header"));
    }
    Ok(lines
        .filter(|line| !line.starts_with('#') || line.starts_with("#EXT"))
        .peekable())
}

fn parse_media_playlist(
    base: &Url,
    body: &str,
    quality: AudioQuality,
) -> CoreResult<StreamPlaylist> {
    let mut init = None;
    let mut segments = Vec::<Segment>::new();
    let mut key_uri = Arc::<str>::default();
    let mut previous_uri = None;
    let mut protected = false;
    let mut duration = None;
    let mut byte_range = None;
    let mut position = 0.0;
    for line in playlist_lines(body)? {
        if let Some(fields) = line.strip_prefix("#EXT-X-MAP:") {
            let url = media_url(base, attribute(fields, "URI").ok_or_else(bad_url)?)?;
            let byte_range = attribute(fields, "BYTERANGE")
                .map(|value| parse_range(value, None))
                .transpose()?;
            let map = MediaResource {
                url: Arc::new(url),
                byte_range,
            };
            if !segments.is_empty() && init.as_ref() != Some(&map) {
                return Err(playback(
                    "Multiple HLS initialization segments are unsupported",
                ));
            }
            init = Some(map);
        } else if let Some(fields) = line.strip_prefix("#EXT-X-KEY:") {
            let method = attribute(fields, "METHOD").unwrap_or("");
            let format = attribute(fields, "KEYFORMAT").unwrap_or("identity");
            let uri = attribute(fields, "URI").unwrap_or("");
            if method == "NONE" {
                key_uri = Arc::default();
                protected = false;
            } else {
                protected = true;
                if format == "com.apple.streamingkeydelivery" || uri.starts_with("skd://") {
                    if method != "SAMPLE-AES" || !uri.starts_with("skd://") {
                        return Err(playback("Invalid FairPlay key declaration"));
                    }
                    key_uri = uri.into();
                }
            }
        } else if let Some(value) = line.strip_prefix("#EXT-X-BYTERANGE:") {
            if byte_range.replace(value).is_some() {
                return Err(playback("Repeated HLS media byte range"));
            }
        } else if let Some(value) = line.strip_prefix("#EXTINF:") {
            if duration.is_some() {
                return Err(playback("Repeated HLS media duration"));
            }
            let seconds = value
                .split(',')
                .next()
                .and_then(|value| value.parse::<f64>().ok());
            duration = seconds.filter(|seconds| seconds.is_finite() && *seconds > 0.0);
            if duration.is_none() {
                return Err(playback("Invalid HLS segment duration"));
            }
        } else if !line.starts_with('#') {
            let duration_seconds = duration
                .take()
                .ok_or_else(|| playback("Missing HLS segment duration"))?;
            if init.is_none() {
                return Err(playback("Missing HLS initialization segment"));
            }
            if protected && key_uri.is_empty() {
                return Err(CoreError::Unavailable(
                    "FairPlay authorization for this rendition",
                ));
            }
            // A byte-range playlist often repeats one long signed URI. Only
            // reuse an exact match previously validated against this same base.
            let url = match segments.last() {
                Some(previous) if previous_uri == Some(line) => previous.resource.url.clone(),
                _ => Arc::new(media_url(base, line)?),
            };
            previous_uri = Some(line);
            let previous_end = segments
                .last()
                .filter(|segment| segment.resource.url == url)
                .and_then(|segment| segment.resource.byte_range)
                .and_then(|range| range.offset.checked_add(range.length));
            let range = byte_range
                .take()
                .map(|value| parse_range(value, previous_end))
                .transpose()?;
            segments.push(Segment {
                start_seconds: position,
                duration_seconds,
                resource: MediaResource {
                    url,
                    byte_range: range,
                },
                key_uri: key_uri.clone(),
            });
            position += duration_seconds;
            if !position.is_finite() {
                return Err(playback("Invalid HLS playlist duration"));
            }
        }
    }
    if duration.is_some() || byte_range.is_some() {
        return Err(playback("Incomplete final HLS media segment"));
    }
    let init = init
        .filter(|_| !segments.is_empty())
        .ok_or_else(|| playback("Empty HLS media playlist"))?;
    let protected = segments.iter().any(|segment| !segment.key_uri.is_empty());
    Ok(StreamPlaylist {
        init,
        segments,
        quality,
        protected,
    })
}

fn parse_range(value: &str, previous_end: Option<u64>) -> CoreResult<ByteRange> {
    let (length, offset) = match value.split_once('@') {
        Some((length, offset)) => (length, offset.parse().ok()),
        None => (value, previous_end),
    };
    let range = ByteRange {
        offset: offset.ok_or_else(|| playback("Missing HLS media byte offset"))?,
        length: length
            .parse()
            .map_err(|_| playback("Invalid HLS media byte length"))?,
    };
    range.end()?;
    Ok(range)
}

#[cfg(test)]
mod tests {
    use ureq::unversioned::transport::{Buffers, ConnectionDetails, NextTimeout, Transport};

    /// Stands in for TLS, which ureq requires for the https URLs under test.
    #[derive(Debug)]
    pub(super) struct ClearMedia;

    #[derive(Debug)]
    pub(super) struct ClearTransport<In>(In);

    impl<In: Transport> Connector<In> for ClearMedia {
        type Out = ClearTransport<In>;

        fn connect(
            &self,
            _: &ConnectionDetails,
            chained: Option<In>,
        ) -> Result<Option<Self::Out>, ureq::Error> {
            Ok(chained.map(ClearTransport))
        }
    }

    impl<In: Transport> Transport for ClearTransport<In> {
        fn buffers(&mut self) -> &mut dyn Buffers {
            self.0.buffers()
        }

        fn transmit_output(
            &mut self,
            amount: usize,
            timeout: NextTimeout,
        ) -> Result<(), ureq::Error> {
            self.0.transmit_output(amount, timeout)
        }

        fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
            self.0.await_input(timeout)
        }

        fn is_open(&mut self) -> bool {
            self.0.is_open()
        }

        fn is_tls(&self) -> bool {
            true
        }
    }

    #[derive(Debug)]
    pub(super) struct Loopback(pub(super) std::net::SocketAddr);

    impl ureq::unversioned::resolver::Resolver for Loopback {
        fn resolve(
            &self,
            _: &ureq::http::Uri,
            _: &ureq::config::Config,
            _: NextTimeout,
        ) -> Result<ureq::unversioned::resolver::ResolvedSocketAddrs, ureq::Error> {
            let mut addresses = self.empty();
            addresses.push(self.0);
            Ok(addresses)
        }
    }

    fn select_rendition(
        base: &Url,
        master: &str,
        choice: RenditionChoice,
    ) -> CoreResult<Rendition> {
        MasterPlaylist::parse("1".into(), base, master)?
            .select(choice)
            .cloned()
    }

    use super::*;

    /// Read a catalog manifest without launching the licensed runtime or audio output.
    #[cfg(profile_tokens)]
    #[test]
    #[ignore = "requires CORTLAND_APPLE_PROFILE_DIR and CORTLAND_TEST_CATALOG_SONG"]
    fn live_catalog_manifest() -> CoreResult<()> {
        let profile = std::env::var_os("CORTLAND_APPLE_PROFILE_DIR").expect("profile directory");
        let song = std::env::var("CORTLAND_TEST_CATALOG_SONG").expect("catalog song");
        let tokens = cortland_native::ProfileTokens::load(std::path::Path::new(&profile))?;
        StreamSource::new(Arc::new(tokens), None).master(&song)?;
        Ok(())
    }

    #[test]
    fn playback_renews_once_and_keeps_rejections_scoped_to_media() {
        struct Rotating;
        impl TokenProvider for Rotating {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                Ok("old".into())
            }
            fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
                assert_eq!(rejected, "old");
                Ok(Some("new".into()))
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                panic!("subscriber grant must stay fixed during renewal")
            }
        }
        for status in [200, 401, 403, 404] {
            let mut sent = Vec::new();
            let result = playback_record::<Storefront>(&Rotating, |token| {
                sent.push(token.to_owned());
                let status = if token == "old" { 401 } else { status };
                Ok(ureq::http::Response::builder()
                    .status(status)
                    .body(ureq::Body::builder().data(r#"{"data":[{"id":"us"}]}"#))
                    .unwrap())
            });
            assert_eq!(sent, ["old", "new"]);
            match status {
                200 => assert_eq!(result.unwrap().unwrap().id, "us"),
                404 => assert!(result.unwrap().is_none()),
                _ => assert!(
                    matches!(result, Err(CoreError::RequestRejected(code)) if code == status)
                ),
            }
        }
    }

    #[test]
    fn playback_resolves_only_missing_songs_and_preserves_the_equivalent_id() {
        let song = |id: &str| Song {
            id: id.into(),
            attributes: SongAttributes {
                extended_asset_urls: None,
            },
        };
        let mut paths = Vec::new();
        let resolved = playback_song("us", "42", |path| {
            paths.push(path.to_owned());
            Ok((paths.len() == 2).then(|| song("73")))
        })
        .unwrap();
        assert_eq!(resolved.id, "73");
        assert_eq!(
            paths,
            [
                "/v1/catalog/us/songs/42?extend=extendedAssetUrls",
                "/v1/catalog/us/songs?filter%5Bequivalents%5D=42&extend=extendedAssetUrls"
            ]
        );
        for result in [
            Ok(Some(song("42"))),
            Ok(Some(song("73"))),
            Err(sign_in()),
            Err(CoreError::Network("offline".into())),
        ] {
            let success = matches!(&result, Ok(Some(s)) if s.id == "42");
            let mut once = Some(result);
            assert_eq!(
                playback_song("us", "42", |_| once.take().unwrap()).is_ok(),
                success
            );
        }
        assert!(matches!(
            playback_song("us", "42", |_| single_record(vec![])),
            Err(CoreError::Unavailable(_))
        ));
        assert!(single_record(vec![song("42"), song("73")]).is_err());
    }

    fn base() -> Url {
        Url::parse("https://audio-ssl.itunes.apple.com/playlists/master.m3u8").unwrap()
    }

    #[test]
    fn playlist_debug_omits_signed_resources_and_key_uris() {
        let resource = MediaResource {
            url: Arc::new(base().join("private-resource?sig=private-token").unwrap()),
            byte_range: None,
        };
        let playlist = StreamPlaylist {
            init: resource.clone(),
            segments: vec![Segment {
                start_seconds: 0.0,
                duration_seconds: 2.0,
                resource,
                key_uri: "skd://private-key".into(),
            }],
            quality: AudioQuality::Aac256,
            protected: true,
        };
        for output in [format!("{playlist:?}"), format!("{playlist:#?}")] {
            assert!(!output.contains("private-"));
            assert!(output.contains("duration_seconds"));
        }
    }

    #[test]
    fn comments_and_invalid_optional_hints_keep_the_advertised_rendition() {
        let master = r#"#EXTM3U
#EXT-X-STREAM-INF:CODECS="alac",AUDIO="audio-alac-96000-24",SAMPLE-RATE=0,BIT-DEPTH=0
#This comment does not separate the variant from its URI.
hires.m3u8
"#;
        let rendition = select_rendition(
            &base(),
            master,
            RenditionChoice::Exact(PlaybackPreference::HiResLossless),
        )
        .unwrap();
        assert_eq!(rendition.url, base().join("hires.m3u8").unwrap());
        assert_eq!(
            rendition.quality,
            AudioQuality::HiResLossless {
                sample_rate_hz: Some(96_000),
                bit_depth: Some(24),
            },
        );
    }

    #[test]
    fn rejects_segment_metadata_without_a_unique_media_resource() {
        let header = "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:1,\nfirst.m4a\n";
        for invalid in [
            "#EXTINF:1,\n",
            "#EXT-X-BYTERANGE:1@0\n",
            "#EXTINF:1,\n#EXTINF:2,\nsecond.m4a\n",
            "#EXTINF:1,\n#EXT-X-BYTERANGE:1@0\n#EXT-X-BYTERANGE:1@1\nsecond.m4a\n",
        ] {
            assert!(
                parse_media_playlist(&base(), &format!("{header}{invalid}"), AudioQuality::Aac256)
                    .is_err(),
                "{invalid:?}"
            );
        }
    }

    #[test]
    fn selects_advertised_apple_stereo_lossless_and_atmos_renditions() {
        let master = r#"
#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=300000,CODECS="mp4a.40.2",AUDIO="audio-stereo-256"
aac.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=2000000,CODECS="alac",AUDIO="audio-alac-stereo-48000-24"
alac.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=3000000,CODECS="alac",AUDIO="audio-alac-96000-24"
hires.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1000000,CODECS="ec-3",AUDIO="audio-surround-768"
surround.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=900000,CODECS="ec-3",AUDIO="audio-atmos-binaural-2768"
binaural.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=790000,CODECS="ec-3",AUDIO="audio-atmos-2768"
atmos.m3u8
"#;
        for (preference, filename, quality) in [
            (PlaybackPreference::Stereo, "aac.m3u8", AudioQuality::Aac256),
            (
                PlaybackPreference::Lossless,
                "alac.m3u8",
                AudioQuality::Lossless {
                    sample_rate_hz: Some(48_000),
                    bit_depth: Some(24),
                },
            ),
            (
                PlaybackPreference::HiResLossless,
                "hires.m3u8",
                AudioQuality::HiResLossless {
                    sample_rate_hz: Some(96_000),
                    bit_depth: Some(24),
                },
            ),
            (
                PlaybackPreference::DolbyAtmos,
                "atmos.m3u8",
                AudioQuality::DolbyAtmos,
            ),
        ] {
            let variant =
                select_rendition(&base(), master, RenditionChoice::Exact(preference)).unwrap();
            assert_eq!(variant.url, base().join(filename).unwrap());
            assert_eq!(variant.quality, quality);
        }
    }

    #[test]
    fn prefers_atmos_then_the_best_available_stereo_at_or_below_the_chosen_quality() {
        let stereo = r#"#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=256000,CODECS="mp4a.40.2",AUDIO="audio-stereo-256"
aac.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=900000,CODECS="alac",SAMPLE-RATE=48000
alac.m3u8
"#;
        let master = format!(
            "{stereo}#EXT-X-STREAM-INF:BANDWIDTH=790000,CODECS=\"ec-3\",AUDIO=\"audio-atmos-2768\"\natmos.m3u8"
        );
        let cached = MasterPlaylist::parse("1".into(), &base(), &master).unwrap();
        let choose = |master: &MasterPlaylist, atmos, quality| {
            master
                .select(RenditionChoice::Preferred { atmos, quality })
                .unwrap()
                .url
                .clone()
        };
        let atmos = choose(&cached, true, StereoQuality::HighQuality);
        assert_eq!(atmos, base().join("atmos.m3u8").unwrap());
        assert_eq!(choose(&cached, true, StereoQuality::Lossless), atmos);
        assert_eq!(
            choose(&cached, false, StereoQuality::HighQuality),
            base().join("aac.m3u8").unwrap()
        );
        let stereo_only = MasterPlaylist::parse("1".into(), &base(), stereo).unwrap();
        assert_eq!(
            choose(&stereo_only, true, StereoQuality::HiResLossless),
            base().join("alac.m3u8").unwrap()
        );
    }

    #[test]
    fn resolves_audio_group_joc_metadata_and_ignores_plain_ec3() {
        let master = r#"
#EXTM3U
#EXT-X-MEDIA:TYPE=AUDIO,GROUP-ID="audio-objects",URI="objects.m3u8",CHANNELS="16/JOC",DEFAULT=YES
#EXT-X-STREAM-INF:BANDWIDTH=700000,CODECS="avc1.64002A,ec-3",AUDIO="audio-objects"
video.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=950000,CODECS="ec-3",AUDIO="ordinary-surround"
surround.m3u8
"#;
        let variant = select_rendition(
            &base(),
            master,
            RenditionChoice::Exact(PlaybackPreference::DolbyAtmos),
        )
        .unwrap();
        assert_eq!(variant.url, base().join("objects.m3u8").unwrap());
        assert!(
            select_rendition(
                &base(),
                master,
                RenditionChoice::Exact(PlaybackPreference::Stereo)
            )
            .is_err()
        );
    }

    #[test]
    fn rejects_hires_request_when_only_standard_lossless_exists() {
        let master = "#EXTM3U\n#EXT-X-STREAM-INF:CODECS=\"alac\",SAMPLE-RATE=48000\nalac.m3u8";
        assert!(
            select_rendition(
                &base(),
                master,
                RenditionChoice::Exact(PlaybackPreference::HiResLossless)
            )
            .is_err()
        );
    }

    #[test]
    fn tracks_timing_byte_offsets_and_fairplay_context() {
        let body = r#"
#EXTM3U
#EXT-X-MAP:URI="album.mp4",BYTERANGE="400@0"
#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery",URI="skd://fixture-first,revision"
#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="other",URI="data:,unused"
#EXTINF:4.005,
#EXT-X-BYTERANGE:200@400
album.mp4
#EXT-X-KEY:METHOD=SAMPLE-AES,KEYFORMAT="com.apple.streamingkeydelivery",URI="skd://fixture-next"
#EXTINF:5,
#EXT-X-BYTERANGE:150
album.mp4
#EXT-X-KEY:METHOD=NONE
#EXTINF:4,
clear.mp4
#EXT-X-ENDLIST
"#;
        let media = parse_media_playlist(&base(), body, AudioQuality::Aac256).unwrap();
        assert!(media.protected);
        assert_eq!(
            media.init.byte_range,
            Some(ByteRange {
                offset: 0,
                length: 400
            })
        );
        let [first, second, last] = &media.segments[..] else {
            panic!("wrong number of segments");
        };
        assert_eq!((first.start_seconds, first.duration_seconds), (0.0, 4.005));
        assert_eq!(second.start_seconds, 4.005);
        assert!(Arc::ptr_eq(&first.resource.url, &second.resource.url));
        assert!(!Arc::ptr_eq(&first.resource.url, &last.resource.url));
        assert_eq!(&*first.key_uri, "skd://fixture-first,revision");
        assert_eq!(&*second.key_uri, "skd://fixture-next");
        assert_eq!(
            second.resource.byte_range,
            Some(ByteRange {
                offset: 600,
                length: 150
            })
        );
        assert!(last.key_uri.is_empty());
        assert!(last.resource.byte_range.is_none());
    }

    #[test]
    fn byte_ranges_share_key_context_but_validate_each_changed_url() {
        let manifest = |last: &str| {
            format!(
                r#"#EXTM3U
#EXT-X-MAP:URI="init.mp4"
#EXT-X-KEY:METHOD=SAMPLE-AES,URI="skd://fixture"
#EXTINF:4,
#EXT-X-BYTERANGE:2@0
song.mp4?revision=1
#EXTINF:4,
#EXT-X-BYTERANGE:2
song.mp4?revision=1
#EXTINF:4,
#EXT-X-BYTERANGE:2@4
{last}
"#
            )
        };
        let parse = |last| parse_media_playlist(&base(), &manifest(last), AudioQuality::Aac256);
        let media = parse("song.mp4?revision=2").unwrap();
        let [first, second, third] = &media.segments[..] else {
            panic!("wrong segment count");
        };
        assert!(Arc::ptr_eq(&first.key_uri, &third.key_uri));
        assert!(Arc::ptr_eq(&first.resource.url, &second.resource.url));
        assert_eq!(third.resource.url.query(), Some("revision=2"));
        assert!(parse("//example.org/song.mp4?revision=1").is_err());
    }

    #[test]
    fn malformed_or_oversize_ranges_and_untrusted_media_urls_are_rejected() {
        let manifest = |first, second| {
            format!(
                "#EXTM3U\n#EXT-X-MAP:URI=\"init.mp4\"\n#EXTINF:4,\n#EXT-X-BYTERANGE:1@0\n{first}\n#EXTINF:5,\n#EXT-X-BYTERANGE:1\n{second}\n"
            )
        };
        assert!(
            parse_media_playlist(&base(), &manifest("a.mp4", "b.mp4"), AudioQuality::Aac256)
                .is_err()
        );
        for url in [
            "http://audio-ssl.itunes.apple.com/x",
            "https://audio-ssl.itunes.apple.com.example.org/x",
            "https://audio-ssl.itunes.apple.com:8443/x",
            "https://user@audio-ssl.itunes.apple.com/x",
            "//127.0.0.1/x",
        ] {
            assert!(media_url(&base(), url).is_err(), "{url}");
        }
        assert!(parse_range("33554433@1", None).is_err());
        assert!(parse_range("2@18446744073709551615", None).is_err());
        assert!(parse_range("0@1", None).is_err());
    }

    #[test]
    fn applies_the_same_limit_to_fixed_and_unknown_body_lengths() {
        let data = b"segment";
        for body in [
            ureq::Body::builder().data(data.to_vec()),
            ureq::Body::builder().reader(&data[..]),
        ] {
            assert_eq!(
                limited_body(&mut Response::new(body), data.len() as u64).unwrap(),
                data
            );
        }
        for body in [
            ureq::Body::builder().data(data.to_vec()),
            ureq::Body::builder().reader(&data[..]),
        ] {
            assert!(limited_body(&mut Response::new(body), data.len() as u64 - 1).is_err());
        }
    }

    #[test]
    fn verifies_the_exact_http_range() {
        let range = ByteRange {
            offset: 20,
            length: 8,
        };
        assert!(matches_content_range("bytes 20-27/50", range));
        assert!(matches_content_range("bytes 20-27/*", range));
        assert!(!matches_content_range("bytes 20-28/50", range));
        assert!(!matches_content_range("bytes 21-28/50", range));
        assert!(!matches_content_range("bytes 20-27/27", range));
        assert!(!matches_content_range("bytes 20-27/50/9", range));
    }
}

#[cfg(test)]
mod recovery_tests {
    use super::*;
    use std::sync::atomic::{AtomicBool, Ordering};

    fn partial(data: &'static [u8], range: &str) -> Response<ureq::Body> {
        Response::builder()
            .status(206)
            .header(header::CONTENT_RANGE, range)
            .body(ureq::Body::builder().reader(data))
            .unwrap()
    }

    const RANGE: ByteRange = ByteRange {
        offset: 10,
        length: 4,
    };

    #[test]
    fn truncated_range_is_replaced_in_full_without_splicing() {
        let mut responses = [
            partial(b"xx", "bytes 10-13/25"),
            partial(b"abcd", "bytes 10-13/25"),
        ]
        .into_iter();
        let bytes = read_for_playback(&AtomicBool::default(), || {
            media_bytes(responses.next().unwrap(), Some(RANGE))
        })
        .unwrap();
        assert_eq!(bytes, b"abcd");
    }

    #[test]
    fn reset_mid_body_retries_once_and_suppresses_transport_details() {
        struct Reset;
        impl Read for Reset {
            fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
                Err(std::io::Error::new(
                    std::io::ErrorKind::ConnectionReset,
                    "fixture-private-url",
                ))
            }
        }
        let mut attempts = 0;
        let error = read_for_playback(&AtomicBool::default(), || {
            attempts += 1;
            let reader = b"partial".as_slice().chain(Reset);
            media_bytes(Response::new(ureq::Body::builder().reader(reader)), None)
        })
        .unwrap_err();
        assert_eq!(attempts, 2);
        assert!(error.can_retry_read());
        assert!(!error.to_string().contains("fixture-private-url"));
    }

    #[test]
    fn media_retries_respect_status_backoff_and_integrity() {
        for (status, backoff, expected) in [
            (408, false, 2),
            (500, false, 2),
            (503, false, 2),
            (503, true, 1),
            (401, false, 1),
            (403, false, 1),
            (404, false, 1),
            (416, false, 1),
            (429, false, 1),
        ] {
            let mut attempts = 0;
            let result = read_for_playback(&AtomicBool::default(), || {
                attempts += 1;
                let mut response = Response::builder().status(status);
                if backoff {
                    response = response.header(header::RETRY_AFTER, "60");
                }
                media_bytes(
                    response
                        .body(ureq::Body::builder().data(Vec::new()))
                        .unwrap(),
                    None,
                )
            });
            assert!(result.is_err());
            assert_eq!(attempts, expected, "HTTP {status}");
        }
        for response in [
            partial(b"abcd", "bytes 9-12/25"),
            partial(b"abcde", "bytes 10-13/25"),
        ] {
            assert!(
                !media_bytes(response, Some(RANGE))
                    .unwrap_err()
                    .can_retry_read()
            );
        }
    }

    #[test]
    fn cancellation_blocks_new_reads_retries_and_late_success() {
        let cancelled = AtomicBool::new(true);
        let result: CoreResult<()> = read_for_playback(&cancelled, || panic!("cancelled"));
        assert!(result.is_err());
        for outcome in [Ok(()), Err(CoreError::Network("interrupted".into()))] {
            cancelled.store(false, Ordering::Relaxed);
            let result = read_for_playback(&cancelled, || {
                assert!(!cancelled.swap(true, Ordering::Relaxed));
                outcome.clone()
            });
            assert!(matches!(result, Err(CoreError::Playback(_))));
        }
    }
    #[test]
    fn truncated_http_body_reconnects_and_discards_partial_audio() {
        use std::io::{BufRead, BufReader, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/fixture", listener.local_addr().unwrap());
        let fixture = std::thread::spawn(move || {
            for body in ["xx", "abcd"] {
                let (mut socket, _) = listener.accept().unwrap();
                for line in BufReader::new(&socket).lines() {
                    if line.unwrap().is_empty() {
                        break;
                    }
                }
                write!(
                    socket,
                    "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\n{body}"
                )
                .unwrap();
            }
        });
        let client: ureq::Agent = ureq::Agent::config_builder()
            .proxy(None)
            .timeout_global(Some(Duration::from_secs(2)))
            .build()
            .into();
        let mut attempts = 0;
        let bytes = read_for_playback(&AtomicBool::default(), || {
            attempts += 1;
            media_bytes(client.get(&url).call().unwrap(), None)
        })
        .unwrap();
        assert_eq!(bytes, b"abcd");
        assert_eq!(attempts, 2);
        fixture.join().unwrap();
    }
}
