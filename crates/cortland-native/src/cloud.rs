//! Subscriber-scoped library playback. Only metadata is cached. A fresh
//! signed URL is acquired for each playback and is never part of a DTO.
use cortland_core::{CoreError, CoreResult, TokenProvider, Track, UploadMetadata};
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};
use url::Url;

const PLAYBACK: &str = "https://play.music.apple.com/WebObjects/MZPlay.woa/wa/webPlayback";
const MAX_RECORDINGS: usize = 64;

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Recording {
    #[serde(skip_deserializing)]
    pub song_id: Option<i64>,
    #[serde(skip_deserializing)]
    pub needs_playback_reporting: Option<bool>,
    #[serde(skip_deserializing)]
    pub has_artwork: bool,
    #[serde(skip_deserializing)]
    pub asset_md5: Option<String>,
    #[serde(alias = "cloud-id", deserialize_with = "optional")]
    pub cloud_id: Option<u64>,
    /// The playback item ID may be negative. DAAP requires cloud_id instead.
    #[serde(deserialize_with = "optional")]
    pub item_id: Option<i64>,
    #[serde(deserialize_with = "optional")]
    pub item_name: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub artist_name: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub playlist_name: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub composer_name: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub playlist_artist_name: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub kind: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub explicit: Option<i32>,
    #[serde(alias = "sort-album", deserialize_with = "optional")]
    pub sort_album: Option<String>,
    #[serde(alias = "sort-artist", deserialize_with = "optional")]
    pub sort_artist: Option<String>,
    #[serde(alias = "sort-name", deserialize_with = "optional")]
    pub sort_name: Option<String>,
    #[serde(alias = "sort-composer", deserialize_with = "optional")]
    pub sort_composer: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub genre: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub year: Option<u16>,
    #[serde(deserialize_with = "optional")]
    pub duration: Option<u64>,
    #[serde(deserialize_with = "optional")]
    pub bit_rate: Option<u32>,
    #[serde(deserialize_with = "optional")]
    pub sample_rate: Option<u32>,
    #[serde(deserialize_with = "optional")]
    pub file_extension: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub track_number: Option<u32>,
    #[serde(deserialize_with = "optional")]
    pub track_count: Option<u32>,
    #[serde(deserialize_with = "optional")]
    pub disc_number: Option<u32>,
    #[serde(deserialize_with = "optional")]
    pub disc_count: Option<u32>,
    #[serde(deserialize_with = "optional")]
    pub date_added: Option<String>,
    #[serde(deserialize_with = "optional")]
    pub gapless: Option<bool>,
    // A validated library read belongs to this session, never the playback DTO.
    #[serde(skip)]
    pub(crate) library: Option<Arc<UploadMetadata>>,
    /// Shared by the decoder and metadata reader for this exact asset.
    #[serde(skip)]
    pub(crate) embedded: Arc<OnceLock<StreamProbe>>,
}

#[derive(Default)]
pub(crate) struct StreamProbe {
    revision: cortland_core::UploadRevision,
    tags: UploadMetadata,
    duration: Option<Duration>,
}

// Apple sometimes changes an individual tag's wire type. An unsupported
// value must not discard other tags, especially the separate cloud ID.
fn optional<'de, T: serde::de::DeserializeOwned, D: serde::Deserializer<'de>>(
    d: D,
) -> Result<Option<T>, D::Error> {
    let value = serde_json::Value::deserialize(d)?;
    Ok(serde_json::from_value(value).ok())
}

/// Provenance follows the winning value, even when two sources agree.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum TagSource {
    Local,
    Stream,
    Playback,
    Library,
    CloudSong,
    CloudAttachment,
}

#[derive(Default, Serialize)]
pub struct ResolvedTags<'a> {
    /// One snapshot for both the raw fields and their provenance, even if
    /// the decoder finishes its probe during response serialization.
    #[serde(skip)]
    pub stream: Option<&'a UploadMetadata>,
    pub tags: UploadMetadata,
    pub sources: std::collections::BTreeMap<&'static str, TagSource>,
}

impl<'a> ResolvedTags<'a> {
    pub fn include(&mut self, source: TagSource, tags: &UploadMetadata) {
        self.tags.fill_missing_with(tags, |name| {
            self.sources.insert(name, source);
        });
    }

    pub fn resolve(
        local: Option<&UploadMetadata>,
        library: Option<&UploadMetadata>,
        recording: Option<&'a Recording>,
    ) -> Self {
        let stream = recording.and_then(Recording::stream_tags);
        let mut result = Self {
            stream,
            ..Self::default()
        };
        if let Some(local) = local {
            result.include(TagSource::Local, local);
        }
        supplements(stream, library, recording, |source, tags| {
            result.include(source, tags)
        });
        result
    }
}

// A library date may include the month and day. The playback response
// often only supplies a year, so use that last.
fn supplements(
    stream: Option<&UploadMetadata>,
    library: Option<&UploadMetadata>,
    recording: Option<&Recording>,
    mut include: impl FnMut(TagSource, &UploadMetadata),
) {
    if let Some(stream) = stream {
        include(TagSource::Stream, stream);
    }
    if let Some(library) = library.or_else(|| recording?.library_tags()) {
        include(TagSource::Library, library);
    }
    if let Some(recording) = recording {
        include(TagSource::Playback, &recording.playback_tags());
    }
}

impl Recording {
    /// Compare two resolutions of the same library entry. Both must name a
    /// specific asset before reusing decoded tags or resuming a byte stream.
    pub fn same_asset(&self, other: &Self) -> bool {
        matches!((&self.asset_md5, &other.asset_md5), (Some(a), Some(b)) if a.eq_ignore_ascii_case(b))
    }

    /// Cache tags from the same stream that will be handed to the decoder.
    pub fn probe_stream(
        &self,
        source: symphonia::core::io::MediaSourceStream,
    ) -> symphonia::core::errors::Result<symphonia::core::probe::ProbeResult> {
        let (mut probe, lyrics) = crate::upload::probe(source)?;
        self.embedded.get_or_init(|| StreamProbe {
            revision: Default::default(),
            duration: crate::upload::probe_duration(&probe),
            tags: crate::upload::embedded(&mut probe, None, lyrics).unwrap_or_default(),
        });
        Ok(probe)
    }

    pub fn library_tags(&self) -> Option<&UploadMetadata> {
        self.library.as_deref()
    }

    /// None means this asset has not been probed. A completed probe can
    /// legitimately yield no text, even for songs with a cloud attachment.
    pub fn stream_tags(&self) -> Option<&UploadMetadata> {
        self.embedded.get().map(|probe| &probe.tags)
    }

    /// Measured from the same media asset as the embedded tags.
    pub fn stream_duration(&self) -> Option<Duration> {
        self.embedded.get()?.duration
    }

    pub fn supplement(&self, mut tags: UploadMetadata) -> UploadMetadata {
        supplements(self.stream_tags(), None, Some(self), |_, other| {
            tags.fill_missing(other)
        });
        tags
    }

    fn playback_tags(&self) -> UploadMetadata {
        let text = |s: &Option<String>| s.as_ref().filter(|s| !s.trim().is_empty()).cloned();
        let number = |n: Option<u32>| n.filter(|n| *n > 0).map(|n| n.to_string());
        UploadMetadata {
            composer: text(&self.composer_name),
            album_artist: text(&self.playlist_artist_name),
            genre: text(&self.genre),
            release_date: number(self.year.map(u32::from)),
            track_number: number(self.track_number),
            disc_number: number(self.disc_number),
            ..Default::default()
        }
    }
}

#[derive(Deserialize)]
struct Response {
    #[serde(rename = "songList", default)]
    songs: Vec<Song>,
}
#[derive(Deserialize)]
struct Song {
    #[serde(default, rename = "artworkURL", deserialize_with = "optional")]
    artwork: Option<String>,
    #[serde(default, rename = "songId", deserialize_with = "optional")]
    id: Option<i64>,
    #[serde(
        default,
        rename = "needsPlaybackReporting",
        deserialize_with = "optional"
    )]
    reporting: Option<bool>,
    #[serde(default)]
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    #[serde(default, deserialize_with = "optional")]
    md5: Option<String>,
    #[serde(rename = "URL")]
    url: Option<String>,
    // Unexpected optional fields must never prevent audio playback.
    #[serde(default, deserialize_with = "optional")]
    metadata: Option<Recording>,
}

struct Selected {
    url: Url,
    artwork: Option<Url>,
    metadata: Recording,
}

fn select(response: Response) -> CoreResult<Selected> {
    let [song]: [Song; 1] = response
        .songs
        .try_into()
        .map_err(|_| CoreError::Unavailable("A unique library song"))?;
    for asset in song.assets {
        let Some(url) = asset.url.and_then(|s| Url::parse(&s).ok()) else {
            continue;
        };
        if !is_apple_media_url(&url) {
            continue;
        }
        let artwork = song
            .artwork
            .and_then(|s| Url::parse(&s).ok())
            .filter(|url| is_apple_media_url(url) && url.fragment().is_none());
        let mut metadata = asset.metadata.unwrap_or_default();
        metadata.has_artwork = artwork.is_some();
        metadata.song_id = song.id;
        metadata.needs_playback_reporting = song.reporting;
        metadata.asset_md5 = asset
            .md5
            .filter(|s| s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit()));
        return Ok(Selected {
            url,
            artwork,
            metadata,
        });
    }
    Err(CoreError::Unavailable("A stream for this library song"))
}

/// Classify an unsuccessful Apple response without consuming its body.
/// A caller may retry a read, but must never automatically replay a write.
pub fn response_error(response: &ureq::http::Response<ureq::Body>) -> CoreError {
    let status = response.status().as_u16();
    if response
        .headers()
        .contains_key(ureq::http::header::RETRY_AFTER)
    {
        return CoreError::RequestRejected(status);
    }
    status_error(status)
}

pub(crate) fn status_error(status: u16) -> CoreError {
    match status {
        408 | 500 | 502 | 503 | 504 => {
            CoreError::Network(format!("Apple Music returned HTTP {status}"))
        }
        _ => CoreError::RequestRejected(status),
    }
}

/// Only these responses from a signed media endpoint warrant resolving
/// a fresh URL. Do not apply this policy to Store or catalog requests.
pub fn refresh_signed_urls(error: &CoreError) -> bool {
    matches!(error, CoreError::RequestRejected(401 | 403 | 404 | 410))
}

/// Shared by HLS, uploads and custom lyrics. Check every redirect as well.
pub fn is_apple_media_url(url: &Url) -> bool {
    url.scheme() == "https"
        && url.username().is_empty()
        && url.password().is_none()
        && url.port().is_none()
        && url
            .host_str()
            .is_some_and(|host| host.ends_with(".apple.com") || host.ends_with(".mzstatic.com"))
}

use crate::daap::{
    AttachedSync, CloudCursor, CloudPage, CloudPlaylist, CloudSong, Reader, ReaderProvider,
};

pub struct CloudLibrary {
    sync: OnceLock<AttachedSync>,
    #[cfg(feature = "store-profile")]
    profile_sync: OnceLock<Box<dyn ReaderProvider>>,
    agent: ureq::Agent,
    tokens: Arc<dyn TokenProvider>,
    recent: Mutex<VecDeque<(String, Recording)>>,
}

#[derive(Clone, Copy, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum StoreReaderSource {
    Attached,
    #[cfg(feature = "store-profile")]
    Profile,
}

// This translation belongs at the Store boundary. The same HTTP status
// from a signed media URL says nothing about the subscriber's authorization.
fn store_error(error: CoreError) -> CoreError {
    match error {
        CoreError::RequestRejected(401 | 403) => {
            CoreError::AuthRequired("Apple Store denied Cloud Library access".into())
        }
        other => other,
    }
}

impl CloudLibrary {
    pub fn new(tokens: Arc<dyn TokenProvider>) -> Self {
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(15)))
            .https_only(true)
            .max_redirects(0)
            .http_status_as_error(false)
            .build()
            .into();
        Self {
            agent,
            tokens,
            recent: Mutex::default(),
            sync: OnceLock::new(),
            #[cfg(feature = "store-profile")]
            profile_sync: OnceLock::new(),
        }
    }

    /// Attach the authenticated Store session for this subscriber only.
    /// The desktop, metadata reader and playback engine can share this Arc.
    pub fn attach_sync<S: crate::daap::StoreSession + 'static>(
        &self,
        sync: crate::daap::LibrarySync<S>,
    ) -> CoreResult<()> {
        self.sync
            .set(AttachedSync::new(sync.shared()))
            .map_err(|_| CoreError::Settings("Cloud Library sync already configured".into()))
    }

    /// An explicitly attached device-backed session takes precedence.
    #[cfg(feature = "store-profile")]
    pub fn attach_profile_sync(&self, profile: &std::path::Path) -> CoreResult<()> {
        self.attach_store_profile(profile, None)
    }

    /// Validate device and subscriber before loading or rotating a saved
    /// session. Refresh the device authorization for every Store GET.
    #[cfg(feature = "store-profile")]
    pub fn attach_store_profile(
        &self,
        profile: &std::path::Path,
        device: Option<Arc<dyn crate::daap::StoreDevice>>,
    ) -> CoreResult<()> {
        self.profile_sync
            .set(Box::new(crate::daap::ProfileSync::new(profile, device)))
            .map_err(|_| CoreError::Settings("Cloud Library profile already configured".into()))
    }

    fn reader_provider(&self) -> Option<&dyn ReaderProvider> {
        if let Some(attached) = self.sync.get() {
            return Some(attached);
        }
        #[cfg(feature = "store-profile")]
        if let Some(profile) = self.profile_sync.get() {
            return Some(profile.as_ref());
        }
        None
    }

    fn sync_reader(&self) -> CoreResult<Option<Arc<Reader>>> {
        match self.reader_provider() {
            Some(provider) => provider.reader().map_err(store_error),
            None => Ok(None),
        }
    }

    /// Discovery must never open a profile or start a Store connection.
    pub fn store_reader_source(&self) -> Option<StoreReaderSource> {
        if self.sync.get().is_some() {
            return Some(StoreReaderSource::Attached);
        }
        #[cfg(feature = "store-profile")]
        if self.profile_sync.get().is_some() {
            return Some(StoreReaderSource::Profile);
        }
        None
    }

    pub fn custom_lyrics(&self, id: &str) -> CoreResult<Option<String>> {
        let Some(read) = self.sync_reader()? else {
            return Ok(None);
        };
        let recording = self.recording(id)?;
        self.read_lyrics(read, &recording)
    }

    pub fn require_cloud_lyrics(&self, id: &str) -> CoreResult<Option<String>> {
        let read = self.require_sync()?;
        let recording = self.recording(id)?;
        self.read_lyrics(read, &recording)
    }

    /// Resolve the attachment without acquiring a webPlayback URL.
    pub fn attachment_lyrics(&self, cloud_id: u64) -> CoreResult<Option<String>> {
        self.read_lyrics(
            self.require_sync()?,
            &Recording {
                cloud_id: Some(cloud_id),
                ..Default::default()
            },
        )
    }

    fn read_lyrics(&self, read: Arc<Reader>, recording: &Recording) -> CoreResult<Option<String>> {
        // Pin renewal to this reader and recording. Only Store responses can
        // invalidate the Store reader, never errors from the signed download.
        crate::daap::download_lyrics(|| self.with_reader(&read, |sync| sync.attachment(recording)))
    }

    pub fn playlists(&self, cursor: Option<CloudCursor>) -> CoreResult<CloudPage<CloudPlaylist>> {
        let reader = self.require_sync()?;
        reader.check_playlist_cursor(cursor)?;
        self.with_reader(&reader, |sync| sync.playlists(cursor))
    }

    pub fn songs(
        &self,
        playlist: Option<u32>,
        cursor: Option<CloudCursor>,
    ) -> CoreResult<CloudPage<CloudSong>> {
        let reader = self.require_sync()?;
        reader.check_song_cursor(playlist, cursor)?;
        self.with_reader(&reader, |sync| sync.songs(playlist, cursor))
    }

    fn require_sync(&self) -> CoreResult<Arc<Reader>> {
        self.sync_reader()?
            .ok_or_else(|| CoreError::AuthRequired("Apple Store session required".into()))
    }

    fn with_reader<T>(
        &self,
        read: &Arc<Reader>,
        f: impl FnOnce(&Reader) -> CoreResult<T>,
    ) -> CoreResult<T> {
        let result = f(read).map_err(store_error);
        if matches!(
            result,
            Err(CoreError::AuthRequired(_) | CoreError::LibraryChanged)
        ) && let Some(provider) = self.reader_provider()
        {
            provider.invalidate(read);
        }
        result
    }

    /// Does not initiate playback requests while browsing large libraries.
    pub fn cached(&self, id: &str) -> Option<Recording> {
        self.recent
            .lock()
            .ok()?
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, metadata)| metadata.clone())
    }

    pub(crate) fn revision(&self, id: &str) -> Option<cortland_core::UploadRevision> {
        let recent = self.recent.lock().ok()?;
        let (_, recording) = recent.iter().find(|(key, _)| key == id)?;
        Some(recording.embedded.get()?.revision.clone())
    }

    pub fn recording(&self, id: &str) -> CoreResult<Recording> {
        if let Some(metadata) = self.cached(id) {
            return Ok(metadata);
        }
        self.resolve(id).map(|(_, metadata)| metadata)
    }

    pub fn resolve(&self, id: &str) -> CoreResult<(Url, Recording)> {
        let selected = self.selected(id, None)?;
        Ok((selected.url, selected.metadata))
    }

    /// Associate the exact library read with the same cache entry as the
    /// playback response, before the decoder publishes embedded tags.
    pub fn resolve_upload(
        &self,
        id: &str,
        library: UploadMetadata,
    ) -> CoreResult<(Url, Recording)> {
        let selected = self.selected(id, Some(Arc::new(library)))?;
        Ok((selected.url, selected.metadata))
    }

    /// Fetch the exact signed original through the catalog's private artwork
    /// policy. Neither the audio nor artwork URL is retained in the cache.
    pub fn artwork(
        &self,
        id: &str,
        catalog: &dyn cortland_core::CatalogProvider,
    ) -> CoreResult<Option<Arc<Vec<u8>>>> {
        self.selected(id, None)?
            .artwork
            .map(|url| catalog.artwork_exact(url.as_str()))
            .transpose()
    }

    fn selected(&self, id: &str, library: Option<Arc<UploadMetadata>>) -> CoreResult<Selected> {
        if !Track::is_cloud_id(id) {
            return Err(CoreError::Unavailable("Apple library song ID"));
        }
        let auth = || CoreError::AuthRequired("Connect Apple Music to play library songs".into());
        let user = self
            .tokens
            .media_user_token()?
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(auth)?;
        let developer = self.tokens.developer_or_web_token()?;
        let response = self
            .agent
            .post(PLAYBACK)
            .header("Authorization", format!("Bearer {developer}"))
            .header("X-Apple-Music-User-Token", user)
            .header("Accept", "application/json")
            .send_json(serde_json::json!({"universalLibraryId":id}))
            .map_err(|_| {
                CoreError::Network("Apple Music library playback request failed".into())
            })?;
        let mut selected = playback_response(response)?;
        selected.metadata.library = library;
        if let Ok(mut recent) = self.recent.lock() {
            remember(&mut recent, id, &mut selected.metadata);
        }
        Ok(selected)
    }
}

// A single asset denial does not establish that library consent expired.
// Keep the HTTP status for callers and never replay the playback POST.
fn playback_response(mut response: ureq::http::Response<ureq::Body>) -> CoreResult<Selected> {
    if response.status() != 200 {
        return Err(response_error(&response));
    }
    let result = response
        .body_mut()
        .with_config()
        .limit(256 * 1024)
        .read_json()
        .map_err(|_| CoreError::Network("Invalid Apple Music library playback response".into()))?;
    select(result)
}

fn remember(recent: &mut VecDeque<(String, Recording)>, id: &str, recording: &mut Recording) {
    // Artwork refreshes and seeks renew the signed URL. Retain a pending
    // probe only if the same library entry still points at the same bytes.
    if let Some(index) = recent.iter().position(|(key, _)| key == id)
        && let Some((_, previous)) = recent.remove(index)
        && previous.same_asset(recording)
    {
        recording.embedded = previous.embedded;
        if recording.library.is_none() {
            recording.library = previous.library;
        }
    }
    recent.push_front((id.to_owned(), recording.clone()));
    recent.truncate(MAX_RECORDINGS);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn playback_denial_is_distinct_from_missing_consent() {
        struct NoGrant;
        impl TokenProvider for NoGrant {
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn developer_or_web_token(&self) -> CoreResult<String> {
                panic!("missing subscriber grant should stop before developer lookup")
            }
        }
        let cloud = CloudLibrary::new(Arc::new(NoGrant));
        assert!(matches!(
            cloud.resolve("i.test"),
            Err(CoreError::AuthRequired(_))
        ));
        for status in [401, 403] {
            let response = ureq::http::Response::builder()
                .status(status)
                .body(ureq::Body::builder().data("private response"))
                .unwrap();
            assert!(matches!(playback_response(response),
                Err(CoreError::RequestRejected(code)) if code == status));
        }
    }

    #[test]
    fn a_probe_survives_url_renewal_only_for_the_same_library_asset() {
        let mut recent = VecDeque::new();
        let asset = |hash: Option<&str>| Recording {
            asset_md5: hash.map(str::to_owned),
            ..Default::default()
        };
        let mut playing = asset(Some("abcd"));
        playing.library = Some(Arc::new(UploadMetadata {
            album_artist: Some("Library artist".into()),
            ..Default::default()
        }));
        remember(&mut recent, "i.one", &mut playing);
        let mut renewed = asset(Some("ABCD"));
        remember(&mut recent, "i.one", &mut renewed);
        playing.embedded.get_or_init(|| StreamProbe {
            tags: UploadMetadata {
                lyrics: Some("test lyric".into()),
                ..Default::default()
            },
            duration: Some(Duration::from_secs(60)),
            ..Default::default()
        });
        assert_eq!(recent.len(), 1);
        let tags = ResolvedTags::resolve(None, None, Some(&renewed));
        assert_eq!(tags.sources["albumArtist"], TagSource::Library);
        assert_eq!(tags.tags.album_artist.as_deref(), Some("Library artist"));
        assert!(
            !serde_json::to_string(&renewed)
                .unwrap()
                .contains("Library artist")
        );
        let original = &playing.embedded.get().unwrap().revision;
        assert!(original == &renewed.embedded.get().unwrap().revision);
        assert_eq!(renewed.stream_duration(), Some(Duration::from_secs(60)));
        assert_eq!(
            renewed.supplement(Default::default()).lyrics.as_deref(),
            Some("test lyric")
        );
        assert!(
            !serde_json::to_string(&renewed)
                .unwrap()
                .contains("test lyric")
        );
        for (key, hash) in [
            ("i.two", Some("abcd")),
            ("i.one", Some("def0")),
            ("i.one", None),
        ] {
            let mut other = asset(hash);
            remember(&mut recent, key, &mut other);
            assert!(other.supplement(Default::default()).lyrics.is_none());
            assert_eq!(other.stream_duration(), None);
            assert!(other.library_tags().is_none());
            let replacement = other.embedded.get_or_init(StreamProbe::default);
            assert!(original != &replacement.revision);
        }
    }

    #[test]
    fn local_stream_and_playback_have_distinct_precedence_per_field() {
        let recording = Recording {
            composer_name: Some("Playback".into()),
            year: Some(2008),
            track_number: Some(2),
            genre: Some("Soul".into()),
            ..Default::default()
        };
        assert!(recording.stream_tags().is_none());
        recording.embedded.get_or_init(|| StreamProbe {
            tags: UploadMetadata {
                composer: Some("Stream".into()),
                release_date: Some("2008-01-02".into()),
                lyrics: Some("Embedded".into()),
                ..Default::default()
            },
            duration: Some(Duration::from_secs(60)),
            ..Default::default()
        });
        let merged = recording.supplement(UploadMetadata {
            composer: Some("Original".into()),
            comment: Some("Private".into()),
            ..Default::default()
        });
        assert_eq!(merged.composer.as_deref(), Some("Original"));
        assert_eq!(merged.release_date.as_deref(), Some("2008-01-02"));
        assert_eq!(merged.lyrics.as_deref(), Some("Embedded"));
        assert_eq!(merged.genre.as_deref(), Some("Soul"));
        assert_eq!(merged.track_number.as_deref(), Some("2"));
        assert!(recording.stream_tags().unwrap().comment.is_none());
        let wire = serde_json::to_string(&recording).unwrap();
        assert!(!wire.contains("Embedded") && !wire.contains("Private"));
    }

    #[test]
    fn source_is_the_first_nonblank_value_and_probe_snapshots_are_consistent() {
        let recording = Recording {
            year: Some(2008),
            composer_name: Some("Composer".into()),
            playlist_artist_name: Some("Performer".into()),
            ..Default::default()
        };
        let local = UploadMetadata {
            composer: Some("Composer".into()),
            lyrics: Some("   ".into()),
            ..Default::default()
        };
        let library = UploadMetadata {
            release_date: Some("2008-01-02".into()),
            track_number: Some("2".into()),
            ..Default::default()
        };
        let resolve = || ResolvedTags::resolve(Some(&local), Some(&library), Some(&recording));
        let before = resolve();
        recording.embedded.get_or_init(|| StreamProbe {
            tags: UploadMetadata {
                lyrics: Some("[00:01.00]First".into()),
                track_number: Some("02/11".into()),
                ..Default::default()
            },
            duration: Some(Duration::from_secs(60)),
            ..Default::default()
        });
        assert!(before.stream.is_none());
        assert!(before.tags.lyrics.is_none());
        assert_eq!(before.sources["trackNumber"], TagSource::Library);
        let after = resolve();
        assert!(after.stream.is_some());
        assert_eq!(after.tags.track_number.as_deref(), Some("02/11"));
        assert_eq!(after.tags.release_date.as_deref(), Some("2008-01-02"));
        assert_eq!(
            serde_json::json!(after.sources),
            serde_json::json!({
                "lyrics":"stream", "composer":"local", "albumArtist":"playback",
                "trackNumber":"stream", "releaseDate":"library"
            })
        );
    }

    #[test]
    fn only_returns_the_selected_assets_metadata() {
        let response = serde_json::from_str(
            r#"{"songList":[{"assets":[
            {"URL":"https://fake.apple.com.example.com/file","metadata":{"cloud-id":4}},
            {"URL":"https://store-001.blobstore.apple.com/song?sig=private","metadata":{"cloud-id":99,"composerName":"Name","year":2026,"duration":123}}
        ]}]}"#,
        ).unwrap();
        let info = select(response).unwrap().metadata;
        assert_eq!(info.cloud_id, Some(99));
        assert_eq!(
            info.supplement(Default::default()).composer.as_deref(),
            Some("Name")
        );
        assert!(!serde_json::to_string(&info).unwrap().contains("private"));
    }
    #[test]
    fn keeps_song_properties_and_only_the_selected_checksum() {
        let response=serde_json::from_value(serde_json::json!({"songList":[{
            "songId":-77,"needsPlaybackReporting":false,
            "artworkURL":"https://store-001.blobstore.apple.com/art?signature=private",
            "assets":[{"URL":"https://example.org/wrong","md5":"00000000000000000000000000000000"},
            {"URL":"https://store-001.blobstore.apple.com/file?signature=private","md5":"abcdef1234567890abcdef1234567890",
             "metadata":{"cloud-id":15,"itemId":-44}}]
        }]})).unwrap();
        let item = select(response).unwrap();
        assert!(item.artwork.is_some());
        let info = item.metadata;
        assert_eq!(info.item_id, Some(-44));
        assert_eq!(info.song_id, Some(-77));
        assert_eq!(info.needs_playback_reporting, Some(false));
        assert!(info.has_artwork);
        assert_eq!(
            info.asset_md5.as_deref(),
            Some("abcdef1234567890abcdef1234567890")
        );
        assert!(!serde_json::to_string(&info).unwrap().contains("private"));
    }

    #[test]
    fn unexpected_tag_types_do_not_erase_the_cloud_id() {
        let recording: Recording = serde_json::from_value(serde_json::json!({
            "cloud-id":99,"itemId":-1234,"year":"unknown","composerName":"Name",
            "duration":1000,"bitRate":{"value":256}
        }))
        .unwrap();
        assert_eq!(recording.cloud_id, Some(99));
        assert_eq!(recording.item_id, Some(-1234));
        assert_eq!(recording.year, None);
        assert_eq!(recording.bit_rate, None);
        let tags = recording.supplement(UploadMetadata {
            composer: Some("Original".into()),
            ..Default::default()
        });
        assert_eq!(tags.composer.as_deref(), Some("Original"));
    }

    #[test]
    fn rejects_ambiguous_responses_and_non_apple_destinations() {
        for raw in [
            r#"{"songList":[{},{}]}"#,
            r#"{"songList":[{"assets":[{"URL":"http://store.apple.com/file"}]}]}"#,
            r#"{"songList":[{"assets":[{"URL":"https://private@store.apple.com/file"}]}]}"#,
        ] {
            assert!(select(serde_json::from_str(raw).unwrap()).is_err());
        }
    }
}
