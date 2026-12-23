use cortland_core::{CoreError, CoreResult, traits::ArtworkVideoPreview};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::{BTreeMap, HashMap, HashSet, VecDeque},
    fs::File,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex, OnceLock, RwLock,
        atomic::{AtomicBool, Ordering},
    },
    time::SystemTime,
};

const MAX_RECENT: usize = 256;
const MAX_RECENT_BYTES: usize = 128 * 1024 * 1024;
const MAX_DISK_ENTRIES: usize = 2048;
const MAX_DISK_BYTES: u64 = 256 * 1024 * 1024;
const DISK_RESCAN_INTERVAL: usize = 256;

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
    disk: Arc<Mutex<Option<DiskIndex>>>,
    known_files: Arc<RwLock<Option<HashSet<[u8; 32]>>>>,
    disk_directory_seen: AtomicBool,
    writer: Option<std::sync::mpsc::SyncSender<(PathBuf, Arc<Vec<u8>>)>>,
}

impl ArtworkCache {
    pub(super) fn enable_async_writes(&mut self) {
        if self.writer.is_some() {
            return;
        }
        let (tx, rx) = std::sync::mpsc::sync_channel::<(PathBuf, Arc<Vec<u8>>)>(256);
        let disk = self.disk.clone();
        let known_files = self.known_files.clone();
        let _ = std::thread::Builder::new()
            .name("cortland-artwork-disk".into())
            .spawn(move || {
                while let Ok((path, bytes)) = rx.recv() {
                    let _ = write_image_to_disk(&disk, &known_files, &path, &bytes);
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
        self.disk_contains(directory, url)
    }

    fn ensure_known_files(&self, directory: &Path) -> bool {
        if self.known_files.read().unwrap().is_some() {
            return true;
        }
        let mut known = self.known_files.write().unwrap();
        if known.is_some() {
            return true;
        }
        let Ok(entries) = std::fs::read_dir(directory) else {
            return false;
        };
        let mut set = HashSet::new();
        for entry in entries.flatten() {
            if let Some(digest) = parse_hex_digest(entry.file_name().to_str()) {
                set.insert(digest);
            }
        }
        *known = Some(set);
        true
    }

    fn disk_contains(&self, directory: &Path, url: &str) -> bool {
        if !self.disk_directory_seen.load(Ordering::Relaxed) {
            match directory.try_exists() {
                Ok(true) => self.disk_directory_seen.store(true, Ordering::Relaxed),
                Ok(false) => return false,
                Err(_) => return true,
            }
        }
        if !self.ensure_known_files(directory) {
            return true;
        }
        let digest: [u8; 32] = Sha256::digest(url.as_bytes()).into();
        self.known_files
            .read()
            .unwrap()
            .as_ref()
            .is_none_or(|set| set.contains(&digest))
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
            let read_directory = directory.filter(|directory| {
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
            });
            let prefer_cached = cached_alternatives.is_some();
            // A larger cached image saves a download only when the requested
            // size is absent. Avoid decoding a hero for every small row.
            let file = read_directory.map(|directory| cache_path(directory, url));
            if let Some(bytes) = read_directory
                .filter(|directory| self.disk_contains(directory, url))
                .and(file.as_deref())
                .and_then(|path| read_image(path, limit))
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
                    let directory = read_directory?;
                    if !self.disk_contains(directory, &candidate) {
                        return None;
                    }
                    read_image(&cache_path(directory, &candidate), limit).map(Arc::new)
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
                let file = file.unwrap_or_else(|| cache_path(directory, url));
                if let Some(writer) = &self.writer {
                    let _ = writer.try_send((file, bytes.clone()));
                } else {
                    let _ = self.write_image(&file, &bytes);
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

    fn write_image(&self, path: &Path, bytes: &[u8]) -> io::Result<()> {
        write_image_to_disk(&self.disk, &self.known_files, path, bytes)
    }
}

fn write_image_to_disk(
    disk: &Mutex<Option<DiskIndex>>,
    known_files: &RwLock<Option<HashSet<[u8; 32]>>>,
    path: &Path,
    bytes: &[u8],
) -> io::Result<()> {
    let directory = path.parent().expect("artwork cache path has a directory");
    std::fs::create_dir_all(directory)?;
    let mut entry = tempfile::NamedTempFile::new_in(directory)?;
    entry.write_all(bytes)?;
    let modified = entry.as_file().metadata()?.modified()?;

    // Readers can open files during a write; only publish and eviction share this lock.
    let mut disk = disk.lock().unwrap();
    entry.persist(path)?;
    if let Some(index) = disk.as_mut()
        && index.writes_since_scan < DISK_RESCAN_INTERVAL - 1
    {
        index.insert(path.to_owned(), modified, bytes.len() as u64);
        index.writes_since_scan += 1;
    } else {
        // Adopt existing files and periodically pick up other instances' changes.
        *disk = None;
        *disk = Some(DiskIndex::scan(directory)?);
    }

    let result = disk.as_mut().unwrap().prune();
    if result.is_err() {
        *disk = None;
        *known_files.write().unwrap() = None;
    } else if let Some(known) = known_files.write().unwrap().as_mut()
        && let Some(digest) = parse_hex_digest(path.file_name().and_then(|n| n.to_str()))
    {
        known.insert(digest);
    }
    result
}

fn parse_hex_digest(name: Option<&str>) -> Option<[u8; 32]> {
    let bytes = name?.as_bytes();
    if bytes.len() != 64 {
        return None;
    }
    let hex_val = |b: u8| match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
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

fn cache_path(directory: &Path, url: &str) -> PathBuf {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let digest = Sha256::digest(url.as_bytes());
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

fn read_image(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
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
    by_age: BTreeMap<(SystemTime, PathBuf), u64>,
    modified_by_path: HashMap<PathBuf, SystemTime>,
    bytes: u64,
    writes_since_scan: usize,
}

impl DiskIndex {
    fn scan(directory: &Path) -> io::Result<Self> {
        let mut index = Self::default();
        for entry in std::fs::read_dir(directory)?.flatten() {
            let name = entry.file_name();
            let Some(name) = name.to_str() else { continue };
            if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                continue;
            }
            if let Ok(metadata) = entry.metadata()
                && metadata.is_file()
                && let Ok(modified) = metadata.modified()
            {
                index.insert(entry.path(), modified, metadata.len());
            }
        }
        Ok(index)
    }

    fn insert(&mut self, path: PathBuf, modified: SystemTime, size: u64) {
        if let Some(previous) = self.modified_by_path.insert(path.clone(), modified) {
            self.bytes -= self.by_age.remove(&(previous, path.clone())).unwrap();
        }
        self.by_age.insert((modified, path), size);
        self.bytes += size;
    }

    fn prune(&mut self) -> io::Result<()> {
        let mut blocked = Vec::new();
        let mut status = Ok(());
        while self.by_age.len() + blocked.len() > MAX_DISK_ENTRIES || self.bytes > MAX_DISK_BYTES {
            let Some(((modified, path), size)) = self.by_age.pop_first() else {
                break;
            };
            match std::fs::remove_file(&path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(error) => {
                    blocked.push(((modified, path), size));
                    status = Err(error);
                    continue;
                }
            }
            self.modified_by_path.remove(&path);
            self.bytes -= size;
        }
        self.by_age.extend(blocked);
        status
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
        let path = cache_path(directory.path(), "cover.webp");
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
        assert_eq!(cache_path(directory.path(), "cached"), path);

        let jpeg = [0xff, 0xd8, 0xff, 42];
        std::fs::write(&path, jpeg).unwrap();
        assert_eq!(read_image(&path, 4).unwrap(), jpeg);
        assert!(read_image(&path, 3).is_none());
        std::fs::write(&path, [0xff, 0xd8]).unwrap();
        assert!(read_image(&path, 4).is_none());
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
        let old = cache_path(root, "old");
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

        let newest = cache_path(root, "new");
        cache.write_image(&newest, &[1, 2, 3]).unwrap();
        assert!(!old.exists());
        assert!(unrelated.exists());
        let disk = cache.disk.lock().unwrap();
        let index = disk.as_ref().unwrap();
        assert_eq!(index.by_age.len(), MAX_DISK_ENTRIES);
        assert_eq!(index.bytes, 3);
        assert_eq!(
            std::fs::read_dir(root).unwrap().count(),
            MAX_DISK_ENTRIES + 1
        );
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
        let old = cache_path(root, "old");
        let small = [0xff, 0xd8, 0xff, 1];
        cache.write_image(&old, &small).unwrap();
        let mut image = vec![0; 8192];
        image[..4].copy_from_slice(&small);
        assert!(cache.write_image(&old, &image).is_err());
        assert_eq!(std::fs::read(&old).unwrap(), small);
        let loaded = cache
            .load("new", true, 8192, [], || Ok(image.clone()))
            .unwrap();
        assert_eq!(*loaded, image);
        assert!(!cache_path(root, "new").exists());
        assert_eq!(std::fs::read_dir(root).unwrap().count(), 1);
        assert_eq!(cache.disk.lock().unwrap().as_ref().unwrap().bytes, 4);
        let cached = cache
            .load("new", true, 8192, [], || panic!("already fetched"))
            .unwrap();
        assert_eq!(*cached, image);
        cache
            .write_image(&cache_path(root, "next"), &small)
            .unwrap();
        println!("quota checked");
    }

    #[test]
    fn concurrent_disk_writes_and_replacement_update_the_index() {
        let directory = tempfile::tempdir().unwrap();
        let cache = ArtworkCache::default();
        std::thread::scope(|scope| {
            for index in 0..4 {
                let path = cache_path(directory.path(), &index.to_string());
                let cache = &cache;
                scope.spawn(move || cache.write_image(&path, &[1, 2, 3]).unwrap());
            }
        });

        let replaced = cache_path(directory.path(), "0");
        cache.write_image(&replaced, &[4, 5]).unwrap();
        let disk = cache.disk.lock().unwrap();
        let index = disk.as_ref().unwrap();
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
