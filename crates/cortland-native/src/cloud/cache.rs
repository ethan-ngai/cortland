//! Share metadata only. A decoder always requests its own signed URL.
use super::{Recording, Selected};
use cortland_core::{CoreError, CoreResult, UploadRevision};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Mutex, OnceLock},
};

const MAX_RECORDINGS: usize = 64;

type ResultSlot = Arc<OnceLock<CoreResult<Recording>>>;

#[derive(Default)]
struct State {
    recent: VecDeque<(String, Recording)>,
    pending: HashMap<String, ResultSlot>,
}

impl State {
    fn get(&self, id: &str) -> Option<&Recording> {
        self.recent
            .iter()
            .find(|(key, _)| key == id)
            .map(|(_, value)| value)
    }
}

#[derive(Default)]
pub(super) struct RecordingCache(Mutex<State>);

impl RecordingCache {
    pub(super) fn cached(&self, id: &str) -> Option<Recording> {
        self.0.lock().ok()?.get(id).cloned()
    }

    pub(super) fn revision(&self, id: &str) -> Option<UploadRevision> {
        let state = self.0.lock().ok()?;
        Some(state.get(id)?.embedded.get()?.revision.clone())
    }

    pub(super) fn metadata(
        &self,
        id: &str,
        fetch: impl FnOnce() -> CoreResult<Selected>,
    ) -> CoreResult<Recording> {
        let mut state = self.0.lock().unwrap();
        if let Some(slot) = state.pending.get(id).cloned() {
            drop(state);
            return slot.wait().clone();
        }
        if let Some(recording) = state.get(id) {
            return Ok(recording.clone());
        }
        let request = self.begin(id, &mut state);
        drop(state);
        let slot = request.slot.clone();
        request.finish(fetch())?;
        slot.wait().clone()
    }

    pub(super) fn playback(
        &self,
        id: &str,
        fetch: impl FnOnce() -> CoreResult<Selected>,
    ) -> CoreResult<Selected> {
        let request = self.begin(id, &mut self.0.lock().unwrap());
        request.finish(fetch())
    }

    // An artwork refresh needs a fresh signature but must not displace
    // a decoder's pending or completed probe when the asset hash is absent.
    pub(super) fn artwork(
        &self,
        id: &str,
        fetch: impl FnOnce() -> CoreResult<Selected>,
    ) -> CoreResult<Selected> {
        let mut state = self.0.lock().unwrap();
        let request = (state.get(id).is_none() && !state.pending.contains_key(id))
            .then(|| self.begin(id, &mut state));
        drop(state);
        match request {
            Some(request) => request.finish(fetch()),
            None => fetch(),
        }
    }

    fn begin<'a>(&'a self, id: &'a str, state: &mut State) -> Pending<'a> {
        let slot = ResultSlot::default();
        if let Some(previous) = state.pending.insert(id.to_owned(), slot.clone()) {
            let _ = previous.set(Err(CoreError::LibraryChanged));
        }
        Pending {
            cache: self,
            id,
            slot,
        }
    }
}

struct Pending<'a> {
    cache: &'a RecordingCache,
    id: &'a str,
    slot: ResultSlot,
}

impl Pending<'_> {
    fn finish(self, mut result: CoreResult<Selected>) -> CoreResult<Selected> {
        // Only the latest request can publish. A slower, older response may
        // belong to audio that has since been replaced in the library.
        let mut state = self.cache.0.lock().unwrap();
        if self.current(&state) {
            if let Ok(selected) = &mut result {
                remember(&mut state.recent, self.id, &mut selected.metadata);
            }
            state.pending.remove(self.id);
        }
        let _ = self.slot.set(
            result
                .as_ref()
                .map(|s| s.metadata.clone())
                .map_err(Clone::clone),
        );
        result
    }

    fn current(&self, state: &State) -> bool {
        state
            .pending
            .get(self.id)
            .is_some_and(|slot| Arc::ptr_eq(slot, &self.slot))
    }
}

impl Drop for Pending<'_> {
    fn drop(&mut self) {
        // A transport panic must not strand metadata readers.
        if self.slot.get().is_none() {
            let _ = self
                .slot
                .set(Err(CoreError::Unavailable("Upload metadata")));
            if let Ok(mut state) = self.cache.0.lock()
                && self.current(&state)
            {
                state.pending.remove(self.id);
            }
        }
    }
}

fn remember(recent: &mut VecDeque<(String, Recording)>, id: &str, recording: &mut Recording) {
    // Artwork refreshes and seeks renew the signed URL. Retain a pending
    // probe only if the same library entry still points at the same bytes.
    if let Some(index) = recent.iter().position(|(key, _)| key == id)
        && let Some((_, previous)) = recent.remove(index)
        && previous.same_asset(recording)
    {
        recording.embedded = previous.embedded;
        if recording.library.is_none() {
            recording.library = previous.library;
        }
    }
    recent.push_front((id.to_owned(), recording.clone()));
    recent.truncate(MAX_RECORDINGS);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cloud::{ResolvedTags, StreamProbe, TagSource};
    use cortland_core::UploadMetadata;
    use std::time::Duration;

    #[test]
    fn a_probe_survives_url_renewal_only_for_the_same_library_asset() {
        let mut recent = VecDeque::new();
        let asset = |hash: Option<&str>| Recording {
            asset_md5: hash.map(str::to_owned),
            ..Default::default()
        };
        let mut playing = asset(Some("abcd"));
        playing.library = Some(Arc::new(UploadMetadata {
            album_artist: Some("Library artist".into()),
            ..Default::default()
        }));
        remember(&mut recent, "i.one", &mut playing);
        let mut renewed = asset(Some("ABCD"));
        remember(&mut recent, "i.one", &mut renewed);
        playing.embedded.get_or_init(|| StreamProbe {
            tags: UploadMetadata {
                lyrics: Some("test lyric".into()),
                ..Default::default()
            },
            duration: Some(Duration::from_secs(60)),
            ..Default::default()
        });
        assert_eq!(recent.len(), 1);
        let tags = ResolvedTags::resolve(None, None, Some(&renewed));
        assert_eq!(tags.sources["albumArtist"], TagSource::Library);
        assert_eq!(tags.tags.album_artist.as_deref(), Some("Library artist"));
        assert!(
            !serde_json::to_string(&renewed)
                .unwrap()
                .contains("Library artist")
        );
        let original = &playing.embedded.get().unwrap().revision;
        assert!(original == &renewed.embedded.get().unwrap().revision);
        assert_eq!(renewed.stream_duration(), Some(Duration::from_secs(60)));
        assert_eq!(
            renewed.supplement(Default::default()).lyrics.as_deref(),
            Some("test lyric")
        );
        assert!(
            !serde_json::to_string(&renewed)
                .unwrap()
                .contains("test lyric")
        );
        for (key, hash) in [
            ("i.two", Some("abcd")),
            ("i.one", Some("def0")),
            ("i.one", None),
        ] {
            let mut other = asset(hash);
            remember(&mut recent, key, &mut other);
            assert!(other.supplement(Default::default()).lyrics.is_none());
            assert_eq!(other.stream_duration(), None);
            assert!(other.library_tags().is_none());
            let replacement = other.embedded.get_or_init(StreamProbe::default);
            assert!(original != &replacement.revision);
        }
    }

    fn selected(id: u64) -> CoreResult<Selected> {
        Ok(Selected {
            url: "https://media.apple.com/asset".parse().unwrap(),
            artwork: None,
            metadata: Recording {
                cloud_id: Some(id),
                ..Default::default()
            },
        })
    }

    #[test]
    fn older_metadata_and_artwork_cannot_erase_decoder_lyrics() {
        let cache = RecordingCache::default();
        let stale = cache.metadata("i.song", || {
            let playing = cache.playback("i.song", || {
                cache.artwork("i.song", || selected(1))?;
                selected(2)
            })?;
            playing.metadata.embedded.get_or_init(|| StreamProbe {
                tags: UploadMetadata {
                    lyrics: Some("Original".into()),
                    ..Default::default()
                },
                ..Default::default()
            });
            selected(1)
        });
        assert!(matches!(stale, Err(CoreError::LibraryChanged)));
        let revision = cache.revision("i.song").unwrap();
        cache.artwork("i.song", || selected(3)).unwrap();
        let current = cache.metadata("i.song", || panic!("cache miss")).unwrap();
        assert_eq!(current.cloud_id, Some(2));
        assert_eq!(
            current.stream_tags().unwrap().lyrics.as_deref(),
            Some("Original")
        );
        assert!(cache.revision("i.song").unwrap() == revision);
    }

    #[test]
    fn metadata_joins_playback_and_shares_failures_without_replaying() {
        let cache = RecordingCache::default();
        for success in [false, true] {
            let request = cache.begin("i.song", &mut cache.0.lock().unwrap());
            std::thread::scope(|scope| {
                let waiter = scope.spawn(|| cache.metadata("i.song", || panic!("duplicate POST")));
                let deadline = std::time::Instant::now() + Duration::from_secs(5);
                while Arc::strong_count(&request.slot) < 3 {
                    assert!(std::time::Instant::now() < deadline);
                    std::thread::yield_now();
                }
                assert!(cache.cached("i.song").is_none());
                assert_eq!(
                    cache
                        .playback("i.other", || selected(3))
                        .unwrap()
                        .metadata
                        .cloud_id,
                    Some(3)
                );
                let result = if success {
                    selected(2)
                } else {
                    Err(CoreError::RequestRejected(403))
                };
                assert_eq!(request.finish(result).is_ok(), success);
                let received = waiter.join().unwrap();
                if success {
                    assert_eq!(received.unwrap().cloud_id, Some(2));
                } else {
                    assert!(matches!(received, Err(CoreError::RequestRejected(403))));
                }
            });
        }
    }

    #[test]
    fn abandoned_lookup_unblocks_readers_and_allows_a_new_attempt() {
        let cache = RecordingCache::default();
        let request = cache.begin("i.song", &mut cache.0.lock().unwrap());
        let slot = request.slot.clone();
        drop(request);
        assert!(matches!(slot.get(), Some(Err(CoreError::Unavailable(_)))));
        assert_eq!(
            cache.metadata("i.song", || selected(2)).unwrap().cloud_id,
            Some(2)
        );
    }
}
