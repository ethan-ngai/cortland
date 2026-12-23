use cortland_core::CoreResult;
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};

const MAX_ENTRIES: usize = 512;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;

pub(crate) const CATALOG_TTL: Duration = Duration::from_secs(300);
pub(crate) const USER_TTL: Duration = Duration::from_secs(60);

#[derive(Clone, Eq, PartialEq, Hash)]
struct CacheKey {
    url: String,
    user: Option<[u8; 32]>,
}

impl CacheKey {
    fn new(url: &str, user_token: Option<&str>) -> Self {
        let user = user_token.map(|token| Sha256::digest(token.as_bytes()).into());
        Self {
            url: url.to_owned(),
            user,
        }
    }

    fn is_user_scoped(&self) -> bool {
        self.user.is_some()
    }
}

struct CacheEntry {
    body: Arc<Vec<u8>>,
    expires_at: Instant,
}

#[derive(Default)]
struct CacheStore {
    entries: HashMap<CacheKey, CacheEntry>,
    order: VecDeque<CacheKey>,
    bytes: usize,
    inflight: HashMap<CacheKey, Flight>,
    generation: u64,
}

impl CacheStore {
    fn get(&mut self, key: &CacheKey, now: Instant) -> Option<Arc<Vec<u8>>> {
        let entry = self.entries.get(key)?;
        if now < entry.expires_at {
            return Some(entry.body.clone());
        }
        self.remove(key);
        None
    }

    fn remove(&mut self, key: &CacheKey) {
        if let Some(entry) = self.entries.remove(key) {
            self.bytes -= entry.body.len();
            self.order.retain(|k| k != key);
        }
    }

    fn insert(&mut self, key: CacheKey, body: Arc<Vec<u8>>, expires_at: Instant) {
        if body.len() > MAX_ENTRY_BYTES {
            return;
        }
        self.remove(&key);
        self.bytes = self.bytes.saturating_add(body.len());
        self.entries
            .insert(key.clone(), CacheEntry { body, expires_at });
        self.order.push_back(key);
        self.evict();
    }

    fn invalidate_user(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.inflight.retain(|key, _| !key.is_user_scoped());
        let mut removed_bytes = 0usize;
        self.entries.retain(|key, entry| {
            if key.is_user_scoped() {
                removed_bytes = removed_bytes.saturating_add(entry.body.len());
                false
            } else {
                true
            }
        });
        self.bytes = self.bytes.saturating_sub(removed_bytes);
        self.order.retain(|key| self.entries.contains_key(key));
    }

    fn evict(&mut self) {
        while self.entries.len() > MAX_ENTRIES || self.bytes > MAX_BYTES {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some(removed) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(removed.body.len());
            }
        }
    }
}

type Flight = Arc<OnceLock<CoreResult<Arc<Vec<u8>>>>>;

#[derive(Default)]
pub(crate) struct ResponseCache {
    store: Mutex<CacheStore>,
}

impl ResponseCache {
    // Cancellable requests cannot share a flight. Carry the generation through
    // the read so a refresh also invalidates outstanding search and list pages.
    pub(crate) fn lookup(&self, url: &str, token: Option<&str>) -> (Option<Arc<Vec<u8>>>, u64) {
        let key = CacheKey::new(url, token);
        let mut store = self.store.lock().unwrap();
        (store.get(&key, Instant::now()), store.generation)
    }

    pub(crate) fn put(
        &self,
        url: &str,
        token: Option<&str>,
        generation: u64,
        ttl: Duration,
        body: Arc<Vec<u8>>,
    ) {
        let key = CacheKey::new(url, token);
        let mut store = self.store.lock().unwrap();
        if !ttl.is_zero() && (!key.is_user_scoped() || generation == store.generation) {
            store.insert(key, body, Instant::now() + ttl);
        }
    }

    pub(crate) fn remove(&self, url: &str, token: Option<&str>) {
        let key = CacheKey::new(url, token);
        self.store.lock().unwrap().remove(&key);
    }

    pub(crate) fn discard(&self, url: &str, token: Option<&str>, body: &Arc<Vec<u8>>) {
        let key = CacheKey::new(url, token);
        let mut store = self.store.lock().unwrap();
        if store
            .entries
            .get(&key)
            .is_some_and(|entry| Arc::ptr_eq(body, &entry.body))
        {
            store.remove(&key);
        }
    }

    pub(crate) fn get_or_fetch(
        &self,
        url: &str,
        user_token: Option<&str>,
        ttl: Duration,
        fetch: impl FnOnce() -> CoreResult<Vec<u8>>,
    ) -> CoreResult<Arc<Vec<u8>>> {
        let key = CacheKey::new(url, user_token);
        let flight = {
            let mut store = self.store.lock().unwrap();
            if let Some(body) = store.get(&key, Instant::now()) {
                return Ok(body);
            }
            store.inflight.entry(key.clone()).or_default().clone()
        };
        // Never hold the store during I/O. Invalidation detaches old flights,
        // so neither their results nor their cleanup can affect a new request.
        let result = flight.get_or_init(|| fetch().map(Arc::new));
        let mut store = self.store.lock().unwrap();
        if store
            .inflight
            .get(&key)
            .is_some_and(|current| Arc::ptr_eq(current, &flight))
        {
            store.inflight.remove(&key);
            if let Ok(body) = result
                && !ttl.is_zero()
            {
                store.insert(key, body.clone(), Instant::now() + ttl);
            }
        }
        result.clone()
    }

    pub(crate) fn invalidate_user(&self) {
        self.store.lock().unwrap().invalidate_user();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{
        Barrier,
        atomic::{AtomicUsize, Ordering},
    };

    #[test]
    fn caches_responses_and_deduplicates_concurrent_fetches() {
        let cache = ResponseCache::default();
        let calls = AtomicUsize::new(0);
        let barrier = Barrier::new(4);
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for _ in 0..4 {
                handles.push(scope.spawn(|| {
                    barrier.wait();
                    cache
                        .get_or_fetch(
                            "https://api.music.apple.com/v1/catalog/us/albums/1",
                            None,
                            Duration::from_secs(60),
                            || {
                                calls.fetch_add(1, Ordering::SeqCst);
                                std::thread::sleep(Duration::from_millis(20));
                                Ok(b"{\"data\":[]}".to_vec())
                            },
                        )
                        .unwrap()
                }));
            }
            for handle in handles {
                assert_eq!(handle.join().unwrap().as_slice(), b"{\"data\":[]}");
            }
        });
        assert_eq!(calls.load(Ordering::SeqCst), 1);

        let cached = cache
            .get_or_fetch(
                "https://api.music.apple.com/v1/catalog/us/albums/1",
                None,
                Duration::from_secs(60),
                || {
                    calls.fetch_add(1, Ordering::SeqCst);
                    Ok(b"refetched".to_vec())
                },
            )
            .unwrap();
        assert_eq!(cached.as_slice(), b"{\"data\":[]}");
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    #[test]
    fn refresh_detaches_old_flights_and_cancellable_reads() {
        let cache = ResponseCache::default();
        let token = Some("account");
        let (_, generation) = cache.lookup("list", token);
        cache
            .get_or_fetch("list", token, USER_TTL, || {
                cache.invalidate_user();
                cache.get_or_fetch("list", token, USER_TTL, || Ok(vec![2]))?;
                Ok(vec![1])
            })
            .unwrap();
        cache.put("list", token, generation, USER_TTL, Arc::new(vec![3]));
        assert_eq!(cache.lookup("list", token).0.unwrap().as_slice(), &[2]);
        assert!(cache.lookup("list", Some("other")).0.is_none());
    }

    #[test]
    fn replacement_and_expiry_keep_fifo_bounded() {
        let cache = ResponseCache::default();
        for _ in 0..1000 {
            cache.put("page", None, 0, CATALOG_TTL, Arc::new(vec![1]));
        }
        let mut store = cache.store.lock().unwrap();
        assert_eq!(store.order.len(), 1);
        assert!(
            store
                .get(&CacheKey::new("page", None), Instant::now() + CATALOG_TTL)
                .is_none()
        );
        assert!(store.order.is_empty());
        assert_eq!(store.bytes, 0);
    }

    #[test]
    fn invalidation_preserves_public_entries() {
        let cache = ResponseCache::default();
        cache.put("page", None, 0, CATALOG_TTL, Arc::new(vec![1]));
        cache.put("page", Some("account"), 0, USER_TTL, Arc::new(vec![2]));
        cache.invalidate_user();
        assert!(cache.lookup("page", None).0.is_some());
        assert!(cache.lookup("page", Some("account")).0.is_none());
    }
}
