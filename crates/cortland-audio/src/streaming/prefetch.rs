//! Opening media for nearby tracks, and the last few tracks played.

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicU8, Ordering},
    },
    time::{Duration, Instant},
};

use super::{
    PreparedStream,
    source::{Abort, MasterPlaylist, RenditionChoice},
};

pub(super) const MAX_CONCURRENT_PREFETCHES: usize = 3;
const MAX_PREFETCHED_TRACKS: usize = 10;
// Enough for the last track in full. Older ones keep their opening segment,
// which is all a replay needs before lookahead fetches the rest.
const MAX_RETAINED_BYTES: usize = super::segments::MAX_TRACK_SEGMENT_CACHE_BYTES;
// How long a skip watches a prefetch before racing it with its own requests.
const PATIENCE: Duration = Duration::from_millis(25);
// Racing a download that has already started would only split the bandwidth.
const MEDIA_PATIENCE: Duration = Duration::from_millis(200);

#[derive(Clone)]
pub(super) struct PrefetchedTrack {
    pub(super) id: String,
    pub(super) master: Arc<MasterPlaylist>,
    pub(super) media: Arc<PreparedStream>,
}

#[derive(Default)]
pub(super) struct PrefetchCache {
    pub(super) entries: VecDeque<PrefetchedTrack>,
    pub(super) in_flight: HashMap<String, (RenditionChoice, Arc<PrefetchFlight>)>,
}

impl PrefetchCache {
    pub(super) fn keep(&mut self, entry: PrefetchedTrack) {
        self.entries.retain(|existing| existing.id != entry.id);
        if self.entries.len() >= MAX_PREFETCHED_TRACKS {
            self.entries.pop_front();
        }
        self.entries.push_back(entry);
        let mut budget = MAX_RETAINED_BYTES;
        for (age, entry) in self.entries.iter().rev().enumerate() {
            let bytes = entry.media.segments.cached_bytes();
            if bytes > budget {
                entry.media.segments.keep_opening();
            }
            budget = budget.saturating_sub(bytes);
            if age > 0 {
                entry.media.release_decoder();
            }
        }
    }
}

#[derive(Default)]
struct Progress {
    steps: u32,
    first_key: Option<(String, Arc<str>)>,
    done: bool,
    track: Option<PrefetchedTrack>,
}

// Who downloads the opening media. Only the first claim proceeds.
const UNCLAIMED: u8 = 0;
const PREFETCH: u8 = 1;
const FOREGROUND: u8 = 2;

/// A prefetch in progress. A skip to its track takes the result, or overtakes it.
#[derive(Default)]
pub(super) struct PrefetchFlight {
    progress: Mutex<Progress>,
    changed: Condvar,
    media: AtomicU8,
}

impl PrefetchFlight {
    fn update(&self, change: impl FnOnce(&mut Progress)) {
        if let Ok(mut progress) = self.progress.lock() {
            change(&mut progress);
            progress.steps = progress.steps.wrapping_add(1);
        }
        self.changed.notify_all();
    }

    fn claim(&self, owner: u8) -> bool {
        self.media
            .compare_exchange(UNCLAIMED, owner, Ordering::Relaxed, Ordering::Relaxed)
            .is_ok()
    }

    pub(super) fn step(&self) {
        self.update(|_| {});
    }

    /// Start the prefetch's own media, unless a skip is already ahead of it.
    pub(super) fn start_media(&self, song_id: &str, key: Option<&str>) -> bool {
        let first = self.claim(PREFETCH);
        if first {
            self.update(|progress| {
                progress.first_key = key.map(|key| (song_id.into(), key.into()));
            });
        }
        first
    }

    /// Start a skip's media, unless the prefetch is already downloading it.
    pub(super) fn overtake(&self) -> bool {
        self.claim(FOREGROUND)
    }

    /// Stop the prefetch wherever it is.
    pub(super) fn abandon(&self) {
        self.media.store(FOREGROUND, Ordering::Relaxed);
    }

    pub(super) fn loading_media(&self) -> bool {
        self.media.load(Ordering::Relaxed) == PREFETCH
    }

    pub(super) fn finish(&self, track: Option<PrefetchedTrack>) {
        self.update(|progress| {
            progress.done = true;
            progress.track = track;
        });
    }

    /// Wait while the prefetch keeps moving. A stalled one cannot hold a skip
    /// through its HTTP timeouts. `on_key` runs once the first key is known.
    pub(super) fn join(
        &self,
        cancelled: &AtomicBool,
        mut on_key: impl FnMut(&str, &str),
    ) -> Option<PrefetchedTrack> {
        let mut progress = self.progress.lock().ok()?;
        let mut seen = progress.steps;
        let mut moved = Instant::now();
        loop {
            if progress.done || cancelled.load(Ordering::Relaxed) {
                return progress.track.clone();
            }
            if let Some((song_id, key)) = progress.first_key.take() {
                on_key(&song_id, &key);
            }
            if progress.steps != seen {
                seen = progress.steps;
                moved = Instant::now();
            }
            let patience = if self.loading_media() {
                MEDIA_PATIENCE
            } else {
                PATIENCE
            };
            let left = patience.checked_sub(moved.elapsed())?;
            (progress, _) = self
                .changed
                .wait_timeout(progress, left.min(PATIENCE))
                .ok()?;
        }
    }
}

impl Abort for PrefetchFlight {
    fn aborted(&self) -> bool {
        self.media.load(Ordering::Relaxed) == FOREGROUND
    }

    fn received(&self) {
        self.step();
    }
}

/// Aborts a skip's playlist request once the prefetch it races has moved on.
pub(super) struct PlaylistRace(pub(super) Option<Arc<PrefetchFlight>>);

impl Abort for PlaylistRace {
    fn aborted(&self) -> bool {
        self.0.as_ref().is_some_and(|flight| flight.loading_media())
    }
}
