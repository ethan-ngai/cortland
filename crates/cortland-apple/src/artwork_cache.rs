use cortland_core::{CoreError, CoreResult};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    fs::File,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};

const MAX_RECENT: usize = 32;
const MAX_RECENT_BYTES: usize = 32 * 1024 * 1024;
const MAX_DISK_ENTRIES: usize = 512;
const MAX_DISK_BYTES: u64 = 64 * 1024 * 1024;

type Download = Arc<OnceLock<CoreResult<Arc<Vec<u8>>>>>;

#[derive(Default)]
pub(super) struct ArtworkCache {
    pub directory: Option<PathBuf>,
    recent: Mutex<RecentDownloads>,
}

#[derive(Default)]
struct RecentDownloads {
    downloads: HashMap<String, Download>,
    order: VecDeque<String>,
}

impl ArtworkCache {
    pub(super) fn load(
        &self,
        url: &str,
        public: bool,
        limit: u64,
        cached_alternatives: impl IntoIterator<Item = String>,
        fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
    ) -> CoreResult<Vec<u8>> {
        let download = {
            let mut recent = self.recent.lock().unwrap();
            recent.order.retain(|key| key != url);
            recent.order.push_back(url.to_owned());
            recent.downloads.entry(url.to_owned()).or_default().clone()
        };
        let result = download.get_or_init(|| {
            let directory = self.directory.as_deref().filter(|_| public);
            for candidate in cached_alternatives {
                let ready = self
                    .recent
                    .lock()
                    .unwrap()
                    .downloads
                    .get(&candidate)
                    .and_then(|entry| entry.get()?.as_ref().ok())
                    .cloned();
                if let Some(bytes) = ready.or_else(|| {
                    let directory = directory?;
                    read_image(&cache_path(directory, &candidate), limit).map(Arc::new)
                }) {
                    return Ok(bytes);
                }
            }
            let file = directory.map(|directory| cache_path(directory, url));
            if let Some(bytes) = file.as_deref().and_then(|path| read_image(path, limit)) {
                return Ok(Arc::new(bytes));
            }
            let bytes = fetch()?;
            if let Some(path) = file.as_deref()
                && looks_like_image(&bytes)
            {
                write_image(path, &bytes);
            }
            Ok(Arc::new(bytes))
        });
        let mut recent = self.recent.lock().unwrap();
        if result.is_err()
            && recent
                .downloads
                .get(url)
                .is_some_and(|current| Arc::ptr_eq(current, &download))
        {
            recent.downloads.remove(url);
            recent.order.retain(|key| key != url);
        }
        recent.prune();
        result
            .as_ref()
            .map(|bytes| bytes.as_ref().clone())
            .map_err(|error| match error {
                CoreError::Network(message) => CoreError::Network(message.clone()),
                CoreError::NotFound(message) => CoreError::NotFound(message.clone()),
                CoreError::AuthRequired(message) => CoreError::AuthRequired(message.clone()),
                error => CoreError::Network(error.to_string()),
            })
    }
}

impl RecentDownloads {
    fn prune(&mut self) {
        let mut bytes: usize = self
            .downloads
            .values()
            .filter_map(|entry| entry.get()?.as_ref().ok().map(|bytes| bytes.len()))
            .sum();
        while self.downloads.len() > MAX_RECENT || bytes > MAX_RECENT_BYTES {
            // Keep entries being filled so concurrent callers keep joining the same fetch.
            let Some(index) = self
                .order
                .iter()
                .position(|key| self.downloads[key].get().is_some())
            else {
                break;
            };
            let key = self.order.remove(index).unwrap();
            let entry = self.downloads.remove(&key).unwrap();
            bytes -= entry
                .get()
                .and_then(|result| result.as_ref().ok())
                .map_or(0, |bytes| bytes.len());
        }
    }
}

fn cache_path(directory: &Path, url: &str) -> PathBuf {
    let digest = Sha256::digest(url.as_bytes());
    directory.join(format!("{digest:x}"))
}

fn looks_like_image(bytes: &[u8]) -> bool {
    bytes.starts_with(&[0xff, 0xd8, 0xff])
        || bytes.starts_with(b"\x89PNG\r\n\x1a\n")
        || (bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP"))
}

fn read_image(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)
        .ok()?
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= limit && looks_like_image(&bytes)).then_some(bytes)
}

fn write_image(path: &Path, bytes: &[u8]) {
    let Some(directory) = path.parent() else {
        return;
    };
    let written = (|| -> std::io::Result<()> {
        std::fs::create_dir_all(directory)?;
        let mut entry = tempfile::NamedTempFile::new_in(directory)?;
        entry.write_all(bytes)?;
        entry.persist(path)?;
        Ok(())
    })();
    if written.is_ok() {
        prune_disk(directory);
    }
}

fn prune_disk(directory: &Path) {
    let Ok(entries) = std::fs::read_dir(directory) else {
        return;
    };
    let mut files: Vec<_> = entries
        .filter_map(|entry| {
            let entry = entry.ok()?;
            let name = entry.file_name();
            let name = name.to_str()?;
            if name.len() != 64 || !name.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                return None;
            }
            let metadata = entry.metadata().ok()?;
            Some((metadata.modified().ok()?, metadata.len(), entry.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|(_, size, _)| size).sum();
    let mut remaining = files.len();
    if remaining <= MAX_DISK_ENTRIES && total <= MAX_DISK_BYTES {
        return;
    }
    files.sort_unstable_by_key(|(modified, _, _)| *modified);
    for (_, size, path) in files {
        if remaining <= MAX_DISK_ENTRIES && total <= MAX_DISK_BYTES {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            remaining -= 1;
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
        assert_eq!(result, jpeg);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 1);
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
            for load in loads {
                assert_eq!(load.join().unwrap(), [0xff, 0xd8, 0xff, 42]);
            }
        });
        assert_eq!(fetches.load(std::sync::atomic::Ordering::Relaxed), 1);
        assert_eq!(std::fs::read_dir(directory.path()).unwrap().count(), 0);
    }
}
