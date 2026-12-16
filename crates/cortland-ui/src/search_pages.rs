//! Continuations belong to a submitted category, never to the search preview.
use super::*;
use cortland_core::model::{SearchCategory, SearchCursor, SearchSource};

#[derive(Default)]
pub(super) struct Paging {
    request: Option<Arc<SearchDispatch>>,
    failed: Option<SearchCursor>,
}

impl Paging {
    fn cancel(&mut self) {
        if let Some(request) = self.request.take() {
            request.0.store(true, Ordering::Relaxed);
        }
    }
}

impl Drop for Paging {
    fn drop(&mut self) {
        self.cancel();
    }
}

impl SearchLoad {
    fn cursor(&self, category: SearchCategory) -> Option<SearchCursor> {
        // Let the first library and catalog snapshots settle before extending either.
        if self.pending != 0 {
            return None;
        }
        self.catalog
            .as_ref()?
            .as_ref()
            .ok()?
            .results
            .next
            .iter()
            .find(|cursor| cursor.category == category)
            .copied()
    }

    fn start_page(
        &mut self,
        category: SearchCategory,
    ) -> Option<(SearchCursor, Arc<SearchDispatch>)> {
        if self.paging.request.is_some() {
            return None;
        }
        let cursor = self.cursor(category)?;
        let request = Arc::new(SearchDispatch::default());
        self.paging.request = Some(request.clone());
        self.paging.failed = None;
        Some((cursor, request))
    }

    fn finish_page(
        &mut self,
        query: &str,
        scope: cortland_core::SearchScope,
        cursor: SearchCursor,
        request: &Arc<SearchDispatch>,
        result: CoreResult<Option<CatalogResults>>,
    ) -> bool {
        if !self
            .paging
            .request
            .as_ref()
            .is_some_and(|running| Arc::ptr_eq(request, running))
        {
            return false;
        }
        self.paging.request = None;
        let page = match result {
            Ok(Some(page)) => page,
            Ok(None) => return false,
            Err(_) => {
                self.paging.failed = Some(cursor);
                return false;
            }
        };
        let Some(Ok(ranked)) = self.catalog.as_mut() else {
            return false;
        };
        let mut results = std::mem::take(&mut ranked.results);
        append_page(&mut results, cursor, page);
        *ranked = RankedCatalogResults::with_scope(results, query, scope);
        true
    }
}

fn append_page(rows: &mut CatalogResults, cursor: SearchCursor, page: CatalogResults) {
    let mut seen: HashSet<_> = rows
        .artists
        .iter()
        .map(|a| SearchResultId::Artist(a.id.clone()))
        .chain(
            rows.collections
                .iter()
                .map(SearchResultId::collection_match),
        )
        .chain(
            rows.tracks
                .iter()
                .map(|t| SearchResultId::Song(t.id.clone())),
        )
        .collect();
    let previous = seen.len();
    let saved = rows.library_matches.len();
    rows.library_matches.extend(page.library_matches);
    if cursor.source == SearchSource::Library {
        rows.library_matches
            .extend(page.collections.iter().map(SearchResultId::collection));
    }
    let mut fresh = |id: SearchResultId| {
        if cursor.source == SearchSource::Library {
            rows.library_matches.insert(id.clone());
        }
        seen.insert(id)
    };
    rows.favorite_artist_ids.extend(page.favorite_artist_ids);
    rows.artists.extend(
        page.artists
            .into_iter()
            .filter(|a| fresh(SearchResultId::Artist(a.id.clone()))),
    );
    rows.collections.extend(
        page.collections
            .into_iter()
            .filter(|c| fresh(SearchResultId::collection_match(c))),
    );
    rows.tracks.extend(
        page.tracks
            .into_iter()
            .filter(|t| fresh(SearchResultId::Song(t.id.clone()))),
    );
    rows.library_playlist_ids.extend(page.library_playlist_ids);
    // Keep unrelated categories and the original top-result order. A backend
    // repeating an entire page must not create an endless load-more loop.
    let advanced = seen.len() > previous || rows.library_matches.len() > saved;
    let next = page.next.into_iter().find(|next| {
        next.category == cursor.category
            && next.source == cursor.source
            && next.offset > cursor.offset
    });
    if advanced && let Some(next) = next {
        if let Some(slot) = rows.next.iter_mut().find(|c| **c == cursor) {
            *slot = next;
        }
    } else {
        rows.next.retain(|c| *c != cursor);
    }
}

impl LiveCatalog {
    pub(in crate::app) fn leave_search(&mut self, keep: Option<&str>) {
        self.preview_search = None;
        self.preview_query.clear();
        self.searches.retain(|key, state| {
            state.paging.cancel();
            state.pending == 0 || Some(key.as_str()) == keep
        });
    }
}

impl CortlandApp {
    pub(crate) fn search_page_status(
        &self,
        category: SearchCategory,
    ) -> Option<(SearchCursor, crate::views::search::PageStatus)> {
        use crate::views::search::PageStatus;
        if !matches!(self.stage_view, StageView::SearchSection(section) if section.category() == Some(category))
        {
            return None;
        }
        let state = self
            .live
            .as_ref()?
            .searches
            .get(self.search_query().trim())?;
        let cursor = state.cursor(category)?;
        Some((
            cursor,
            if state.paging.request.is_some() {
                PageStatus::Loading
            } else if state.paging.failed == Some(cursor) {
                PageStatus::Retry
            } else {
                PageStatus::More
            },
        ))
    }

    pub(crate) fn load_more_search(&mut self, category: SearchCategory, cx: &mut Context<Self>) {
        let query = self.search_query().trim().to_owned();
        let Some((cursor, request)) = self
            .live
            .as_mut()
            .and_then(|live| live.searches.get_mut(&query))
            .and_then(|state| state.start_page(category))
        else {
            return;
        };
        let scope = self.app_settings().library.default_search_scope;
        let term = query.clone();
        let active = request.clone();
        self.catalog_request(
            cx,
            move |provider| provider.search_page_while(&term, cursor, &|| active.active()),
            move |app, result, cx| {
                if let Some(state) = app
                    .live
                    .as_mut()
                    .and_then(|live| live.searches.get_mut(&query))
                    && state.finish_page(&query, scope, cursor, &request, result)
                {
                    app.search_updated(&query, cx);
                }
            },
        );
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::{
        CatalogResults, CoreError, LiveCatalog, RankedCatalogResults, SearchCategory, SearchCursor,
        SearchResultId, SearchSource, append_page,
    };
    use cortland_core::{SampleCatalogProvider, SearchScope, sample_library};
    use std::sync::Arc;

    fn songs(offset: u32) -> SearchCursor {
        SearchCursor {
            category: SearchCategory::Songs,
            source: SearchSource::Ranked,
            offset,
        }
    }

    fn page(ids: &[&str], offset: u32) -> CatalogResults {
        let sample = sample_library();
        let track = &sample.collections()[0].tracks[0];
        CatalogResults {
            tracks: ids
                .iter()
                .map(|id| {
                    let mut t = track.clone();
                    t.id = id.to_string();
                    t
                })
                .collect(),
            next: vec![songs(offset)],
            ..Default::default()
        }
    }

    #[test]
    fn overlapping_pages_keep_original_order_and_other_categories() {
        let mut rows = page(&["1", "2"], 25);
        let album = SearchCursor {
            category: SearchCategory::Albums,
            ..songs(26)
        };
        rows.next.push(album);
        rows.top_results.push(SearchResultId::Song("2".into()));
        append_page(&mut rows, songs(25), page(&["2", "3", "3", "4"], 50));
        assert_eq!(
            rows.tracks
                .iter()
                .map(|t| t.id.as_str())
                .collect::<Vec<_>>(),
            ["1", "2", "3", "4"]
        );
        assert_eq!(rows.top_results, [SearchResultId::Song("2".into())]);
        assert_eq!(rows.next, [songs(50), album]);
        append_page(&mut rows, songs(50), page(&["3", "4"], 75));
        assert_eq!(rows.next, [album]);
    }

    #[test]
    fn catalog_continuation_does_not_duplicate_an_editable_library_playlist() {
        let mut owned = sample_library().collections()[0].clone();
        owned.kind = cortland_core::CollectionKind::Playlist;
        owned.id = "p.mine".into();
        owned.playlist_editable = Some(true);
        owned.playlist_catalog_id = Some("pl.shared".into());
        let mut public = owned.clone();
        public.id = public.playlist_catalog_id.take().unwrap();
        public.playlist_editable = None;
        let cursor = SearchCursor {
            category: SearchCategory::Playlists,
            ..songs(25)
        };
        let mut rows = CatalogResults {
            collections: vec![owned],
            next: vec![cursor],
            ..Default::default()
        };
        append_page(
            &mut rows,
            cursor,
            CatalogResults {
                collections: vec![public],
                ..Default::default()
            },
        );
        assert_eq!(rows.collections.len(), 1);
        assert_eq!(rows.collections[0].id, "p.mine");
        assert!(rows.collections[0].can_edit_playlist());
    }

    #[test]
    fn library_page_marks_existing_tracks_before_continuing_catalog() {
        let mut rows = page(&["1"], 25);
        let personal = SearchCursor {
            source: SearchSource::Library,
            ..songs(10)
        };
        rows.next.insert(0, personal);
        append_page(&mut rows, personal, page(&["1", "2"], 50));
        assert_eq!(rows.tracks.len(), 2);
        assert_eq!(rows.library_matches.len(), 2);
        assert_eq!(rows.next, [songs(25)]);
    }

    #[test]
    fn delayed_completion_after_leaving_cannot_override_retry_or_new_query() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let original = live.begin_search("first", "").unwrap();
        let scope = SearchScope::AppleMusic;
        let state = live.current_search("first", &original).unwrap();
        state.catalog = Some(Ok(RankedCatalogResults::with_scope(
            page(&["1"], 25),
            "first",
            scope,
        )));
        assert!(state.start_page(SearchCategory::Songs).is_none());
        state.pending = 0;
        let (cursor, slow) = state.start_page(SearchCategory::Songs).unwrap();
        assert!(state.start_page(SearchCategory::Songs).is_none());
        let pending = live.begin_search("preview", "first").unwrap();
        let second = live.begin_search("second", "first").unwrap();
        live.leave_search(Some("second"));
        assert!(!pending.active() && !slow.active() && second.active());
        let state = live.current_search("first", &original).unwrap();
        let (_, retry) = state.start_page(SearchCategory::Songs).unwrap();
        assert!(!state.finish_page(
            "first",
            scope,
            cursor,
            &slow,
            Ok(Some(page(&["wrong"], 50)))
        ));
        assert!(!state.finish_page(
            "first",
            scope,
            cursor,
            &retry,
            Err(CoreError::Unavailable("offline"))
        ));
        assert_eq!(state.paging.failed, Some(cursor));
        let (_, last) = state.start_page(SearchCategory::Songs).unwrap();
        assert!(state.finish_page("first", scope, cursor, &last, Ok(Some(page(&["2"], 50)))));
        assert!(state.paging.failed.is_none());
        let rows = &state.catalog.as_ref().unwrap().as_ref().unwrap().results;
        assert_eq!(rows.tracks.len(), 2);
        assert_eq!(rows.tracks[1].id, "2");
    }
}
