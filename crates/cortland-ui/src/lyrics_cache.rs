//! The main and mini players share pending requests and completed lyrics.
use cortland_core::{CoreResult, LyricLine};
use std::collections::{HashMap, VecDeque};

const MAX_COMPLETED: usize = 128;

#[derive(Default)]
pub(super) struct LyricsCache {
    entries: HashMap<String, Option<CoreResult<Vec<LyricLine>>>>,
    // Only completed requests can be evicted. Apple previews are still in flight.
    recent: VecDeque<String>,
}

impl LyricsCache {
    pub(super) fn begin(&mut self, id: &str, retry: bool) -> bool {
        if let Some(entry) = self.entries.get(id) {
            let retry = retry && matches!(entry, Some(Err(_)));
            if let Some(index) = self.recent.iter().position(|key| key == id) {
                let key = self.recent.remove(index).unwrap();
                if !retry {
                    self.recent.push_back(key);
                }
            }
            if !retry {
                return false;
            }
        }
        self.entries.insert(id.into(), None);
        true
    }

    pub(super) fn preview(&mut self, id: &str, lines: Vec<LyricLine>) {
        if let Some(entry) = self.entries.get_mut(id) {
            *entry = Some(Ok(lines));
        }
    }

    pub(super) fn finish(&mut self, id: String, result: CoreResult<Vec<LyricLine>>) {
        let Some(entry) = self.entries.get_mut(&id) else {
            return;
        };
        // Keep a usable preview on failure and preserve its layout on equal results.
        match (&entry, &result) {
            (Some(Ok(_)), Err(_)) => {}
            (Some(Ok(old)), Ok(new)) if old == new => {}
            _ => *entry = Some(result),
        }
        self.recent.push_back(id);
        if self.recent.len() > MAX_COMPLETED
            && let Some(old) = self.recent.pop_front()
        {
            self.entries.remove(&old);
        }
    }

    pub(super) fn result(&self, id: &str) -> Option<&CoreResult<Vec<LyricLine>>> {
        self.entries.get(id)?.as_ref()
    }

    pub(super) fn loading(&self, id: &str) -> bool {
        matches!(self.entries.get(id), Some(None))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::CoreError;

    #[test]
    fn bounds_completed_entries_without_evicting_previews_or_recent_hits() {
        let mut cache = LyricsCache::default();
        assert!(cache.begin("playing", false));
        assert!(cache.loading("playing"));
        cache.preview("playing", vec![]);
        assert!(!cache.loading("playing"));
        for i in 0..MAX_COMPLETED {
            let id = i.to_string();
            assert!(cache.begin(&id, false));
            cache.finish(id, Ok(vec![]));
        }
        assert!(!cache.begin("0", false));
        assert!(!cache.begin("playing", true));
        cache.finish("playing".into(), Err(CoreError::Network("offline".into())));
        assert!(cache.result("playing").unwrap().is_ok());
        assert!(cache.result("0").is_some());
        assert!(cache.result("1").is_none());
        assert_eq!(cache.entries.len(), MAX_COMPLETED);
    }

    #[test]
    fn retries_only_failed_requests_and_replaces_the_preview_with_the_final_result() {
        let mut cache = LyricsCache::default();
        assert!(cache.begin("a", false));
        assert!(!cache.begin("a", true));
        cache.finish("a".into(), Err(CoreError::Network("offline".into())));
        assert!(!cache.begin("a", false));
        assert!(cache.begin("a", true));
        cache.preview("a", vec![]);
        let lines = cortland_core::sample_library()
            .lyrics_for("angel-4")
            .to_vec();
        assert!(!lines.is_empty());
        cache.finish("a".into(), Ok(lines.clone()));
        assert_eq!(cache.result("a").unwrap().as_ref().unwrap(), &lines);
        assert_eq!(cache.recent.len(), 1);
    }
}
