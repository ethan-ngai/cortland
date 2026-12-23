use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
};

use super::{
    segments::{MAX_CACHED_SEGMENT_BYTES, RecentSegments},
    source::{MediaResource, StreamSource},
};

const LOOKAHEAD_SLOTS: usize = 2;

#[derive(Default)]
struct LookaheadSlot {
    occupied: Arc<AtomicBool>,
    worker: OnceLock<Option<SyncSender<Request>>>,
}

/// Bounded speculative segment prefetch across a player's stream generations.
#[derive(Default)]
pub(super) struct SegmentLookahead {
    slots: [LookaheadSlot; LOOKAHEAD_SLOTS],
}

struct Lease(Arc<AtomicBool>);

impl Drop for Lease {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct Request {
    source: Arc<StreamSource>,
    segments: Arc<RecentSegments>,
    index: usize,
    resource: MediaResource,
    cancelled: Arc<AtomicBool>,
    _lease: Lease,
}

impl SegmentLookahead {
    /// Download a segment into its track's cache, where playback, a seek or a
    /// repeat finds it. A failure leaves the segment to a demand fetch.
    pub(super) fn start(
        &self,
        source: &Arc<StreamSource>,
        segments: &Arc<RecentSegments>,
        index: usize,
        resource: MediaResource,
        cancelled: &Arc<AtomicBool>,
    ) -> bool {
        if cancelled.load(Ordering::Relaxed)
            || resource
                .byte_range
                .is_some_and(|range| !(1..=MAX_CACHED_SEGMENT_BYTES as u64).contains(&range.length))
        {
            return false;
        }
        let Some(slot) = self.slots.iter().find(|slot| {
            slot.occupied
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        }) else {
            return false;
        };
        let lease = Lease(slot.occupied.clone());
        let Some(worker) = slot.worker.get_or_init(Self::spawn) else {
            return false;
        };
        worker
            .try_send(Request {
                source: source.clone(),
                segments: segments.clone(),
                index,
                resource,
                cancelled: cancelled.clone(),
                _lease: lease,
            })
            .is_ok()
    }

    fn spawn() -> Option<SyncSender<Request>> {
        let (worker, queue) = mpsc::sync_channel::<Request>(1);
        thread::Builder::new()
            .name("cortland-media-lookahead".into())
            .spawn(move || {
                while let Ok(request) = queue.recv() {
                    // An unfinished segment needs the bandwidth more than its successor.
                    if let Some(playing) = request.index.checked_sub(1) {
                        request.segments.settle(playing, &request.cancelled);
                    }
                    request
                        .segments
                        .preload(request.index, &request.cancelled, |flight| {
                            request.source.fetch_into(&request.resource, flight)
                        });
                }
            })
            .ok()?;
        Some(worker)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::streaming::source::ByteRange;
    use cortland_core::{CoreResult, TokenProvider};

    struct FixtureTokens;

    impl TokenProvider for FixtureTokens {
        fn developer_or_web_token(&self) -> CoreResult<String> {
            unreachable!("range requests carry no account token")
        }

        fn media_user_token(&self) -> CoreResult<Option<String>> {
            unreachable!("range requests carry no account token")
        }
    }

    #[test]
    fn keeps_the_slot_until_the_request_is_dropped() {
        let source = Arc::new(StreamSource::new(Arc::new(FixtureTokens), None));
        let segments = Arc::<RecentSegments>::default();
        let lookahead = SegmentLookahead::default();
        let (send0, queued0) = mpsc::sync_channel(1);
        let (send1, queued1) = mpsc::sync_channel(1);
        assert!(lookahead.slots[0].worker.set(Some(send0)).is_ok());
        assert!(lookahead.slots[1].worker.set(Some(send1)).is_ok());
        let range = |length: Option<u64>| MediaResource {
            url: url::Url::parse("https://fixture.invalid/segment")
                .unwrap()
                .into(),
            byte_range: length.map(|length| ByteRange { offset: 0, length }),
        };
        let start = |resource, cancelled: &Arc<AtomicBool>| {
            lookahead.start(&source, &segments, 1, resource, cancelled)
        };
        let old = Arc::new(AtomicBool::new(false));
        let next = Arc::new(AtomicBool::new(false));
        assert!(!start(
            range(Some(MAX_CACHED_SEGMENT_BYTES as u64 + 1)),
            &old
        ));
        assert!(start(range(None), &old));
        let slow0 = queued0.try_recv().unwrap();
        old.store(true, Ordering::Relaxed);
        assert!(!start(range(None), &old));
        // A cancelled request in slot 0 still allows a new stream to use slot 1.
        assert!(start(range(Some(1)), &next));
        let slow1 = queued1.try_recv().unwrap();
        assert!(!start(range(Some(1)), &next));
        drop(slow0);
        assert!(start(range(Some(1)), &next));
        drop(queued0.try_recv().unwrap());
        drop(slow1);
        assert!(!lookahead.slots[0].occupied.load(Ordering::Acquire));
        assert!(!lookahead.slots[1].occupied.load(Ordering::Acquire));
    }
}
