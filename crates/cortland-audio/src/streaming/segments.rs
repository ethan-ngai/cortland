//! Original CDN bytes for one track, with a single download per segment.

use std::{
    collections::BTreeMap,
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

use cortland_core::{CoreError, CoreResult};

use super::{
    source::{Abort, Sink, abortable},
    stopped,
};

pub(super) const MAX_CACHED_SEGMENTS: usize = 48;
pub(super) const MAX_CACHED_SEGMENT_BYTES: usize = 12 * 1024 * 1024;
pub(super) const MAX_TRACK_SEGMENT_CACHE_BYTES: usize = 24 * 1024 * 1024;
// Kept behind the playhead for short seeks back. The rest of the budget holds
// the segments that a restart or a repeat needs first.
const REPLAY_WINDOW_BYTES: usize = MAX_TRACK_SEGMENT_CACHE_BYTES / 4;
const REPLAY_WINDOW_SEGMENTS: usize = MAX_CACHED_SEGMENTS / 4;
// A seek closes the old reader before its replacement asks for bytes. Keep the
// download going long enough for the replacement to take it over.
const TAKEOVER: Duration = Duration::from_millis(25);
// A new reader replaces a download that has been silent for this long.
const STALLED: Duration = Duration::from_millis(400);
const CANCEL_CHECK: Duration = Duration::from_millis(50);
// A reader of an unfinished segment holds the track's decoder, which a seek needs.
const ARRIVAL_CANCEL_CHECK: Duration = Duration::from_millis(10);
// Bytes that must arrive before their rate predicts the rest of the segment.
const RATE_SAMPLE_BYTES: usize = 64 * 1024;
// Audio that must arrive first, to cover a pause in the download.
const MIN_START_SECONDS: f64 = 1.0;
// Start early only on a link this much faster than the audio's bit rate.
const RATE_MARGIN: f64 = 3.0;

pub(super) type SegmentBytes = Arc<Vec<u8>>;

#[derive(Default)]
pub(super) struct RecentSegments {
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    entries: BTreeMap<usize, SegmentBytes>,
    flights: Vec<(usize, Arc<Flight>)>,
}

/// One download and every reader waiting for it.
pub(super) struct Flight {
    interest: Mutex<Interest>,
    finished: Condvar,
    aborted: AtomicBool,
}

struct Interest {
    readers: Vec<Arc<AtomicBool>>,
    unwanted_since: Option<Instant>,
    progress: Instant,
    size: Option<usize>,
    began: Instant,
    partial: Vec<u8>,
    result: Option<CoreResult<SegmentBytes>>,
}

/// An opening segment, possibly still downloading.
pub(super) enum Opened {
    Complete(SegmentBytes),
    Arriving(Arrival),
}

/// Audio in an opening segment, in seconds.
#[derive(Clone, Copy)]
pub(super) struct EarlyStart {
    pub(super) duration: f64,
    /// Audio before the start position.
    pub(super) skipped: f64,
}

pub(super) struct Arrival {
    flight: Arc<Flight>,
    reader: Arc<AtomicBool>,
    joined: bool,
}

impl Arrival {
    /// Wait until `read` finds what it needs in the bytes received so far. It
    /// also gets the full size, once known.
    /// `None` means the download stopped, and the caller needs a fresh copy.
    pub(super) fn read<T>(
        &self,
        patience: Duration,
        mut read: impl FnMut(&[u8], Option<usize>) -> CoreResult<Option<T>>,
    ) -> CoreResult<Option<T>> {
        let joined = Instant::now();
        let Ok(mut interest) = self.flight.interest.lock() else {
            return Ok(None);
        };
        loop {
            if self.reader.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            match &interest.result {
                Some(Ok(bytes)) => return read(bytes, Some(bytes.len())),
                Some(Err(_)) => return Ok(None),
                None => {}
            }
            if let Some(found) = read(&interest.partial, interest.size)? {
                return Ok(Some(found));
            }
            if interest.progress.max(joined).elapsed() >= patience {
                return Ok(None);
            }
            interest = match self
                .flight
                .finished
                .wait_timeout(interest, ARRIVAL_CANCEL_CHECK)
            {
                Ok((interest, _)) => interest,
                Err(_) => return Ok(None),
            };
        }
    }

    /// Whether playback can start now and stay ahead of the download.
    fn outruns_playback(&self, early: EarlyStart) -> bool {
        let Ok(interest) = self.flight.interest.lock() else {
            return false;
        };
        let Some(size) = interest.size else {
            return false;
        };
        let received = interest.partial.len();
        let audio = early.duration * received as f64 / size.max(1) as f64;
        received >= RATE_SAMPLE_BYTES
            && audio >= early.skipped + MIN_START_SECONDS
            && audio >= RATE_MARGIN * interest.began.elapsed().as_secs_f64()
    }
}

impl Drop for Arrival {
    fn drop(&mut self) {
        self.flight.leave(&self.reader);
    }
}

impl Opened {
    /// Whether another reader started this download.
    pub(super) fn joined(&self) -> bool {
        matches!(self, Self::Arriving(arrival) if arrival.joined)
    }

    /// Wait until playback can begin early, or for every byte without `early`.
    /// A download that fails first returns its error.
    pub(super) fn ready(self, early: Option<EarlyStart>, patience: Duration) -> CoreResult<Self> {
        let Self::Arriving(arrival) = self else {
            return Ok(self);
        };
        let patience = if arrival.joined {
            patience
        } else {
            Duration::MAX
        };
        let joined = Instant::now();
        loop {
            if arrival.reader.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            if early.is_some_and(|early| arrival.outruns_playback(early)) {
                return Ok(Self::Arriving(arrival));
            }
            let Ok(interest) = arrival.flight.interest.lock() else {
                return Err(stopped());
            };
            if let Some(result) = &interest.result {
                return result.clone().map(Self::Complete);
            }
            if interest.progress.max(joined).elapsed() >= patience {
                return Err(CoreError::Network("Media download stalled".into()));
            }
            let _ = arrival
                .flight
                .finished
                .wait_timeout(interest, ARRIVAL_CANCEL_CHECK);
        }
    }
}

impl Flight {
    fn new(reader: &Arc<AtomicBool>) -> Arc<Self> {
        Arc::new(Self {
            interest: Mutex::new(Interest {
                readers: vec![reader.clone()],
                unwanted_since: None,
                progress: Instant::now(),
                size: None,
                began: Instant::now(),
                partial: Vec::new(),
                result: None,
            }),
            finished: Condvar::new(),
            aborted: AtomicBool::new(false),
        })
    }

    fn join(&self, reader: &Arc<AtomicBool>) -> bool {
        let Ok(mut interest) = self.interest.lock() else {
            return false;
        };
        if self.aborted.load(Ordering::Relaxed) || interest.result.is_some() {
            return false;
        }
        interest.readers.push(reader.clone());
        true
    }

    fn stalled(&self) -> bool {
        self.interest
            .lock()
            .is_ok_and(|interest| interest.progress.elapsed() >= STALLED)
    }

    fn leave(&self, reader: &Arc<AtomicBool>) {
        if let Ok(mut interest) = self.interest.lock() {
            interest.readers.retain(|other| !Arc::ptr_eq(other, reader));
        }
    }

    /// Wait for the shared bytes. `None` leaves the caller to fetch its own
    /// copy after a failure or `patience` without any new bytes.
    fn wait(&self, reader: &AtomicBool, patience: Duration) -> CoreResult<Option<SegmentBytes>> {
        let joined = Instant::now();
        let Ok(mut interest) = self.interest.lock() else {
            return Ok(None);
        };
        loop {
            if reader.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            if let Some(result) = &interest.result {
                return Ok(result.clone().ok());
            }
            if interest.progress.max(joined).elapsed() >= patience {
                return Ok(None);
            }
            interest = match self.finished.wait_timeout(interest, CANCEL_CHECK) {
                Ok((interest, _)) => interest,
                Err(_) => return Ok(None),
            };
        }
    }
}

impl Abort for Flight {
    fn aborted(&self) -> bool {
        if self.aborted.load(Ordering::Relaxed) {
            return true;
        }
        let Ok(mut interest) = self.interest.lock() else {
            return true;
        };
        if !interest.readers.iter().all(|reader| reader.aborted()) {
            interest.unwanted_since = None;
            return false;
        }
        let aborted = interest
            .unwanted_since
            .get_or_insert_with(Instant::now)
            .elapsed()
            >= TAKEOVER;
        // Set under the lock, so a reader never joins an abandoned download.
        self.aborted.store(aborted, Ordering::Relaxed);
        aborted
    }

    fn received(&self) {
        if let Ok(mut interest) = self.interest.lock() {
            interest.progress = Instant::now();
        }
    }
}

impl Sink for Flight {
    fn begin(&self, size: Option<usize>) {
        if let Ok(mut interest) = self.interest.lock() {
            interest.size = size;
            interest.began = Instant::now();
            interest.partial.clear();
            // Untouched pages cost nothing if the response stalls.
            let reserve = size.unwrap_or_default().min(MAX_CACHED_SEGMENT_BYTES);
            interest.partial.reserve_exact(reserve);
        }
    }

    fn append(&self, bytes: &[u8]) {
        if let Ok(mut interest) = self.interest.lock() {
            interest.partial.extend_from_slice(bytes);
        }
        self.finished.notify_all();
    }
}

/// Publishes a failure if the download unwinds.
struct Landing<'a> {
    segments: &'a RecentSegments,
    index: usize,
    flight: Arc<Flight>,
    result: CoreResult<()>,
}

impl Drop for Landing<'_> {
    fn drop(&mut self) {
        // Publish the bytes and retire the download together, so a reader
        // always finds one or the other.
        let mut state = self.segments.state.lock().ok();
        if let Ok(mut interest) = self.flight.interest.lock() {
            let partial = std::mem::take(&mut interest.partial);
            let result = std::mem::replace(&mut self.result, Ok(())).map(|()| Arc::new(partial));
            if let (Some(state), Ok(bytes)) = (&mut state, &result)
                && !self.flight.aborted.load(Ordering::Relaxed)
            {
                state.insert(self.index, bytes.clone());
            }
            interest.result = Some(result);
        }
        if let Some(state) = &mut state {
            state
                .flights
                .retain(|(_, flight)| !Arc::ptr_eq(flight, &self.flight));
        }
        drop(state);
        self.flight.finished.notify_all();
    }
}

impl RecentSegments {
    pub(super) fn get(&self, index: usize) -> Option<SegmentBytes> {
        self.state.lock().ok()?.entries.get(&index).cloned()
    }

    /// Return cached bytes, take over a download already on the wire, or run `fetch`.
    pub(super) fn load(
        &self,
        index: usize,
        reader: &Arc<AtomicBool>,
        patience: Duration,
        fetch: impl FnOnce(&Flight) -> CoreResult<()>,
    ) -> CoreResult<SegmentBytes> {
        let mut abandoned: Option<Arc<Flight>> = None;
        let flight = loop {
            if reader.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            let current = {
                let mut state = self.state.lock().map_err(|_| stopped())?;
                if let Some(bytes) = state.entries.get(&index) {
                    return Ok(bytes.clone());
                }
                let current = state
                    .flights
                    .iter()
                    .find(|(in_flight, _)| *in_flight == index)
                    .map(|(_, flight)| flight.clone())
                    .filter(|flight| {
                        abandoned
                            .as_ref()
                            .is_none_or(|old| !Arc::ptr_eq(old, flight))
                            && flight.join(reader)
                    });
                match current {
                    Some(flight) => flight,
                    None => {
                        let flight = Flight::new(reader);
                        state.replace(index, flight.clone());
                        break flight;
                    }
                }
            };
            if let Some(bytes) = current.wait(reader, patience)? {
                return Ok(bytes);
            }
            current.leave(reader);
            abandoned = Some(current);
        };
        self.fly(index, flight, reader, fetch)
    }

    /// Wait for a segment's download, if one is running.
    pub(super) fn settle(&self, index: usize, reader: &AtomicBool) {
        let flight = self.state.lock().ok().and_then(|state| {
            let mut flights = state.flights.iter();
            flights
                .find(|(in_flight, _)| *in_flight == index)
                .map(|(_, flight)| flight.clone())
        });
        if let Some(flight) = flight {
            let _ = flight.wait(reader, Duration::MAX);
        }
    }

    /// Fetch a segment nobody has asked for yet. Playback joins this download
    /// if it arrives early, and a failure leaves the segment to a demand fetch.
    pub(super) fn preload(
        &self,
        index: usize,
        reader: &Arc<AtomicBool>,
        fetch: impl FnOnce(&Flight) -> CoreResult<()>,
    ) {
        let flight = {
            let Ok(mut state) = self.state.lock() else {
                return;
            };
            if reader.load(Ordering::Relaxed)
                || state.entries.contains_key(&index)
                || state
                    .flights
                    .iter()
                    .any(|(in_flight, _)| *in_flight == index)
            {
                return;
            }
            let flight = Flight::new(reader);
            state.flights.push((index, flight.clone()));
            flight
        };
        let _ = self.fly(index, flight, reader, fetch);
    }

    fn fly(
        &self,
        index: usize,
        flight: Arc<Flight>,
        reader: &AtomicBool,
        fetch: impl FnOnce(&Flight) -> CoreResult<()>,
    ) -> CoreResult<SegmentBytes> {
        let mut landing = Landing {
            segments: self,
            index,
            flight: flight.clone(),
            result: Err(stopped()),
        };
        landing.result = abortable(flight.clone(), || fetch(&flight));
        drop(landing);
        if reader.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let interest = flight.interest.lock().map_err(|_| stopped())?;
        interest.result.clone().unwrap_or_else(|| Err(stopped()))
    }

    /// Open a segment without waiting for it, joining or starting its download.
    pub(super) fn launch(
        self: &Arc<Self>,
        index: usize,
        reader: &Arc<AtomicBool>,
        fetch: impl FnOnce(&Flight) -> CoreResult<()> + Send + 'static,
    ) -> CoreResult<Opened> {
        let flight = {
            let mut state = self.state.lock().map_err(|_| stopped())?;
            if let Some(bytes) = state.entries.get(&index) {
                return Ok(Opened::Complete(bytes.clone()));
            }
            let current = state.flights.iter().find(|(other, _)| *other == index);
            if let Some((_, flight)) = current
                && !flight.stalled()
                && flight.join(reader)
            {
                return Ok(Opened::Arriving(Arrival {
                    flight: flight.clone(),
                    reader: reader.clone(),
                    joined: true,
                }));
            }
            let flight = Flight::new(reader);
            state.replace(index, flight.clone());
            flight
        };
        let (segments, download) = (self.clone(), flight.clone());
        let owner = reader.clone();
        let spawned = thread::Builder::new()
            .name("cortland-first-segment".into())
            .spawn(move || {
                let _ = segments.fly(index, download, &owner, fetch);
            });
        if spawned.is_err() {
            if let Ok(mut state) = self.state.lock() {
                state
                    .flights
                    .retain(|(_, other)| !Arc::ptr_eq(other, &flight));
            }
            return Err(CoreError::Playback(
                "Couldn't start fetching the first segment".into(),
            ));
        }
        Ok(Opened::Arriving(Arrival {
            flight,
            reader: reader.clone(),
            joined: false,
        }))
    }

    pub(super) fn cached_bytes(&self) -> usize {
        self.state.lock().map_or(0, |state| state.bytes())
    }

    /// Release everything except the opening segment, which starts a replay.
    pub(super) fn keep_opening(&self) {
        if let Ok(mut state) = self.state.lock() {
            state.entries.retain(|index, _| *index == 0);
        }
    }
}

impl State {
    /// Track a new download and abort the stalled one it replaces.
    fn replace(&mut self, index: usize, flight: Arc<Flight>) {
        self.flights.retain(|(other, old)| {
            if *other == index {
                old.aborted.store(true, Ordering::Relaxed);
            }
            *other != index
        });
        self.flights.push((index, flight));
    }

    fn bytes(&self) -> usize {
        self.entries.values().map(|bytes| bytes.len()).sum()
    }

    fn insert(&mut self, index: usize, bytes: SegmentBytes) {
        if bytes.len() > MAX_CACHED_SEGMENT_BYTES {
            return;
        }
        self.entries.remove(&index);
        let mut total = self.bytes();
        while self.entries.len() >= MAX_CACHED_SEGMENTS
            || total.saturating_add(bytes.len()) > MAX_TRACK_SEGMENT_CACHE_BYTES
        {
            let Some(evicted) = self
                .furthest_from(index)
                .and_then(|index| self.entries.remove(&index))
            else {
                break;
            };
            total -= evicted.len();
        }
        self.entries.insert(index, bytes);
    }

    // Playback runs forward and then restarts, so the segment just played is
    // the last one needed again. Evicting the least recently used one instead
    // drops the opening first and misses every segment of a repeated track.
    fn furthest_from(&self, index: usize) -> Option<usize> {
        let mut window = 0;
        self.entries
            .range(..index)
            .rev()
            .enumerate()
            .find_map(|(count, (&behind, bytes))| {
                window += bytes.len();
                (count >= REPLAY_WINDOW_SEGMENTS || window > REPLAY_WINDOW_BYTES).then_some(behind)
            })
            .or_else(|| {
                let (&ahead, _) = self.entries.range(index + 1..).next_back()?;
                Some(ahead)
            })
            .or_else(|| self.entries.keys().next().copied())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;

    const LONG: Duration = Duration::from_secs(5);

    fn reader() -> Arc<AtomicBool> {
        Arc::default()
    }

    fn with(bytes: Vec<u8>) -> impl FnOnce(&Flight) -> CoreResult<()> {
        move |flight| {
            flight.begin(Some(bytes.len()));
            flight.append(&bytes);
            Ok(())
        }
    }

    fn put(segments: &RecentSegments, index: usize, bytes: Vec<u8>) {
        segments.load(index, &reader(), LONG, with(bytes)).unwrap();
    }

    #[test]
    fn cache_hits_share_immutable_bytes() {
        let segments = RecentSegments::default();
        put(&segments, 0, vec![1, 2, 3]);
        let hit = segments
            .load(0, &reader(), LONG, |_| panic!("already cached"))
            .unwrap();
        assert!(Arc::ptr_eq(&hit, &segments.get(0).unwrap()));
        let mut decoder = hit.to_vec();
        decoder.fill(7);
        assert_eq!(*segments.get(0).unwrap(), [1, 2, 3]);
        let stopped = Arc::new(AtomicBool::new(true));
        assert!(segments.load(0, &stopped, LONG, |_| panic!()).is_err());
    }

    #[test]
    fn eviction_keeps_the_opening_and_the_segments_just_played() {
        let segments = RecentSegments::default();
        for index in 0..=MAX_CACHED_SEGMENTS {
            put(&segments, index, vec![index as u8]);
        }
        // Only the segment behind the replay window makes room.
        let evicted = MAX_CACHED_SEGMENTS - 1 - REPLAY_WINDOW_SEGMENTS;
        for index in 0..=MAX_CACHED_SEGMENTS {
            assert_eq!(segments.get(index).is_none(), index == evicted, "{index}");
        }
    }

    #[test]
    fn repeating_a_track_larger_than_the_cache_mostly_hits() {
        let segments = RecentSegments::default();
        let size = MAX_TRACK_SEGMENT_CACHE_BYTES / 24;
        let mut fetched = 0;
        for pass in 0..5 {
            for index in 0..28 {
                segments
                    .load(index, &reader(), LONG, |flight| {
                        fetched += usize::from(pass > 0);
                        with(vec![0; size])(flight)
                    })
                    .unwrap();
                assert!(segments.cached_bytes() <= MAX_TRACK_SEGMENT_CACHE_BYTES);
                assert!(segments.get(index).is_some());
            }
        }
        assert!(fetched <= 4 * 28 / 2, "{fetched}");
    }

    #[test]
    fn a_failed_preload_leaves_the_segment_to_a_demand_fetch() {
        let segments = RecentSegments::default();
        segments.preload(1, &reader(), |_| Err(CoreError::Network("fixture".into())));
        assert!(segments.get(1).is_none());
        put(&segments, 1, vec![9]);
        segments.preload(1, &reader(), |_| panic!("already cached"));
        assert_eq!(*segments.get(1).unwrap(), [9]);
    }

    #[test]
    fn a_reader_can_stop_waiting_and_only_the_last_one_aborts() {
        let segments = Arc::<RecentSegments>::default();
        let (first, second) = (reader(), reader());
        let (started, running) = mpsc::channel();
        let download = {
            let (segments, first) = (segments.clone(), first.clone());
            thread::spawn(move || {
                segments.load(0, &first, LONG, |token| {
                    started.send(()).unwrap();
                    while !token.aborted() {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(stopped())
                })
            })
        };
        running.recv().unwrap();
        let waiting = {
            let (segments, second) = (segments.clone(), second.clone());
            thread::spawn(move || segments.load(0, &second, LONG, |_| panic!("joined")))
        };
        while segments.state.lock().unwrap().flights[0]
            .1
            .interest
            .lock()
            .unwrap()
            .readers
            .len()
            < 2
        {
            thread::yield_now();
        }
        first.store(true, Ordering::Relaxed);
        thread::sleep(TAKEOVER * 3);
        assert!(!download.is_finished());
        second.store(true, Ordering::Relaxed);
        assert!(waiting.join().unwrap().is_err());
        assert!(download.join().unwrap().is_err());
        assert!(segments.state.lock().unwrap().flights.is_empty());
    }

    #[test]
    fn a_download_without_progress_is_replaced() {
        let segments = Arc::<RecentSegments>::default();
        let (started, running) = mpsc::channel();
        let download = {
            let segments = segments.clone();
            thread::spawn(move || {
                segments.preload(0, &reader(), |flight| {
                    started.send(()).unwrap();
                    thread::sleep(Duration::from_millis(200));
                    with(vec![1])(flight)
                });
            })
        };
        running.recv().unwrap();
        let bytes = segments
            .load(0, &reader(), Duration::from_millis(20), with(vec![2]))
            .unwrap();
        assert_eq!(*bytes, [2]);
        download.join().unwrap();
    }
}
