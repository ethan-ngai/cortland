//! The main and mini players share pending requests and completed lyrics.
use cortland_core::{CoreResult, LyricLine, UploadRevision};
use std::{
    collections::{HashMap, VecDeque},
    sync::{Arc, Weak},
};

const MAX_COMPLETED: usize = 128;

struct Entry {
    revision: Option<UploadRevision>,
    active: Arc<()>,
    result: Option<CoreResult<Arc<Vec<LyricLine>>>>,
}

#[derive(Default)]
pub(super) struct LyricsCache {
    entries: HashMap<String, Entry>,
    // Only completed requests can be evicted. Apple previews are still in flight.
    recent: VecDeque<String>,
}

impl LyricsCache {
    /// Replacing an entry drops its request marker. The progressive loader
    /// checks the weak handle before delivering either previews or completion.
    pub(super) fn begin(
        &mut self,
        id: &str,
        revision: Option<UploadRevision>,
        retry: bool,
    ) -> Option<Weak<()>> {
        if let Some(entry) = self.entries.get(id) {
            let replace =
                entry.revision != revision || (retry && matches!(entry.result, Some(Err(_))));
            if let Some(index) = self.recent.iter().position(|key| key == id) {
                let key = self.recent.remove(index).unwrap();
                if !replace {
                    self.recent.push_back(key);
                }
            }
            if !replace {
                return None;
            }
        }
        let entry = Entry {
            revision,
            active: Arc::default(),
            result: None,
        };
        let active = Arc::downgrade(&entry.active);
        self.entries.insert(id.into(), entry);
        Some(active)
    }

    pub(super) fn preview(&mut self, id: &str, lines: Vec<LyricLine>) {
        if let Some(entry) = self.entries.get_mut(id) {
            entry.result = Some(Ok(Arc::new(lines)));
        }
    }

    pub(super) fn finish(&mut self, id: String, result: CoreResult<Vec<LyricLine>>) {
        let Some(entry) = self.entries.get_mut(&id) else {
            return;
        };
        // Keep a usable preview on failure and preserve its layout on equal results.
        match (&entry.result, &result) {
            (Some(Ok(_)), Err(_)) => {}
            (Some(Ok(old)), Ok(new)) if **old == *new => {}
            _ => entry.result = Some(result.map(Arc::new)),
        }
        self.recent.push_back(id);
        if self.recent.len() > MAX_COMPLETED
            && let Some(old) = self.recent.pop_front()
        {
            self.entries.remove(&old);
        }
    }

    pub(super) fn result(&self, id: &str) -> Option<&CoreResult<Arc<Vec<LyricLine>>>> {
        self.entries.get(id)?.result.as_ref()
    }

    pub(super) fn loading(&self, id: &str) -> bool {
        self.entries
            .get(id)
            .is_some_and(|entry| entry.result.is_none())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::CoreError;

    #[test]
    fn a_completed_probe_supersedes_pending_fallbacks_and_late_previews() {
        let mut cache = LyricsCache::default();
        let id = "i.upload";
        let fallback = cache.begin(id, None, false).unwrap();
        cache.preview(id, vec![]);
        let first = UploadRevision::default();
        let request = cache.begin(id, Some(first.clone()), false).unwrap();
        assert!(fallback.upgrade().is_none());
        assert!(cache.loading(id));
        assert!(cache.begin(id, Some(first.clone()), true).is_none());
        assert!(request.upgrade().is_some());
        cache.finish(id.into(), Ok(vec![]));
        assert!(cache.begin(id, Some(first), false).is_none());
        assert!(
            cache
                .begin(id, Some(UploadRevision::default()), false)
                .is_some()
        );
        assert!(request.upgrade().is_none());
        assert!(cache.result(id).is_none());
        cache.finish(id.into(), Ok(vec![]));
        assert_eq!(cache.recent.len(), 1);
    }

    #[test]
    fn completed_empty_and_failed_results_do_not_hide_a_new_stream() {
        for result in [
            Ok(vec![]),
            Err(CoreError::AuthRequired("missing attachment".into())),
        ] {
            let mut cache = LyricsCache::default();
            let id = "i.upload";
            cache.begin(id, None, false).unwrap();
            cache.finish(id.into(), result);
            assert!(
                cache
                    .begin(id, Some(UploadRevision::default()), false)
                    .is_some()
            );
            assert!(cache.loading(id));
            assert!(cache.recent.is_empty());
        }
    }

    #[test]
    fn bounds_completed_entries_without_evicting_previews_or_recent_hits() {
        let mut cache = LyricsCache::default();
        assert!(cache.begin("playing", None, false).is_some());
        assert!(cache.loading("playing"));
        cache.preview("playing", vec![]);
        assert!(!cache.loading("playing"));
        for i in 0..MAX_COMPLETED {
            let id = i.to_string();
            assert!(cache.begin(&id, None, false).is_some());
            cache.finish(id, Ok(vec![]));
        }
        assert!(cache.begin("0", None, false).is_none());
        assert!(cache.begin("playing", None, true).is_none());
        cache.finish("playing".into(), Err(CoreError::Network("offline".into())));
        assert!(cache.result("playing").unwrap().is_ok());
        assert!(cache.result("0").is_some());
        assert!(cache.result("1").is_none());
        assert_eq!(cache.entries.len(), MAX_COMPLETED);
    }

    #[test]
    fn retries_only_failed_requests_and_replaces_the_preview_with_the_final_result() {
        let mut cache = LyricsCache::default();
        assert!(cache.begin("a", None, false).is_some());
        assert!(cache.begin("a", None, true).is_none());
        cache.finish("a".into(), Err(CoreError::Network("offline".into())));
        assert!(cache.begin("a", None, false).is_none());
        assert!(cache.begin("a", None, true).is_some());
        cache.preview("a", vec![]);
        let lines = cortland_core::sample_library()
            .lyrics_for("angel-4")
            .to_vec();
        assert!(!lines.is_empty());
        cache.finish("a".into(), Ok(lines.clone()));
        assert_eq!(**cache.result("a").unwrap().as_ref().unwrap(), lines);
        assert_eq!(cache.recent.len(), 1);
    }
}
