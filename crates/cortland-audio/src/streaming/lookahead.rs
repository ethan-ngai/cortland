use std::{
    sync::{
        Arc, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender},
    },
    thread,
    time::Duration,
};

use cortland_core::CoreResult;

use super::{
    MAX_CACHED_SEGMENT_BYTES,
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
    resource: MediaResource,
    cancelled: Arc<AtomicBool>,
    reply: SyncSender<SegmentResponse>,
    lease: Lease,
}

pub(super) struct SegmentResponse {
    pub(super) bytes: Vec<u8>,
    _lease: Lease,
}

pub(super) fn await_segment(
    reply: Receiver<SegmentResponse>,
    cancelled: &AtomicBool,
) -> Option<SegmentResponse> {
    // A blocked CDN read still owns the slot after a seek, but the old producer can exit.
    while !cancelled.load(Ordering::Relaxed) {
        match reply.recv_timeout(Duration::from_millis(50)) {
            Ok(response) => return Some(response),
            Err(RecvTimeoutError::Disconnected) => return None,
            Err(RecvTimeoutError::Timeout) => {}
        }
    }
    None
}

impl SegmentLookahead {
    pub(super) fn start(
        &self,
        source: &Arc<StreamSource>,
        resource: &MediaResource,
        cancelled: &Arc<AtomicBool>,
    ) -> Option<Receiver<SegmentResponse>> {
        if cancelled.load(Ordering::Relaxed)
            || resource
                .byte_range
                .is_some_and(|range| !(1..=MAX_CACHED_SEGMENT_BYTES as u64).contains(&range.length))
        {
            return None;
        }
        let slot = self.slots.iter().find(|slot| {
            slot.occupied
                .compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed)
                .is_ok()
        })?;
        let lease = Lease(slot.occupied.clone());
        let worker = slot
            .worker
            .get_or_init(|| {
                let source = source.clone();
                Self::spawn(move |resource| source.fetch_once(resource))
            })
            .as_ref()?;
        let (reply, receiver) = mpsc::sync_channel(1);
        worker
            .try_send(Request {
                resource: resource.clone(),
                cancelled: cancelled.clone(),
                reply,
                lease,
            })
            .ok()?;
        Some(receiver)
    }

    fn spawn(
        fetch: impl Fn(&MediaResource) -> CoreResult<Vec<u8>> + Send + 'static,
    ) -> Option<SyncSender<Request>> {
        let (worker, queue) = mpsc::sync_channel::<Request>(1);
        thread::Builder::new()
            .name("cortland-media-lookahead".into())
            .spawn(move || {
                while let Ok(Request {
                    resource,
                    cancelled,
                    reply,
                    lease,
                }) = queue.recv()
                {
                    // Failed speculation falls back to a fresh request when playback needs it.
                    if !cancelled.load(Ordering::Relaxed)
                        && let Ok(bytes) = fetch(&resource)
                        && !cancelled.load(Ordering::Relaxed)
                    {
                        let _ = reply.send(SegmentResponse {
                            bytes,
                            _lease: lease,
                        });
                    }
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
    use cortland_core::TokenProvider;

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
    fn keeps_the_slot_until_the_request_or_saved_response_is_dropped() {
        let source = Arc::new(StreamSource::new(Arc::new(FixtureTokens), None));
        let lookahead = SegmentLookahead::default();
        let (send0, queued0) = mpsc::sync_channel(1);
        let (send1, queued1) = mpsc::sync_channel(1);
        assert!(lookahead.slots[0].worker.set(Some(send0)).is_ok());
        assert!(lookahead.slots[1].worker.set(Some(send1)).is_ok());
        let mut range = MediaResource {
            url: url::Url::parse("https://fixture.invalid/segment")
                .unwrap()
                .into(),
            byte_range: Some(ByteRange {
                offset: 0,
                length: MAX_CACHED_SEGMENT_BYTES as u64 + 1,
            }),
        };
        let old = Arc::new(AtomicBool::new(false));
        let next = Arc::new(AtomicBool::new(false));
        assert!(lookahead.start(&source, &range, &old).is_none());
        range.byte_range = None;
        let abandoned = lookahead.start(&source, &range, &old).unwrap();
        let slow0 = queued0.try_recv().unwrap();
        old.store(true, Ordering::Relaxed);
        drop(abandoned);
        // A cancelled request in slot 0 still allows a new stream to use slot 1.
        range.byte_range = Some(ByteRange {
            offset: 0,
            length: 1,
        });
        let active = lookahead.start(&source, &range, &next).unwrap();
        let slow1 = queued1.try_recv().unwrap();
        assert!(lookahead.start(&source, &range, &next).is_none());
        drop(slow0);
        drop(active);
        drop(slow1);

        let waiting = lookahead.start(&source, &range, &next).unwrap();
        let Request { reply, lease, .. } = queued0.try_recv().unwrap();
        assert!(
            reply
                .try_send(SegmentResponse {
                    bytes: vec![0],
                    _lease: lease
                })
                .is_ok()
        );
        drop(waiting);
        assert!(!lookahead.slots[0].occupied.load(Ordering::Acquire));
    }

    #[test]
    fn failed_speculation_leaves_the_segment_for_the_on_demand_fetch() {
        let source = Arc::new(StreamSource::new(Arc::new(FixtureTokens), None));
        let lookahead = SegmentLookahead::default();
        let worker = SegmentLookahead::spawn(|_| {
            Err(cortland_core::CoreError::Network("fixture failure".into()))
        });
        assert!(lookahead.slots[0].worker.set(Some(worker.unwrap())).is_ok());
        let resource = MediaResource {
            url: url::Url::parse("https://fixture.invalid/segment")
                .unwrap()
                .into(),
            byte_range: Some(ByteRange {
                offset: 0,
                length: 1,
            }),
        };

        let reply = lookahead
            .start(&source, &resource, &Arc::default())
            .unwrap();
        assert!(matches!(
            reply.recv_timeout(std::time::Duration::from_secs(1)),
            Err(mpsc::RecvTimeoutError::Disconnected)
        ));
        assert!(!lookahead.slots[0].occupied.load(Ordering::Acquire));
    }

    #[test]
    fn cancelled_producer_can_leave_an_in_flight_lookahead() {
        let (sender, receiver) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let producer_cancelled = cancelled.clone();
        let (finished, finished_rx) = mpsc::channel();
        let producer = thread::spawn(move || {
            finished
                .send(await_segment(receiver, &producer_cancelled).is_none())
                .unwrap();
        });
        cancelled.store(true, Ordering::Relaxed);
        let result = finished_rx.recv_timeout(Duration::from_secs(1));
        drop(sender);
        producer.join().unwrap();
        assert_eq!(result, Ok(true));
    }
}
