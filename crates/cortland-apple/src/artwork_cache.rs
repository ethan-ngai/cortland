use cortland_core::{CoreError, CoreResult, traits::ArtworkVideoPreview};
use sha2::{Digest as _, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeSet, HashMap, VecDeque},
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

const MAX_RECENT: usize = 256;
const MAX_RECENT_BYTES: usize = 128 * 1024 * 1024;
// Thumbnails run about 5 KB, so a tighter count would strand most of the byte budget.
const MAX_DISK_ENTRIES: usize = 8192;
const MAX_DISK_BYTES: u64 = 256 * 1024 * 1024;
const DISK_RESCAN_INTERVAL: usize = 256;
/// Reads renew a file's age at most this often, keeping used artwork ahead of eviction.
const DISK_RENEWAL_INTERVAL: Duration = Duration::from_secs(24 * 60 * 60);

type Digest = [u8; 32];

type Download = Arc<DownloadState>;
type DownloadResult = CoreResult<Arc<Vec<u8>>>;

#[derive(Default)]
struct DownloadState {
    result: OnceLock<DownloadResult>,
    motion: OnceLock<MotionProgress>,
    aliased: AtomicBool,
}

#[derive(Default)]
struct MotionProgress {
    state: Mutex<MotionState>,
    changed: Condvar,
}

#[derive(Default)]
enum MotionState {
    #[default]
    Idle,
    Downloading,
    Prefix(Arc<[u8]>),
}

struct MotionLeader<'a>(&'a MotionProgress);

impl Drop for MotionLeader<'_> {
    fn drop(&mut self) {
        // Waiters may retry after an unwind or read the result after completion.
        let mut state = self.0.state.lock().unwrap();
        *state = MotionState::Idle;
        self.0.changed.notify_all();
    }
}

#[derive(Default)]
pub(super) struct ArtworkCache {
    pub directory: Option<PathBuf>,
    recent: Mutex<RecentDownloads>,
    disk: Arc<DiskCache>,
    disk_directory_seen: AtomicBool,
    writer: Option<std::sync::mpsc::SyncSender<(Digest, Arc<Vec<u8>>)>>,
}

#[derive(Default)]
struct DiskCache {
    /// Held only for memory work so a lookup never waits on the filesystem.
    index: Mutex<Option<DiskIndex>>,
    /// Orders publishing, scanning and eviction. Taken before the index.
    files: Mutex<()>,
}

impl ArtworkCache {
    pub(super) fn enable_async_writes(&mut self) {
        let Some(directory) = self.directory.clone().filter(|_| self.writer.is_none()) else {
            return;
        };
        let (tx, rx) = std::sync::mpsc::sync_channel::<(Digest, Arc<Vec<u8>>)>(256);
        let disk = self.disk.clone();
        let _ = std::thread::Builder::new()
            .name("cortland-artwork-disk".into())
            .spawn(move || {
                // Requests that beat this scan open their files directly.
                let _ = disk.ensure_scanned(&directory);
                while let Ok((digest, bytes)) = rx.recv() {
                    let _ = disk.write(&directory, digest, &bytes);
                }
            });
        self.writer = Some(tx);
    }
}

#[derive(Default)]
struct RecentDownloads {
    downloads: HashMap<String, RecentDownload>,
    order: VecDeque<String>,
    buffers: HashMap<usize, RecentBuffer>,
    bytes: usize,
}

#[derive(Default)]
struct RecentDownload {
    download: Download,
    buffer: Option<usize>,
}

struct RecentBuffer {
    capacity: usize,
    entries: usize,
}

#[derive(Clone, Copy)]
struct ArtworkFetch<'a> {
    url: &'a str,
    key: &'a str,
    public: bool,
    limit: u64,
}

impl ArtworkCache {
    pub(super) fn is_cached(&self, url: &str, public: bool) -> bool {
        if self
            .recent
            .lock()
            .unwrap()
            .downloads
            .get(url)
            .and_then(|entry| entry.download.result.get()?.as_ref().ok())
            .is_some()
        {
            return true;
        }
        let Some(directory) = self.directory.as_deref().filter(|_| public) else {
            return false;
        };
        // This runs on the UI thread. An unread directory only costs a priority hint.
        self.directory_exists(directory)
            && self
                .disk
                .index
                .lock()
                .unwrap()
                .as_ref()
                .is_some_and(|index| index.files.contains_key(&digest(url)))
    }

    fn directory_exists(&self, directory: &Path) -> bool {
        if self.disk_directory_seen.load(Ordering::Relaxed) {
            return true;
        }
        match directory.try_exists() {
            Ok(true) => {
                self.disk_directory_seen.store(true, Ordering::Relaxed);
                true
            }
            // A later request can see a directory another instance creates.
            Ok(false) => false,
            Err(_) => true,
        }
    }

    pub(super) fn load(
        &self,
        url: &str,
        public: bool,
        limit: u64,
        cached_alternatives: impl IntoIterator<Item = String>,
        fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
    ) -> DownloadResult {
        self.load_preferred(url, public, limit, cached_alternatives, fetch, || None)
    }

    pub(super) fn load_preferred(
        &self,
        url: &str,
        public: bool,
        limit: u64,
        cached_alternatives: impl IntoIterator<Item = String>,
        fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
        fallback: impl FnOnce() -> Option<DownloadResult>,
    ) -> DownloadResult {
        let (key, download) = self.recent.lock().unwrap().touch_still(url);
        let request = ArtworkFetch {
            url,
            key: &key,
            public,
            limit,
        };
        let mut fallback = Some(fallback);
        let result = self.load_still(request, &download, Some(cached_alternatives), fetch, || {
            fallback.take().unwrap()()
        });
        // An exact requester can finish the shared flight first.
        if matches!(result, Err(CoreError::NotFound(_)))
            && let Some(load_fallback) = fallback
            && let Some(fallback) = load_fallback()
        {
            return fallback;
        }
        result
    }

    pub(super) fn load_exact(
        &self,
        url: &str,
        public: bool,
        limit: u64,
        fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
    ) -> DownloadResult {
        let mut fetch = Some(fetch);
        loop {
            let (key, download) = self.recent.lock().unwrap().touch_still(url);
            let request = ArtworkFetch {
                url,
                key: &key,
                public,
                limit,
            };
            let result = self.load_still(
                request,
                &download,
                None::<[String; 0]>,
                || fetch.take().unwrap()(),
                || None,
            );
            if !download.aliased.load(Ordering::Relaxed) {
                return result;
            }

            // A ready alias may be evicted while its callers still have a handle.
            let exact_key = exact_artwork_key(url);
            let exact = {
                let mut recent = self.recent.lock().unwrap();
                if !recent
                    .downloads
                    .get(url)
                    .is_some_and(|current| Arc::ptr_eq(&current.download, &download))
                {
                    continue;
                }
                recent.touch(&exact_key)
            };
            return self.load_still(
                ArtworkFetch {
                    key: &exact_key,
                    ..request
                },
                &exact,
                None::<[String; 0]>,
                fetch.unwrap(),
                || None,
            );
        }
    }

    fn load_still(
        &self,
        request: ArtworkFetch<'_>,
        download: &Download,
        cached_alternatives: Option<impl IntoIterator<Item = String>>,
        fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
        fallback: impl FnOnce() -> Option<DownloadResult>,
    ) -> DownloadResult {
        let ArtworkFetch {
            url,
            key,
            public,
            limit,
        } = request;
        if let Some(Ok(bytes)) = download.result.get() {
            return Ok(bytes.clone());
        }
        let result = download.result.get_or_init(|| {
            let directory = self.directory.as_deref().filter(|_| public);
            let read_directory = directory.filter(|directory| self.directory_exists(directory));
            if let Some(directory) = read_directory
                && self.writer.is_none()
            {
                let _ = self.disk.ensure_scanned(directory);
            }
            let prefer_cached = cached_alternatives.is_some();
            // A larger cached image saves a download only when the requested
            // size is absent. Avoid decoding a hero for every small row.
            if let Some(bytes) =
                read_directory.and_then(|directory| self.disk.read(directory, url, limit))
            {
                // Older caches wrote JPEG fallbacks under the WebP URL.
                let aliased = url.ends_with(".webp") && bytes.starts_with(&[0xff, 0xd8, 0xff]);
                if prefer_cached || !aliased {
                    download.aliased.store(aliased, Ordering::Relaxed);
                    return Ok(Arc::new(bytes));
                }
            }
            for candidate in cached_alternatives.into_iter().flatten() {
                let ready = self
                    .recent
                    .lock()
                    .unwrap()
                    .downloads
                    .get(&candidate)
                    .and_then(|entry| entry.download.result.get()?.as_ref().ok())
                    .cloned();
                if let Some(bytes) = ready.or_else(|| {
                    self.disk
                        .read(read_directory?, &candidate, limit)
                        .map(Arc::new)
                }) {
                    download.aliased.store(true, Ordering::Relaxed);
                    return Ok(bytes);
                }
            }
            let bytes = match fetch() {
                Err(error @ CoreError::NotFound(_)) => {
                    if let Some(result) = fallback() {
                        download.aliased.store(result.is_ok(), Ordering::Relaxed);
                        return result;
                    }
                    return Err(error);
                }
                result => result?,
            };
            let bytes = Arc::new(bytes);
            if let Some(directory) = directory
                && looks_like_image(&bytes)
            {
                if let Some(writer) = &self.writer {
                    let _ = writer.try_send((digest(url), bytes.clone()));
                } else {
                    let _ = self.disk.write(directory, digest(url), &bytes);
                }
            }
            Ok(bytes)
        });
        self.finish(key, download, result)
    }

    pub(super) fn load_motion(
        &self,
        url: &str,
        mut preview: Option<ArtworkVideoPreview<'_>>,
        fetch: impl FnOnce(ArtworkVideoPreview<'_>) -> CoreResult<Vec<u8>>,
    ) -> DownloadResult {
        let download = self.recent.lock().unwrap().touch(url);
        if let Some(Ok(bytes)) = download.result.get() {
            return Ok(bytes.clone());
        }

        let motion = download.motion.get_or_init(MotionProgress::default);
        let mut state = motion.state.lock().unwrap();
        loop {
            if let Some(result) = download.result.get() {
                return self.finish(url, &download, result);
            }
            match &*state {
                MotionState::Idle => {
                    *state = MotionState::Downloading;
                    drop(state);
                    let _leader = MotionLeader(motion);
                    let result = download.result.get_or_init(|| {
                        fetch(&mut |prefix| {
                            {
                                let mut state = motion.state.lock().unwrap();
                                // A follower can decode the first fragment while the body is open.
                                *state = MotionState::Prefix(Arc::from(prefix));
                                motion.changed.notify_all();
                            }
                            if let Some(callback) = preview.take() {
                                callback(prefix);
                            }
                        })
                        .map(Arc::new)
                    });
                    return self.finish(url, &download, result);
                }
                MotionState::Prefix(prefix) if preview.is_some() => {
                    let prefix = prefix.clone();
                    drop(state);
                    preview.take().unwrap()(&prefix);
                    state = motion.state.lock().unwrap();
                }
                _ => state = motion.changed.wait(state).unwrap(),
            }
        }
    }

    fn finish(&self, url: &str, download: &Download, result: &DownloadResult) -> DownloadResult {
        self.recent
            .lock()
            .unwrap()
            .complete(url, download, result.as_ref().ok());
        result.as_ref().cloned().map_err(|error| match error {
            CoreError::Network(message) => CoreError::Network(message.clone()),
            CoreError::NotFound(message) => CoreError::NotFound(message.clone()),
            CoreError::AuthRequired(message) => CoreError::AuthRequired(message.clone()),
            CoreError::Unavailable(feature) => CoreError::Unavailable(feature),
            error => CoreError::Network(error.to_string()),
        })
    }
}

impl DiskCache {
    fn read(&self, directory: &Path, url: &str, limit: u64) -> Option<Vec<u8>> {
        let digest = digest(url);
        let modified = match self.index.lock().unwrap().as_ref() {
            Some(index) => Some(index.files.get(&digest)?.0),
            None => None,
        };
        let path = file_path(directory, &digest);
        let mut file = match File::open(path) {
            Ok(file) => file,
            Err(error) => {
                if error.kind() == io::ErrorKind::NotFound
                    && let Some(index) = self.index.lock().unwrap().as_mut()
                {
                    index.remove(&digest);
                }
                return None;
            }
        };
        let bytes = read_image(&mut file, limit)?;
        let now = SystemTime::now();
        if let Some(modified) = modified
            && now
                .duration_since(modified)
                .is_ok_and(|age| age >= DISK_RENEWAL_INTERVAL)
            && let Some(index) = self.index.lock().unwrap().as_mut()
            && let Some(&(_, size)) = index.files.get(&digest)
        {
            // The age on disk carries recency into the next session.
            let _ = file.set_modified(now);
            index.insert(digest, now, size);
        }
        Some(bytes)
    }

    fn ensure_scanned(&self, directory: &Path) -> io::Result<()> {
        let _files = self.files.lock().unwrap();
        if self.index.lock().unwrap().is_none() {
            let index = DiskIndex::scan(directory)?;
            *self.index.lock().unwrap() = Some(index);
        }
        Ok(())
    }

    fn write(&self, directory: &Path, digest: Digest, bytes: &[u8]) -> io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let mut entry = tempfile::NamedTempFile::new_in(directory)?;
        entry.write_all(bytes)?;
        let modified = entry.as_file().metadata()?.modified()?;

        // Readers can open files during a write; only publish and eviction share this lock.
        let _files = self.files.lock().unwrap();
        entry.persist(file_path(directory, &digest))?;
        let tracked = self
            .index
            .lock()
            .unwrap()
            .as_mut()
            .filter(|index| index.writes_since_scan < DISK_RESCAN_INTERVAL - 1)
            .map(|index| {
                index.insert(digest, modified, bytes.len() as u64);
                index.writes_since_scan += 1;
            });
        if tracked.is_none() {
            // Adopt existing files and periodically pick up other instances' changes.
            let (index, status) = match DiskIndex::scan(directory) {
                Ok(index) => (Some(index), Ok(())),
                Err(error) => (None, Err(error)),
            };
            *self.index.lock().unwrap() = index;
            status?;
        }
        self.prune(directory)
    }

    fn prune(&self, directory: &Path) -> io::Result<()> {
        let evicted = match self.index.lock().unwrap().as_mut() {
            Some(index) => index.take_excess(),
            None => return Ok(()),
        };
        let mut status = Ok(());
        for digest in evicted {
            match std::fs::remove_file(file_path(directory, &digest)) {
                Err(error) if error.kind() != io::ErrorKind::NotFound => status = Err(error),
                _ => {}
            }
        }
        if status.is_err() {
            // Rescan on the next write so files that stayed behind are counted again.
            *self.index.lock().unwrap() = None;
        }
        status
    }
}

fn parse_hex_digest(name: &str) -> Option<Digest> {
    let bytes = name.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let hex_val = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        _ => None,
    };
    let mut out = [0u8; 32];
    for (slot, pair) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
        *slot = (hex_val(pair[0])? << 4) | hex_val(pair[1])?;
    }
    Some(out)
}

fn exact_artwork_key(url: &str) -> String {
    format!("artwork-exact:{url}")
}

impl RecentDownloads {
    fn touch_still<'a>(&mut self, url: &'a str) -> (Cow<'a, str>, Download) {
        if !self.downloads.contains_key(url) {
            let exact_key = exact_artwork_key(url);
            if self.downloads.contains_key(&exact_key) {
                let download = self.touch(&exact_key);
                return (Cow::Owned(exact_key), download);
            }
        }
        (Cow::Borrowed(url), self.touch(url))
    }

    fn touch(&mut self, url: &str) -> Download {
        if let Some(entry) = self.downloads.get(url) {
            if self.order.back().is_some_and(|key| key != url)
                && let Some(index) = self.order.iter().position(|key| key == url)
                && let Some(key) = self.order.remove(index)
            {
                self.order.push_back(key);
            }
            return entry.download.clone();
        }
        let key = url.to_owned();
        let entry = RecentDownload::default();
        let download = entry.download.clone();
        self.order.push_back(key.clone());
        self.downloads.insert(key, entry);
        download
    }

    fn complete(&mut self, url: &str, download: &Download, bytes: Option<&Arc<Vec<u8>>>) {
        let Some(entry) = self
            .downloads
            .get_mut(url)
            .filter(|entry| Arc::ptr_eq(&entry.download, download))
        else {
            return;
        };
        if let Some(bytes) = bytes {
            // Concurrent waiters may report the same completion.
            if entry.buffer.is_none() {
                // Cached renditions can share an Arc. Entries keep the pointer live.
                let id = Arc::as_ptr(bytes).addr();
                entry.buffer = Some(id);
                let buffer = self.buffers.entry(id).or_insert_with(|| {
                    let capacity = bytes.capacity();
                    self.bytes += capacity;
                    RecentBuffer {
                        capacity,
                        entries: 0,
                    }
                });
                buffer.entries += 1;
                self.prune();
            }
        } else {
            self.downloads.remove(url);
            self.order.retain(|key| key != url);
        }
    }

    fn prune(&mut self) {
        while self.downloads.len() > MAX_RECENT || self.bytes > MAX_RECENT_BYTES {
            // Keep entries being filled so concurrent callers keep joining the same fetch.
            let Some(index) = self
                .order
                .iter()
                .position(|key| self.downloads[key].buffer.is_some())
            else {
                break;
            };
            let key = self.order.remove(index).unwrap();
            let entry = self.downloads.remove(&key).unwrap();
            let id = entry.buffer.unwrap();
            let buffer = self.buffers.get_mut(&id).unwrap();
            buffer.entries -= 1;
            if buffer.entries == 0 {
                self.bytes -= buffer.capacity;
                self.buffers.remove(&id);
            }
        }
    }
}

fn digest(url: &str) -> Digest {
    Sha256::digest(url.as_bytes()).into()
}

fn file_path(directory: &Path, digest: &Digest) -> PathBuf {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut filename = [0; 64];
    for (pair, byte) in filename.as_chunks_mut::<2>().0.iter_mut().zip(digest) {
        pair[0] = HEX[(byte >> 4) as usize];
        pair[1] = HEX[(byte & 0x0f) as usize];
    }
    let mut path = PathBuf::with_capacity(directory.as_os_str().len() + filename.len() + 1);
    path.push(directory);
    path.push(std::str::from_utf8(&filename).expect("hex digest is ASCII"));
    path
}

fn looks_like_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

fn read_image(file: &mut File, limit: u64) -> Option<Vec<u8>> {
    let capacity = file
        .metadata()
        .ok()
        .filter(|metadata| metadata.len() <= limit)
        .and_then(|metadata| usize::try_from(metadata.len()).ok())
        .unwrap_or(0);
    let mut bytes = Vec::with_capacity(capacity);
    // Metadata only sizes the buffer. The reader still checks a file that grows.
    file.take(limit + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= limit && looks_like_image(&bytes)).then_some(bytes)
}

#[derive(Default)]
struct DiskIndex {
    by_age: BTreeSet<(SystemTime, Digest)>,
    files: HashMap<Digest, (SystemTime, u64)>,
    bytes: u64,
    writes_since_scan: usize,
}

impl DiskIndex {
    fn scan(directory: &Path) -> io::Result<Self> {
        let mut index = Self::default();
        for entry in std::fs::read_dir(directory)?.flatten() {
            let Some(digest) = entry.file_name().to_str().and_then(parse_hex_digest) else {
                continue;
            };
            if let Ok(metadata) = entry.metadata()
                && metadata.is_file()
                && let Ok(modified) = metadata.modified()
            {
                index.insert(digest, modified, metadata.len());
            }
        }
        Ok(index)
    }

    fn insert(&mut self, digest: Digest, modified: SystemTime, size: u64) {
        self.remove(&digest);
        self.files.insert(digest, (modified, size));
        self.by_age.insert((modified, digest));
        self.bytes += size;
    }

    fn remove(&mut self, digest: &Digest) {
        if let Some((modified, size)) = self.files.remove(digest) {
            self.by_age.remove(&(modified, *digest));
            self.bytes -= size;
        }
    }

    fn take_excess(&mut self) -> Vec<Digest> {
        let mut evicted = Vec::new();
        while self.files.len() > MAX_DISK_ENTRIES || self.bytes > MAX_DISK_BYTES {
            let Some(&(_, digest)) = self.by_age.first() else {
                break;
            };
            self.remove(&digest);
            evicted.push(digest);
        }
        evicted
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn completed_downloads_count_once_and_pending_downloads_survive_eviction() {
        let mut recent = RecentDownloads::default();
        let pending = recent.touch("pending");
        let large = recent.touch("large");
        let large_bytes = Arc::new(Vec::with_capacity(MAX_RECENT_BYTES));
        recent.complete("large", &large, Some(&large_bytes));
        recent.complete("large", &large, Some(&large_bytes));
        assert_eq!(recent.bytes, MAX_RECENT_BYTES);

        let alias = recent.touch("alias");
        recent.complete("alias", &alias, Some(&large_bytes));
        assert_eq!(recent.bytes, MAX_RECENT_BYTES);
        assert!(recent.downloads.contains_key("large"));

        let newest = recent.touch("newest");
        recent.complete("newest", &newest, Some(&Arc::new(vec![1])));
        assert_eq!(recent.bytes, 1);
        assert!(!recent.downloads.contains_key("large"));
        assert!(!recent.downloads.contains_key("alias"));
        assert!(Arc::ptr_eq(&recent.touch("pending"), &pending));

        recent.complete("pending", &pending, None);
        let retry = recent.touch("pending");
        recent.complete("pending", &pending, None);
        assert!(!Arc::ptr_eq(&retry, &pending));
        assert!(Arc::ptr_eq(&recent.touch("pending"), &retry));
    }

    #[test]
    fn ready_hits_preserve_recent_order_without_refetching() {
        let cache = ArtworkCache::default();
        let fetch = || Ok(vec![1, 2, 3]);
        for index in 0..MAX_RECENT {
            cache.load(&index.to_string(), false, 0, [], fetch).unwrap();
        }
        cache
            .load("0", false, 0, [], || panic!("already cached"))
            .unwrap();
        cache.load("new", false, 0, [], fetch).unwrap();

        let recent = cache.recent.lock().unwrap();
        assert_eq!(recent.downloads.len(), MAX_RECENT);
        assert!(recent.downloads.contains_key("0"));
        assert!(!recent.downloads.contains_key("1"));
    }

    #[test]
    fn exact_disk_hit_skips_larger_rendition_probes() {
        let directory = tempfile::tempdir().unwrap();
        let new_cache = || ArtworkCache {
            directory: Some(directory.path().to_owned()),
            ..Default::default()
        };
        let jpeg = vec![0xff, 0xd8, 0xff, 42];
        new_cache()
            .load("small", true, 1024, [], || Ok(jpeg.clone()))
            .unwrap();
        let alternatives = std::iter::once_with(|| panic!("should not probe larger sizes"));
        let result = new_cache()
            .load("small", true, 1024, alternatives, || panic!("disk hit"))
            .unwrap();
        assert_eq!(*result, jpeg);
    }

    #[test]
    fn reuses_a_larger_disk_rendition_in_a_new_session() {
        let directory = tempfile::tempdir().unwrap();
        let new_cache = || ArtworkCache {
            directory: Some(directory.path().to_owned()),
            ..Default::default()
        };
        let jpeg = vec![0xff, 0xd8, 0xff, 42];
        new_cache()
            .load("large", true, 1024, [], || Ok(jpeg.clone()))
            .unwrap();

        let result = new_cache()
            .load("small", true, 1024, ["large".into()], || {
                panic!("the larger rendition is on disk")
            })
            .unwrap();
        assert_eq!(*result, jpeg);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
    }

    #[test]
    fn exact_and_preferred_consumers_share_a_single_origin_flight() {
        use std::sync::{Barrier, atomic::AtomicUsize};

        let cache = ArtworkCache::default();
        let start = Barrier::new(2);
        let fetches = AtomicUsize::new(0);
        let fetch = || {
            fetches.fetch_add(1, Ordering::Relaxed);
            Ok(vec![0xff, 0xd8, 0xff, 42])
        };
        std::thread::scope(|scope| {
            let ui = scope.spawn(|| {
                start.wait();
                cache.load("cover.jpg", true, 1024, [], fetch).unwrap()
            });
            start.wait();
            let native = cache.load_exact("cover.jpg", true, 1024, fetch).unwrap();
            assert!(Arc::ptr_eq(&native, &ui.join().unwrap()));
        });
        let recent = cache.recent.lock().unwrap();
        assert_eq!(recent.downloads.len(), 1);
        assert_eq!(recent.bytes, 4);
        assert_eq!(fetches.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn exact_consumers_keep_alias_and_verified_origin_as_separate_entries() {
        let cache = ArtworkCache::default();
        let larger = cache
            .load_exact("larger.webp", true, 1024, || {
                Ok(b"RIFFdataWEBPlarger".to_vec())
            })
            .unwrap();
        let preferred = cache
            .load("cover.jpg", true, 1024, ["larger.webp".into()], || {
                panic!("the larger candidate should satisfy the UI")
            })
            .unwrap();
        assert!(Arc::ptr_eq(&larger, &preferred));
        let broken = cache.load_exact("cover.jpg", true, 1024, || {
            Err(CoreError::Network("offline".into()))
        });
        assert!(broken.is_err());
        let exact = cache
            .load_exact("cover.jpg", true, 1024, || Ok(vec![0xff, 0xd8, 0xff, 42]))
            .unwrap();
        let retry = cache
            .load_exact("cover.jpg", true, 1024, || panic!("exact bytes are cached"))
            .unwrap();
        assert!(Arc::ptr_eq(&exact, &retry));
        assert_eq!(*exact, [0xff, 0xd8, 0xff, 42]);
        let ui = cache
            .load("cover.jpg", true, 1024, [], || {
                panic!("the UI should keep its cached alias")
            })
            .unwrap();
        assert!(Arc::ptr_eq(&preferred, &ui));
    }

    #[test]
    fn a_pending_exact_flight_is_reused_after_eviction_of_its_alias() {
        let cache = ArtworkCache::default();
        cache
            .load_exact("larger.webp", true, 1024, || {
                Ok(b"RIFFdataWEBPlarger".to_vec())
            })
            .unwrap();
        cache
            .load("cover.jpg", true, 1024, ["larger.webp".into()], || {
                panic!("use alias")
            })
            .unwrap();
        let exact_key = exact_artwork_key("cover.jpg");
        let pending = cache.recent.lock().unwrap().touch(&exact_key);
        for index in 0..MAX_RECENT {
            cache
                .load(&format!("later{index}"), true, 0, [], || Ok(vec![0]))
                .unwrap();
        }
        let mut recent = cache.recent.lock().unwrap();
        assert!(!recent.downloads.contains_key("cover.jpg"));
        let (key, download) = recent.touch_still("cover.jpg");
        assert_eq!(key, exact_key);
        assert!(Arc::ptr_eq(&download, &pending));
    }

    #[test]
    fn exact_consumer_rejects_legacy_jpeg_at_webp_disk_key() {
        let directory = tempfile::tempdir().unwrap();
        let cache = ArtworkCache {
            directory: Some(directory.path().to_owned()),
            ..Default::default()
        };
        let legacy_jpeg = [0xff, 0xd8, 0xff, 42];
        let exact_webp = b"RIFFdataWEBPactual";
        let path = file_path(directory.path(), &digest("cover.webp"));
        std::fs::write(&path, legacy_jpeg).unwrap();
        let preferred = cache
            .load("cover.webp", true, 1024, [], || {
                panic!("legacy fallback is usable")
            })
            .unwrap();
        assert_eq!(*preferred, legacy_jpeg);
        let exact = cache
            .load_exact("cover.webp", true, 1024, || Ok(exact_webp.to_vec()))
            .unwrap();
        assert_eq!(&exact[..], exact_webp);
        assert_eq!(std::fs::read(path).unwrap(), exact_webp);
        assert_eq!(cache.recent.lock().unwrap().downloads.len(), 2);
    }

    #[test]
    fn cache_filenames_and_read_limits_match_existing_entries() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory
            .path()
            .join(format!("{:x}", Sha256::digest(b"cached")));
        assert_eq!(file_path(directory.path(), &digest("cached")), path);

        let jpeg = [0xff, 0xd8, 0xff, 42];
        std::fs::write(&path, jpeg).unwrap();
        let read = |limit| DiskCache::default().read(directory.path(), "cached", limit);
        assert_eq!(read(4).unwrap(), jpeg);
        assert!(read(3).is_none());
        std::fs::write(&path, [0xff, 0xd8]).unwrap();
        assert!(read(4).is_none());
    }

    #[test]
    fn sees_external_renditions_after_a_missing_cache_directory() {
        let root = tempfile::tempdir().unwrap();
        let directory = root.path().join("artwork");
        let new_cache = || ArtworkCache {
            directory: Some(directory.clone()),
            ..Default::default()
        };
        let cache = new_cache();
        let alternatives = || ["largest".into(), "large".into()];
        assert!(
            cache
                .load("small", true, 1024, alternatives(), || {
                    Err(CoreError::Network("offline".into()))
                })
                .is_err()
        );
        assert!(!directory.exists());

        let other = new_cache();
        for (url, payload) in [("largest", 1), ("large", 2)] {
            other
                .load(url, true, 1024, [], || Ok(vec![0xff, 0xd8, 0xff, payload]))
                .unwrap();
        }
        let bytes = cache
            .load("small", true, 1024, alternatives(), || {
                panic!("the largest rendition is on disk")
            })
            .unwrap();
        assert_eq!(*bytes, [0xff, 0xd8, 0xff, 1]);
    }

    #[test]
    fn adopts_existing_files_and_evicts_the_oldest_to_fit_both_limits() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let cache = ArtworkCache {
            directory: Some(root.to_owned()),
            ..Default::default()
        };
        let old = file_path(root, &digest("old"));
        let file = File::create(&old).unwrap();
        file.set_len(MAX_DISK_BYTES).unwrap();
        file.set_modified(SystemTime::UNIX_EPOCH).unwrap();
        for index in 0..MAX_DISK_ENTRIES {
            let file = File::create(root.join(format!("{index:064x}"))).unwrap();
            file.set_modified(SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1))
                .unwrap();
        }
        let unrelated = root.join("unrelated");
        File::create(&unrelated).unwrap();

        cache.disk.write(root, digest("new"), &[1, 2, 3]).unwrap();
        assert!(!old.exists());
        assert!(unrelated.exists());
        let index = cache.disk.index.lock().unwrap();
        let index = index.as_ref().unwrap();
        assert_eq!(index.files.len(), MAX_DISK_ENTRIES);
        assert_eq!(index.by_age.len(), MAX_DISK_ENTRIES);
        assert_eq!(index.bytes, 3);
        assert_eq!(
            std::fs::read_dir(root).unwrap().count(),
            MAX_DISK_ENTRIES + 1
        );
    }

    #[test]
    fn reading_artwork_keeps_it_ahead_of_unused_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let jpeg = [0xff, 0xd8, 0xff, 42];
        let day = |days| SystemTime::now() - DISK_RENEWAL_INTERVAL * days;
        for (url, age) in [("used", 3), ("unused", 2)] {
            let path = file_path(root, &digest(url));
            std::fs::write(&path, jpeg).unwrap();
            let file = File::options().write(true).open(&path).unwrap();
            file.set_modified(day(age)).unwrap();
        }
        let disk = DiskCache::default();
        disk.ensure_scanned(root).unwrap();
        assert_eq!(disk.read(root, "used", 4).unwrap(), jpeg);

        let oldest = |index: &DiskIndex| index.by_age.first().unwrap().1;
        assert_eq!(
            oldest(disk.index.lock().unwrap().as_ref().unwrap()),
            digest("unused")
        );
        #[cfg(unix)]
        assert_eq!(oldest(&DiskIndex::scan(root).unwrap()), digest("unused"));
    }

    #[test]
    fn a_file_removed_by_another_process_leaves_the_index() {
        let directory = tempfile::tempdir().unwrap();
        let (root, disk) = (directory.path(), DiskCache::default());
        disk.write(root, digest("cover"), &[0xff, 0xd8, 0xff, 42])
            .unwrap();
        std::fs::remove_file(file_path(root, &digest("cover"))).unwrap();
        assert!(disk.read(root, "cover", 4).is_none());
        let index = disk.index.lock().unwrap();
        let index = index.as_ref().unwrap();
        assert!(index.files.is_empty() && index.by_age.is_empty());
        assert_eq!(index.bytes, 0);
    }

    #[cfg(unix)]
    #[test]
    fn artwork_survives_partial_disk_writes() {
        const CHILD: &str = "CORTLAND_TEST_FILE_QUOTA";
        if std::env::var_os(CHILD).is_none() {
            // Limit only the child. Ignoring SIGXFSZ delivers a real write error.
            let result = std::process::Command::new("/bin/sh")
                .args(["-c", r#"trap '' XFSZ && ulimit -f 1 && exec "$@""#, "quota"])
                .arg(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "artwork_cache::tests::artwork_survives_partial_disk_writes",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .output()
                .unwrap();
            assert!(
                result.status.success(),
                "{}",
                String::from_utf8_lossy(&result.stderr)
            );
            assert!(String::from_utf8_lossy(&result.stdout).contains("quota checked"));
            return;
        }
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let cache = ArtworkCache {
            directory: Some(root.to_owned()),
            ..Default::default()
        };
        let old = file_path(root, &digest("old"));
        let small = [0xff, 0xd8, 0xff, 1];
        cache.disk.write(root, digest("old"), &small).unwrap();
        let mut image = vec![0; 8192];
        image[..4].copy_from_slice(&small);
        assert!(cache.disk.write(root, digest("old"), &image).is_err());
        assert_eq!(std::fs::read(&old).unwrap(), small);
        let loaded = cache
            .load("new", true, 8192, [], || Ok(image.clone()))
            .unwrap();
        assert_eq!(*loaded, image);
        assert!(!file_path(root, &digest("new")).exists());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
        assert_eq!(cache.disk.index.lock().unwrap().as_ref().unwrap().bytes, 4);
        let cached = cache
            .load("new", true, 8192, [], || panic!("already fetched"))
            .unwrap();
        assert_eq!(*cached, image);
        cache.disk.write(root, digest("next"), &small).unwrap();
        println!("quota checked");
    }

    #[test]
    fn concurrent_disk_writes_and_replacement_update_the_index() {
        let directory = tempfile::tempdir().unwrap();
        let (root, disk) = (directory.path(), DiskCache::default());
        std::thread::scope(|scope| {
            for index in 0..4 {
                let disk = &disk;
                let digest = digest(&index.to_string());
                scope.spawn(move || disk.write(root, digest, &[1, 2, 3]).unwrap());
            }
        });

        let replaced = file_path(root, &digest("0"));
        disk.write(root, digest("0"), &[4, 5]).unwrap();
        let index = disk.index.lock().unwrap();
        let index = index.as_ref().unwrap();
        assert_eq!(index.by_age.len(), 4);
        assert_eq!(index.bytes, 11);
        assert_eq!(index.writes_since_scan, 4);
        assert_eq!(std::fs::read(&replaced).unwrap(), [4, 5]);
    }

    #[test]
    fn concurrent_private_requests_share_one_fetch_without_persisting_the_image() {
        let directory = tempfile::tempdir().unwrap();
        let cache = ArtworkCache {
            directory: Some(directory.path().to_owned()),
            ..Default::default()
        };
        let fetches = std::sync::atomic::AtomicUsize::new(0);
        std::thread::scope(|scope| {
            let loads: Vec<_> = (0..4)
                .map(|_| {
                    scope.spawn(|| {
                        cache
                            .load("signed-original", false, 1024, [], || {
                                fetches.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                                Ok(vec![0xff, 0xd8, 0xff, 42])
                            })
                            .unwrap()
                    })
                })
                .collect();
            let mut loads = loads.into_iter();
            let bytes = loads.next().unwrap().join().unwrap();
            assert_eq!(*bytes, [0xff, 0xd8, 0xff, 42]);
            assert!(loads.all(|load| Arc::ptr_eq(&bytes, &load.join().unwrap())));
        });
        assert_eq!(fetches.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
