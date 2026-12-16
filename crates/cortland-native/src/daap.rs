//! Read-only Cloud Library sync for hosts with an authenticated Apple Store
//! transport. Music API user tokens alone do not establish a Store session.
mod listing;
pub use listing::{CloudCursor, CloudPage, CloudPlaylist, CloudSong};
#[cfg(feature = "store-profile")]
mod session;
#[cfg(feature = "store-profile")]
pub(crate) use session::ProfileSync;
#[cfg(feature = "legacy-account")]
pub(crate) use session::SESSION_FILE;
#[cfg(feature = "store-profile")]
pub use session::{LoginStep, SavedSession, StoreDevice, StoreLogin, StoreProtocol};
#[cfg(feature = "store-profile")]
mod store;
use crate::cloud::{CloudLibrary, Recording, is_apple_media_url};
use cortland_core::{CoreError, CoreResult};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
#[cfg(feature = "store-profile")]
pub use store::Store;
use url::Url;

const HEADERS: &[(&str, &str)] = &[
    ("Client-DAAP-Version", "3.9"),
    ("Client-Cloud-DAAP-Version", "1.6/UnknownAndroid"),
    ("X-DAAP-Supported-Features", "1643"),
    ("Accept-Encoding", "identity"),
];
const LIMIT: usize = 1024 * 1024;

/// The host owns Store authorization and the authenticated bag's library-daap
/// base URL. Issue only relative GETs against that origin, reject cross-origin redirects,
/// bound the response while reading, and propagate non-2xx status as an error.
pub trait StoreSession: Send + Sync {
    fn get(&self, path: &str, headers: &[(&str, &str)], limit: usize) -> CoreResult<Vec<u8>>;
}

pub struct LibrarySync<S> {
    store: S,
    session: u32,
    database: u32,
    revision: u32,
}

pub(crate) type Reader = LibrarySync<Arc<dyn StoreSession>>;

/// Load and invalidate account-bound readers without requiring a saved profile
/// in clients that only use in-memory authorization.
pub(crate) trait ReaderProvider: Send + Sync {
    fn reader(&self) -> CoreResult<Option<Arc<Reader>>>;
    fn invalidate(&self, reader: &Arc<Reader>);
}

/// An attached transport stays bound to one subscriber. Renew only the
/// DAAP session and snapshot, never the underlying account authorization.
pub(crate) struct AttachedSync {
    store: Arc<dyn StoreSession>,
    cached: Mutex<Option<Arc<Reader>>>,
}

impl AttachedSync {
    pub(crate) fn new(reader: Reader) -> Self {
        Self {
            store: reader.store.clone(),
            cached: Mutex::new(Some(Arc::new(reader))),
        }
    }
}

impl ReaderProvider for AttachedSync {
    fn reader(&self) -> CoreResult<Option<Arc<Reader>>> {
        let mut cached = self.cached.lock().map_err(|_| invalid())?;
        if cached.is_none() {
            *cached = Some(Arc::new(LibrarySync::connect(self.store.clone())?));
        }
        Ok(cached.clone())
    }

    fn invalidate(&self, reader: &Arc<Reader>) {
        if let Ok(mut cached) = self.cached.lock() {
            cached.take_if(|current| Arc::ptr_eq(current, reader));
        }
    }
}

impl StoreSession for Arc<dyn StoreSession> {
    fn get(&self, path: &str, headers: &[(&str, &str)], limit: usize) -> CoreResult<Vec<u8>> {
        (**self).get(path, headers, limit)
    }
}

impl StoreSession for Box<dyn StoreSession> {
    fn get(&self, path: &str, headers: &[(&str, &str)], limit: usize) -> CoreResult<Vec<u8>> {
        (**self).get(path, headers, limit)
    }
}

impl<S: StoreSession> LibrarySync<S> {
    pub(crate) fn shared(self) -> Reader
    where
        S: 'static,
    {
        LibrarySync {
            store: Arc::new(self.store),
            session: self.session,
            database: self.database,
            revision: self.revision,
        }
    }

    pub fn connect(store: S) -> CoreResult<Self> {
        let login = store.get("login", HEADERS, LIMIT)?;
        let session = envelope(&login, b"mlog")?.number(b"mlid")?;
        let update = store.get(
            &format!("update?session-id={session}&revision-number=1"),
            HEADERS,
            LIMIT,
        )?;
        let revision = envelope(&update, b"mupd")?.number(b"musr")?;
        let databases = store.get(
            &format!("databases?session-id={session}&revision-number={revision}&delta=0"),
            HEADERS,
            LIMIT,
        )?;
        // Never pick an arbitrary library when multiple databases are present.
        let database = envelope(&databases, b"avdb")?
            .one(b"mlcl")?
            .one(b"mlit")?
            .number(b"miid")?;
        Ok(Self {
            store,
            session,
            database,
            revision,
        })
    }

    /// On-demand read for one track. Avoid this during library pagination.
    /// The two sessions must belong to the same account.
    pub fn upload_metadata(
        &self,
        library: &CloudLibrary,
        id: &str,
    ) -> CoreResult<cortland_core::UploadMetadata> {
        let recording = library.recording(id)?;
        let mut tags = recording.supplement(Default::default());
        if tags.lyrics.is_none() {
            tags.lyrics = self.custom_lyrics(&recording)?;
        }
        Ok(tags)
    }

    /// Read an upload's separate lyrics attachment. Preserve the original
    /// text for the same TTML/LRC/plain-text parser as embedded tags.
    pub fn custom_lyrics(&self, recording: &Recording) -> CoreResult<Option<String>> {
        download_lyrics(|| self.attachment(recording))
    }

    pub(crate) fn attachment(&self, recording: &Recording) -> CoreResult<Option<Url>> {
        let id = recording
            .cloud_id
            .filter(|id| *id != 0)
            .ok_or(CoreError::Unavailable("Cloud item ID"))?;
        let path = format!(
            "databases/{}/items/{id}/extra_data/cloud-lyrics-info?session-id={}",
            self.database, self.session
        );
        let bytes = self.store.get(&path, HEADERS, LIMIT)?;
        let info = envelope(&bytes, b"aeCl")?;
        let mut found = None;
        for (tag, entry) in info.0 {
            if tag != b"mdcl" {
                continue;
            }
            let fields = Fields::parse(entry)?;
            let key = fields.bytes(b"mdky")?;
            if !key.eq_ignore_ascii_case(b"url") {
                continue;
            }
            let value = fields.bytes(b"mdvl")?;
            let url = std::str::from_utf8(value)
                .ok()
                .and_then(|s| Url::parse(s).ok())
                .ok_or_else(invalid)?;
            if !is_apple_media_url(&url) || url.fragment().is_some() || found.replace(url).is_some()
            {
                return Err(invalid());
            }
        }
        Ok(found)
    }
}

pub(crate) fn download_lyrics(
    resolve: impl FnMut() -> CoreResult<Option<Url>>,
) -> CoreResult<Option<String>> {
    // A separate HTTPS agent never receives the Store's authorization headers.
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .http_status_as_error(false)
        .build()
        .new_agent();
    download_with(resolve, |url| {
        agent
            .get(url.as_str())
            .call()
            .map_err(|_| CoreError::Network("Cloud lyrics download failed".into()))
    })
}

fn download_with(
    mut resolve: impl FnMut() -> CoreResult<Option<Url>>,
    mut get: impl FnMut(&Url) -> CoreResult<ureq::http::Response<ureq::Body>>,
) -> CoreResult<Option<String>> {
    let Some(url) = resolve()? else {
        return Ok(None);
    };
    let mut response = get(&url)?;
    if response.status() != 200 {
        let error = crate::cloud::response_error(&response);
        if response.headers().contains_key("retry-after")
            || !crate::cloud::refresh_signed_urls(&error)
        {
            return Err(error);
        }
        drop(response);
        // A failed download is not evidence that the song has no lyrics.
        let Some(fresh) = resolve()?.filter(|fresh| fresh != &url) else {
            return Err(error);
        };
        response = get(&fresh)?;
        if response.status() != 200 {
            return Err(crate::cloud::response_error(&response));
        }
    }
    if let Some(mime) = response
        .headers()
        .get(ureq::http::header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.split(';').next())
        && [
            "text/html",
            "application/xhtml+xml",
            "application/json",
            "application/problem+json",
        ]
        .iter()
        .any(|kind| mime.trim().eq_ignore_ascii_case(kind))
    {
        return Err(invalid());
    }
    let bytes = response
        .into_body()
        .into_with_config()
        .limit(LIMIT as u64)
        .read_to_vec()
        .map_err(|_| invalid())?;
    attachment_text(bytes)
}

// Only a byte-order mark selects UTF-16. Never guess a legacy encoding or
// replace malformed code units, which could change words and timestamps.
fn attachment_text(bytes: Vec<u8>) -> CoreResult<Option<String>> {
    let text = match bytes.as_slice() {
        [0xff, 0xfe, data @ ..] | [0xfe, 0xff, data @ ..] => {
            let (units, tail) = data.as_chunks::<2>();
            if !tail.is_empty() {
                return Err(invalid());
            }
            let decode = if bytes[0] == 0xff {
                u16::from_le_bytes
            } else {
                u16::from_be_bytes
            };
            char::decode_utf16(units.iter().copied().map(decode))
                .collect::<Result<String, _>>()
                .map_err(|_| invalid())?
        }
        _ => String::from_utf8(bytes).map_err(|_| invalid())?,
    };
    let content = text.trim_start_matches('\u{feff}').trim();
    if content.is_empty() {
        return Ok(None);
    }
    if text.contains('\0')
        || ["<!doctype html", "<html>", "<html "].iter().any(|prefix| {
            content
                .get(..prefix.len())
                .is_some_and(|s| s.eq_ignore_ascii_case(prefix))
        })
    {
        return Err(invalid());
    }
    Ok(Some(text))
}

fn invalid() -> CoreError {
    CoreError::Network("Invalid Apple Cloud Library response".into())
}

fn envelope<'a>(data: &'a [u8], tag: &[u8; 4]) -> CoreResult<Fields<'a>> {
    let fields = Fields::parse(data)?.one(tag)?;
    if fields.0.iter().any(|(t, _)| *t == b"mstt") {
        let status = fields.number(b"mstt")?;
        if status != 200 {
            return Err(crate::cloud::status_error(
                status.try_into().map_err(|_| invalid())?,
            ));
        }
    }
    Ok(fields)
}

// DMAP lengths exclude the four-character code and big-endian length.
// Traverse only known containers. Opaque values can contain unrelated tags.
struct Fields<'a>(Vec<(&'a [u8], &'a [u8])>);
impl<'a> Fields<'a> {
    fn parse(mut data: &'a [u8]) -> CoreResult<Self> {
        if data.len() > LIMIT {
            return Err(invalid());
        }
        let mut entries = Vec::new();
        while !data.is_empty() {
            let (header, rest) = data.split_at_checked(8).ok_or_else(invalid)?;
            let length =
                u32::from_be_bytes(header[4..].try_into().map_err(|_| invalid())?) as usize;
            let (value, tail) = rest.split_at_checked(length).ok_or_else(invalid)?;
            entries.push((&header[..4], value));
            data = tail;
        }
        Ok(Self(entries))
    }
    fn bytes(&self, tag: &[u8; 4]) -> CoreResult<&'a [u8]> {
        let mut matches = self.0.iter().filter(|(t, _)| *t == tag);
        let (_, value) = matches.next().ok_or_else(invalid)?;
        if matches.next().is_some() {
            return Err(invalid());
        }
        Ok(value)
    }
    fn one(&self, tag: &[u8; 4]) -> CoreResult<Self> {
        Self::parse(self.bytes(tag)?)
    }
    fn number(&self, tag: &[u8; 4]) -> CoreResult<u32> {
        Ok(u32::from_be_bytes(
            self.bytes(tag)?.try_into().map_err(|_| invalid())?,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    pub(super) fn field(tag: &[u8; 4], bytes: &[u8]) -> Vec<u8> {
        [tag.as_slice(), &(bytes.len() as u32).to_be_bytes(), bytes].concat()
    }
    fn entry(url: &str) -> Vec<u8> {
        field(
            b"mdcl",
            &[field(b"mdky", b"url"), field(b"mdvl", url.as_bytes())].concat(),
        )
    }
    struct Fixture(Vec<u8>);
    impl StoreSession for Fixture {
        fn get(&self, path: &str, headers: &[(&str, &str)], limit: usize) -> CoreResult<Vec<u8>> {
            assert_eq!(headers, HEADERS);
            assert_eq!(limit, LIMIT);
            Ok(match path {
                "login" => field(b"mlog", &field(b"mlid", &7_u32.to_be_bytes())),
                "update?session-id=7&revision-number=1" => {
                    field(b"mupd", &field(b"musr", &9_u32.to_be_bytes()))
                }
                "databases?session-id=7&revision-number=9&delta=0" => field(
                    b"avdb",
                    &field(
                        b"mlcl",
                        &field(b"mlit", &field(b"miid", &1_u32.to_be_bytes())),
                    ),
                ),
                "databases/1/items/42/extra_data/cloud-lyrics-info?session-id=7" => {
                    field(b"aeCl", &self.0)
                }
                _ => panic!("unexpected Store request"),
            })
        }
    }
    fn attachment(bytes: Vec<u8>) -> CoreResult<Option<Url>> {
        LibrarySync::connect(Fixture(bytes))?.attachment(&Recording {
            cloud_id: Some(42),
            ..Default::default()
        })
    }
    fn response(status: u16, body: &[u8]) -> ureq::http::Response<ureq::Body> {
        ureq::http::Response::builder()
            .status(status)
            .body(ureq::Body::builder().data(body.to_vec()))
            .unwrap()
    }

    #[test]
    fn refreshes_only_the_signed_download_and_preserves_timing_text() {
        let text = "[00:01.25]First\r\n[00:03.00]Second";
        for status in [401, 403, 404, 410] {
            let mut urls = [
                "https://store.blobstore.apple.com/lyrics?key=first",
                "https://store.blobstore.apple.com/lyrics?key=second",
            ]
            .into_iter();
            let mut calls = 0;
            let result = download_with(
                || attachment(entry(urls.next().expect("only one refresh"))),
                |url| {
                    calls += 1;
                    if calls == 1 {
                        assert_eq!(url.query(), Some("key=first"));
                        Ok(response(status, b"ignored error body"))
                    } else {
                        assert_eq!(url.query(), Some("key=second"));
                        Ok(response(200, text.as_bytes()))
                    }
                },
            )
            .unwrap();
            assert_eq!(calls, 2);
            assert_eq!(result.as_deref(), Some(text));
        }
    }

    #[test]
    fn attachment_retry_requires_a_new_url_and_never_repeats() {
        let first = "https://store.blobstore.apple.com/lyrics?key=first";
        for (next, expected) in [
            (entry(first), 1),
            (vec![], 1),
            (
                entry("https://store.blobstore.apple.com/lyrics?key=second"),
                2,
            ),
        ] {
            let mut replies = [entry(first), next].into_iter();
            let mut calls = 0;
            let result = download_with(
                || attachment(replies.next().expect("only one refresh")),
                |_| {
                    calls += 1;
                    Ok(response(403, b"private"))
                },
            );
            assert!(matches!(result, Err(CoreError::RequestRejected(403))));
            assert_eq!(calls, expected);
        }
    }

    #[test]
    fn attachment_denials_rate_limits_and_missing_data_remain_distinct() {
        let result = download_with(
            || attachment(field(b"mstt", &403_u32.to_be_bytes())),
            |_| panic!("Store denied the request"),
        );
        assert!(matches!(result, Err(CoreError::RequestRejected(403))));
        assert!(download_with(|| Ok(None), |_| panic!()).unwrap().is_none());
        for (status, retry_after) in [(403, true), (429, false), (503, true), (302, false)] {
            let mut once = Some(entry("https://store.blobstore.apple.com/lyrics"));
            let result = download_with(
                || attachment(once.take().expect("unexpected retry")),
                |_| {
                    let mut reply = response(status, b"private");
                    if retry_after {
                        reply
                            .headers_mut()
                            .insert("retry-after", "60".parse().unwrap());
                    }
                    Ok(reply)
                },
            );
            assert!(matches!(result, Err(CoreError::RequestRejected(code)) if code == status));
        }
    }

    #[test]
    fn temporary_store_and_download_failures_are_retryable_without_renewal() {
        for status in [408u16, 500, 502, 503, 504] {
            let store = attachment(field(b"mstt", &u32::from(status).to_be_bytes()));
            assert!(store.unwrap_err().can_retry_read());
            for renew in [false, true] {
                let mut urls = [
                    "https://media.apple.com/first",
                    "https://media.apple.com/next",
                ]
                .into_iter();
                let result = download_with(
                    || attachment(entry(urls.next().unwrap())),
                    |url| {
                        Ok(response(
                            if renew && url.path() == "/first" {
                                403
                            } else {
                                status
                            },
                            b"private",
                        ))
                    },
                );
                assert!(result.unwrap_err().can_retry_read());
                assert_eq!(urls.len(), usize::from(!renew));
            }
        }
    }

    #[test]
    fn attachment_text_preserves_unicode_and_rejects_error_pages() {
        let lyrics = "[00:01.25]霧🌧\r\n[00:03.00]Second";
        for encode in [u16::to_le_bytes, u16::to_be_bytes] {
            let bytes = format!("\u{feff}{lyrics}")
                .encode_utf16()
                .flat_map(encode)
                .collect();
            assert_eq!(attachment_text(bytes).unwrap().as_deref(), Some(lyrics));
        }
        assert!(
            attachment_text(b"\xef\xbb\xbf  ".to_vec())
                .unwrap()
                .is_none()
        );
        for body in [
            b"\xff\xfeX".as_slice(),
            b"\xfe\xff\xd8\x00",
            b"x\0",
            b" <!DOCTYPE HTML>",
            b"<HTML lang='en'>",
        ] {
            assert!(attachment_text(body.to_vec()).is_err());
        }
        for mime in [
            "text/html; charset=UTF-8",
            "application/json",
            "application/problem+json",
        ] {
            let result = download_with(
                || attachment(entry("https://media.apple.com/file")),
                |_| {
                    let mut reply = response(200, b"private");
                    reply
                        .headers_mut()
                        .insert("content-type", mime.parse().unwrap());
                    Ok(reply)
                },
            );
            assert!(result.is_err());
        }
    }

    #[test]
    fn attachment_refresh_revalidates_the_destination_and_bounds_the_body() {
        let first = entry("https://store.blobstore.apple.com/lyrics?key=first");
        let mut urls = [first.clone(), entry("https://apple.com.example.org/lyrics")].into_iter();
        let mut calls = 0;
        let result = download_with(
            || attachment(urls.next().unwrap()),
            |_| {
                calls += 1;
                Ok(response(403, b""))
            },
        );
        assert!(result.is_err());
        assert_eq!(calls, 1);
        for bytes in [vec![b'a'; LIMIT + 1], vec![0xff]] {
            assert!(
                download_with(|| attachment(first.clone()), |_| Ok(response(200, &bytes))).is_err()
            );
        }
    }

    struct NoMusicApi;
    impl cortland_core::TokenProvider for NoMusicApi {
        fn developer_or_web_token(&self) -> CoreResult<String> {
            panic!("unexpected Music API request")
        }
        fn media_user_token(&self) -> CoreResult<Option<String>> {
            panic!("unexpected subscriber request")
        }
    }
    #[test]
    fn injected_store_renews_once_after_server_changes_and_ignores_stale_cursors() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};

        struct Changing(Arc<AtomicUsize>);
        impl StoreSession for Changing {
            fn get(
                &self,
                path: &str,
                headers: &[(&str, &str)],
                limit: usize,
            ) -> CoreResult<Vec<u8>> {
                if path == "login" {
                    self.0.fetch_add(1, SeqCst);
                }
                let revision = self.0.load(SeqCst) as u32;
                if path.starts_with("update?") {
                    return Ok(field(b"mupd", &field(b"musr", &revision.to_be_bytes())));
                }
                if path.starts_with("databases?") {
                    assert!(path.contains(&format!("revision-number={revision}&")));
                    return Fixture(vec![]).get(
                        "databases?session-id=7&revision-number=9&delta=0",
                        headers,
                        limit,
                    );
                }
                if path.starts_with("databases/1/items?") {
                    assert!(path.contains(&format!("revision-number={revision}&")));
                    let current = revision.max(2);
                    return Ok(field(
                        b"adbs",
                        &[field(b"musr", &current.to_be_bytes()), field(b"mlcl", &[])].concat(),
                    ));
                }
                Fixture(vec![]).get(path, headers, limit)
            }
        }

        let opens = Arc::new(AtomicUsize::new(0));
        let library = CloudLibrary::new(Arc::new(NoMusicApi));
        library
            .attach_sync(LibrarySync::connect(Changing(opens.clone())).unwrap())
            .unwrap();
        assert!(matches!(
            library.songs(None, None),
            Err(CoreError::LibraryChanged)
        ));
        assert_eq!(opens.load(SeqCst), 1);
        std::thread::scope(|scope| {
            for _ in 0..4 {
                scope.spawn(|| assert!(library.songs(None, None).unwrap().items.is_empty()));
            }
        });
        assert_eq!(opens.load(SeqCst), 2);
        for (revision, source) in [(1, "songs"), (2, "playlists")] {
            let stale = serde_json::from_value(
                serde_json::json!({"offset":1,"revision":revision,"source":source}),
            )
            .unwrap();
            assert!(matches!(
                library.songs(None, Some(stale)),
                Err(CoreError::LibraryChanged)
            ));
        }
        assert!(library.attachment_lyrics(42).unwrap().is_none());
        assert_eq!(opens.load(SeqCst), 2);
    }

    #[test]
    fn late_invalidation_preserves_the_replacement_reader() {
        let sync = LibrarySync::connect(Fixture(Vec::new())).unwrap();
        let provider = AttachedSync::new(sync.shared());
        let first = provider.reader().unwrap().unwrap();
        provider.invalidate(&first);
        let replacement = provider.reader().unwrap().unwrap();
        assert!(!Arc::ptr_eq(&first, &replacement));
        provider.invalidate(&first);
        assert!(Arc::ptr_eq(
            &replacement,
            &provider.reader().unwrap().unwrap()
        ));
    }

    #[test]
    fn direct_attachment_denial_requires_store_access_without_music_api_calls() {
        use std::sync::atomic::{AtomicUsize, Ordering::SeqCst};
        struct Denied {
            opens: Arc<AtomicUsize>,
            status: u32,
        }
        impl StoreSession for Denied {
            fn get(
                &self,
                path: &str,
                headers: &[(&str, &str)],
                limit: usize,
            ) -> CoreResult<Vec<u8>> {
                if path == "login" {
                    self.opens.fetch_add(1, SeqCst);
                }
                Fixture(field(b"mstt", &self.status.to_be_bytes())).get(path, headers, limit)
            }
        }
        for status in [401_u32, 403, 429] {
            let library = CloudLibrary::new(Arc::new(NoMusicApi));
            let opens = Arc::new(AtomicUsize::new(0));
            let sync = LibrarySync::connect(Denied {
                opens: opens.clone(),
                status,
            })
            .unwrap();
            library.attach_sync(sync).unwrap();
            let error = library.attachment_lyrics(42).unwrap_err();
            assert_eq!(opens.load(SeqCst), 1);
            assert!(library.attachment_lyrics(42).is_err());
            assert_eq!(opens.load(SeqCst), if status == 429 { 1 } else { 2 });
            if status == 429 {
                assert!(matches!(error, CoreError::RequestRejected(429)));
            } else {
                assert!(matches!(error, CoreError::AuthRequired(_)));
            }
        }
    }

    #[test]
    fn resolves_only_the_requested_attachment() {
        let url = "https://store.blobstore.apple.com/lyrics";
        assert_eq!(attachment(entry(url)).unwrap().unwrap().as_str(), url);
        assert!(attachment(vec![]).unwrap().is_none());
        assert!(attachment([entry(url), entry(url)].concat()).is_err());
        assert!(attachment(entry("https://apple.com.example.org/lyrics")).is_err());
        assert!(attachment(entry("invalid url")).is_err());
        assert!(attachment(field(b"junk", &entry(url))).unwrap().is_none());
    }
    #[test]
    fn rejects_truncation_duplicate_ids_and_failed_sessions() {
        let id = field(b"mlid", &3_u32.to_be_bytes());
        for len in 1..id.len() {
            assert!(Fields::parse(&id[..len]).is_err());
        }
        assert!(
            Fields::parse(&[id.clone(), id].concat())
                .unwrap()
                .number(b"mlid")
                .is_err()
        );
        assert!(matches!(
            attachment(field(b"mstt", &403_u32.to_be_bytes())),
            Err(CoreError::RequestRejected(403))
        ));
    }
}
