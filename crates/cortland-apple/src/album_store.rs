//! Settled public album pages that outlive the process. Requests carrying a
//! subscriber token, searches and lookups derived from a library stay in memory.
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use url::Url;

const MAX_ENTRIES: usize = 256;
const MAX_BYTES: u64 = 24 * 1024 * 1024;
const MAX_ENTRY_BYTES: u64 = 1024 * 1024;
const MAX_AGE: Duration = Duration::from_secs(7 * 24 * 60 * 60);
// Track availability and credits still move around a release date.
const SETTLED_DAYS: i64 = 14;

pub(crate) struct AlbumStore {
    directory: PathBuf,
    refreshing: Mutex<HashSet<String>>,
}

pub(crate) struct StoredAlbum {
    pub body: Vec<u8>,
    pub age: Duration,
}

impl AlbumStore {
    pub(crate) fn new(directory: PathBuf) -> Self {
        Self {
            directory,
            refreshing: Mutex::default(),
        }
    }

    /// Only an album's own first page. Continuations and ID lists don't qualify.
    pub(crate) fn accepts(url: &Url) -> bool {
        let mut path = url.path().split('/').skip(1);
        url.as_str().starts_with(crate::catalog::API)
            && path.next() == Some("v1")
            && path.next() == Some("catalog")
            && path.next().is_some()
            && path.next() == Some("albums")
            && path
                .next()
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
            && path.next().is_none()
    }

    pub(crate) fn load(&self, url: &Url) -> Option<StoredAlbum> {
        let path = self.path(url);
        let mut bytes = Vec::new();
        std::fs::File::open(&path)
            .ok()?
            .take(MAX_ENTRY_BYTES + 4096)
            .read_to_end(&mut bytes)
            .ok()?;
        let entry = decode(bytes, url).filter(|entry| settled(&entry.body));
        if entry.is_none() {
            let _ = std::fs::remove_file(path);
        }
        entry
    }

    /// Replace the stored page, or drop it when the new one is unsettled.
    pub(crate) fn save(&self, url: &Url, body: &[u8]) {
        if body.len() as u64 > MAX_ENTRY_BYTES || !settled(body) {
            self.remove(url);
        } else if self.write(url, body).is_ok() {
            let _ = prune(&self.directory);
        }
    }

    pub(crate) fn remove(&self, url: &Url) {
        let _ = std::fs::remove_file(self.path(url));
    }

    /// Claim the only refresh for a page. Pair with `finish_refresh`.
    pub(crate) fn begin_refresh(&self, url: &Url) -> bool {
        self.refreshing.lock().unwrap().insert(url.to_string())
    }

    pub(crate) fn finish_refresh(&self, url: &Url) {
        self.refreshing.lock().unwrap().remove(url.as_str());
    }

    fn path(&self, url: &Url) -> PathBuf {
        let digest = Sha256::digest(url.as_str().as_bytes());
        self.directory.join(format!("{digest:x}"))
    }

    fn write(&self, url: &Url, body: &[u8]) -> io::Result<()> {
        std::fs::create_dir_all(&self.directory)?;
        let mut file = tempfile::NamedTempFile::new_in(&self.directory)?;
        writeln!(file, "{} {url}", unix_time().as_secs())?;
        file.write_all(body)?;
        file.persist(self.path(url))?;
        Ok(())
    }
}

fn unix_time() -> Duration {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
}

fn decode(mut bytes: Vec<u8>, url: &Url) -> Option<StoredAlbum> {
    let end = bytes.iter().position(|&b| b == b'\n')?;
    let (saved, stored_url) = std::str::from_utf8(&bytes[..end]).ok()?.split_once(' ')?;
    let saved = Duration::from_secs(saved.parse().ok()?);
    // A clock that moved backwards makes the age unknown.
    let age = unix_time().checked_sub(saved)?;
    if stored_url != url.as_str() || age > MAX_AGE {
        return None;
    }
    bytes.drain(..=end);
    Some(StoredAlbum { body: bytes, age })
}

/// Complete albums past their release window rarely change. This also rejects
/// damaged entries, because it parses the whole document.
fn settled(body: &[u8]) -> bool {
    #[derive(serde::Deserialize)]
    struct Page {
        data: Vec<Album>,
        #[serde(default)]
        errors: Vec<serde::de::IgnoredAny>,
    }
    #[derive(serde::Deserialize)]
    struct Album {
        #[serde(rename = "type")]
        kind: String,
        attributes: Attributes,
    }
    #[derive(serde::Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Attributes {
        #[serde(default)]
        is_complete: bool,
        release_date: String,
    }
    let Ok(page) = serde_json::from_slice::<Page>(body) else {
        return false;
    };
    let [album] = page.data.as_slice() else {
        return false;
    };
    // Older releases can carry only a year or a month.
    let date = &album.attributes.release_date;
    let date = match date.len() {
        4 => format!("{date}-12-31"),
        7 => format!("{date}-28"),
        _ => date.clone(),
    };
    let today = i64::try_from(unix_time().as_secs() / 86_400).unwrap_or(0);
    page.errors.is_empty()
        && album.kind == "albums"
        && album.attributes.is_complete
        && chrono::NaiveDate::parse_from_str(&date, "%Y-%m-%d").is_ok_and(|released| {
            let released = released
                .signed_duration_since(chrono::NaiveDate::default())
                .num_days();
            today - released >= SETTLED_DAYS
        })
}

fn prune(directory: &Path) -> io::Result<()> {
    let mut entries = Vec::new();
    let mut bytes = 0;
    for entry in std::fs::read_dir(directory)?.flatten() {
        if let Ok(metadata) = entry.metadata()
            && metadata.is_file()
            && let Ok(modified) = metadata.modified()
        {
            bytes += metadata.len();
            entries.push((modified, entry.path(), metadata.len()));
        }
    }
    if entries.len() <= MAX_ENTRIES && bytes <= MAX_BYTES {
        return Ok(());
    }
    entries.sort_unstable();
    let mut count = entries.len();
    for (_, path, size) in entries {
        if count <= MAX_ENTRIES && bytes <= MAX_BYTES {
            break;
        }
        std::fs::remove_file(path)?;
        count -= 1;
        bytes -= size;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn album(id: usize) -> Url {
        Url::parse(&format!(
            "{}/v1/catalog/us/albums/{id}?include=tracks",
            crate::catalog::API
        ))
        .unwrap()
    }

    fn body(date: &str, complete: bool) -> Vec<u8> {
        serde_json::json!({"data":[{"type":"albums","id":"1",
            "attributes":{"isComplete":complete,"releaseDate":date}}]})
        .to_string()
        .into_bytes()
    }

    #[test]
    fn only_single_public_album_pages_qualify() {
        assert!(AlbumStore::accepts(&album(1)));
        for path in [
            "/v1/me/library/albums/1",
            "/v1/catalog/us/albums/l.abc",
            "/v1/catalog/us/albums/1/tracks",
            "/v1/catalog/us/albums?ids=1,2",
            "/v1/catalog/us/songs/1",
            "/v1/catalog/us/search?term=private",
        ] {
            let url = Url::parse(crate::catalog::API).unwrap().join(path).unwrap();
            assert!(!AlbumStore::accepts(&url), "{path}");
        }
        let other = Url::parse("https://example.org/v1/catalog/us/albums/1").unwrap();
        assert!(!AlbumStore::accepts(&other));
    }

    #[test]
    fn unsettled_expired_and_damaged_pages_are_never_replayed() {
        let directory = tempfile::tempdir().unwrap();
        let store = AlbumStore::new(directory.path().join("albums"));
        let url = album(1);
        let old = body("1999", true);
        store.save(&url, &old);
        assert_eq!(store.load(&url).unwrap().body, old);

        let recent = chrono::NaiveDate::default()
            + chrono::Duration::days((unix_time().as_secs() / 86_400) as i64 - 3);
        for unsettled in [
            body(&recent.to_string(), true),
            body("2999-01-01", true),
            body("1999-01-01", false),
        ] {
            store.save(&url, &old);
            store.save(&url, &unsettled);
            assert!(store.load(&url).is_none());
        }

        let now = unix_time().as_secs();
        for header in [
            format!("{} {url}\n", now - MAX_AGE.as_secs() - 5),
            format!("{} {url}\n", now + 60),
            format!("{now} {}\n", album(2)),
        ] {
            let mut bytes = header.into_bytes();
            bytes.extend(&old);
            std::fs::write(store.path(&url), bytes).unwrap();
            assert!(store.load(&url).is_none());
            assert!(!store.path(&url).exists());
        }
        store.save(&url, &old);
        let bytes = std::fs::read(store.path(&url)).unwrap();
        std::fs::write(store.path(&url), &bytes[..bytes.len() - 1]).unwrap();
        assert!(store.load(&url).is_none());
    }

    #[test]
    fn stored_pages_stay_bounded() {
        let directory = tempfile::tempdir().unwrap();
        let store = AlbumStore::new(directory.path().to_owned());
        let page = body("1999-01-01", true);
        for id in 0..MAX_ENTRIES + 5 {
            store.save(&album(id), &page);
        }
        assert_eq!(directory.path().read_dir().unwrap().count(), MAX_ENTRIES);
        assert!(store.load(&album(MAX_ENTRIES + 4)).is_some());
    }
}
