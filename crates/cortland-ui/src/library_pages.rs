use super::*;
use crate::{
    components::loading_indicator::{
        centered_loading_indicator, delayed_loading_opacity, sized_loading_indicator,
    },
    components::viewport_intent::viewport_intent,
    views::search::{SearchHit, artwork_grid, library_song_rows},
};
use cortland_core::{
    CatalogResults, CoreError, CoreResult, LibraryItem, LibraryPage, LibrarySection,
};
use gpui_kit::base::Link;

#[derive(Default)]
pub(super) struct LibraryPages {
    loads: HashMap<LibrarySection, LibraryLoad>,
    next_request: u64,
}

#[derive(Default)]
struct LibraryLoad {
    request: u64,
    pending: bool,
    items: Vec<SearchResultId>,
    seen: HashSet<SearchResultId>,
    visited: HashSet<String>,
    next: Option<String>,
    error: Option<CoreError>,
}

impl CortlandApp {
    pub(super) fn load_library_section(&mut self, section: LibrarySection, cx: &mut Context<Self>) {
        if !self.is_live() || self.library_pages.loads.contains_key(&section) {
            return;
        }
        self.library_pages
            .loads
            .insert(section, LibraryLoad::default());
        self.load_more_library(section, cx);
    }

    fn load_more_library(&mut self, section: LibrarySection, cx: &mut Context<Self>) {
        let Some(load) = self.library_pages.loads.get_mut(&section) else {
            return;
        };
        if load.pending || (load.request > 0 && load.next.is_none() && load.error.is_none()) {
            return;
        }
        self.library_pages.next_request += 1;
        let request = self.library_pages.next_request;
        load.request = request;
        load.pending = true;
        load.error = None;
        let cursor = load.next.clone();
        self.catalog_request(
            cx,
            move |provider| provider.fetch_library_page(section, cursor.as_deref()),
            move |app, result, _| app.apply_library_page(section, request, result),
        );
        cx.notify();
    }

    pub(super) fn refresh_library_section(
        &mut self,
        section: LibrarySection,
        cx: &mut Context<Self>,
    ) {
        self.load_more_library(section, cx);
    }

    pub(super) fn invalidate_library_sections(&mut self, cx: &mut Context<Self>) {
        self.library_pages.loads.clear();
        if let StageView::Library(section) = self.stage_view {
            self.load_library_section(section, cx);
        }
    }

    fn apply_library_page(
        &mut self,
        section: LibrarySection,
        request: u64,
        result: CoreResult<LibraryPage>,
    ) {
        let Some(load) = self.library_pages.loads.get_mut(&section) else {
            return;
        };
        if load.request != request {
            return;
        }
        load.pending = false;
        let LibraryPage { items, next } = match result {
            Ok(page) => page,
            Err(error) => {
                load.error = Some(error);
                return;
            }
        };
        load.visited.extend(load.next.take());
        load.next = next.filter(|path| !load.visited.contains(path));
        let mut cache = CatalogResults::default();
        for item in items {
            let id = match item {
                LibraryItem::Collection(collection) => {
                    let id = SearchResultId::collection(&collection);
                    if collection.kind == CollectionKind::Playlist {
                        cache.library_playlist_ids.insert(collection.id.clone());
                    }
                    cache.collections.push(collection);
                    id
                }
                LibraryItem::Artist(artist) => {
                    let id = SearchResultId::Artist(artist.id.clone());
                    cache.artists.push(artist);
                    id
                }
                LibraryItem::Song(track) => {
                    let id = SearchResultId::Song(track.id.clone());
                    cache.tracks.push(track);
                    id
                }
            };
            cache.library_matches.insert(id.clone());
            if load.seen.insert(id.clone()) {
                load.items.push(id);
            }
        }
        self.cache_browse_results(cache);
    }

    pub(crate) fn library_hit<'a>(&'a self, id: &SearchResultId) -> Option<SearchHit<'a>> {
        match id {
            SearchResultId::Artist(id) => self.library.artist(id).map(SearchHit::artist),
            SearchResultId::Album(id) | SearchResultId::Playlist(id) => {
                self.library.collection(id).map(SearchHit::Collection)
            }
            SearchResultId::Song(id) => {
                let track = self.live.as_ref()?.track(id)?;
                Some(SearchHit::Song(track, &track.id))
            }
            SearchResultId::MusicVideo(_) => None,
        }
    }

    fn demo_library_hits(&self, section: LibrarySection) -> Vec<SearchHit<'_>> {
        match section {
            LibrarySection::RecentlyAdded => self
                .library
                .collections()
                .iter()
                .map(SearchHit::Collection)
                .collect(),
            LibrarySection::Artists => self
                .library
                .artists()
                .iter()
                .map(SearchHit::artist)
                .collect(),
            LibrarySection::Albums => self
                .library
                .collections()
                .iter()
                .filter(|collection| collection.kind == CollectionKind::Album)
                .map(SearchHit::Collection)
                .collect(),
            LibrarySection::Songs => {
                let mut seen = HashSet::new();
                self.library
                    .collections()
                    .iter()
                    .flat_map(|collection| {
                        collection
                            .tracks
                            .iter()
                            .map(|track| SearchHit::Song(track, &collection.id))
                    })
                    .filter(
                        |hit| matches!(hit, SearchHit::Song(track, _) if seen.insert(&track.id)),
                    )
                    .collect()
            }
        }
    }
}

pub(super) fn render(
    app: &CortlandApp,
    section: LibrarySection,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let load = app.library_pages.loads.get(&section);
    let mut hits = if app.is_live() {
        load.into_iter()
            .flat_map(|load| &load.items)
            .filter_map(|id| app.library_hit(id))
            .collect()
    } else {
        app.demo_library_hits(section)
    };
    if section == LibrarySection::Artists && app.is_live() {
        let mut favorites: Vec<_> = app
            .favorite_artists
            .iter()
            .filter(|id| {
                load.is_none_or(|load| !load.seen.contains(&SearchResultId::Artist((*id).clone())))
            })
            .filter_map(|id| app.library.artist(id))
            .collect();
        favorites.sort_by(|left, right| left.name.cmp(&right.name));
        hits.extend(favorites.into_iter().map(SearchHit::artist));
    }
    let loading = app.is_live() && load.is_none_or(|load| load.pending);
    let error = load.and_then(|load| load.error.as_ref());
    let empty = hits.is_empty();
    let mut content = div().flex().flex_col().gap_4().flex_none();
    if !empty {
        content = content.child(if section == LibrarySection::Songs {
            library_song_rows(app, &hits, window, cx)
        } else {
            artwork_grid(
                app,
                section.title(),
                hits,
                section == LibrarySection::RecentlyAdded,
                window,
                cx,
            )
        });
    } else if !loading && error.is_none() && load.is_none_or(|load| load.next.is_none()) {
        content = content
            .text_color(app.theme().text_secondary)
            .child(match section {
                LibrarySection::RecentlyAdded => "No recent additions.",
                LibrarySection::Artists => "No artists in your library.",
                LibrarySection::Albums => "No albums in your library.",
                LibrarySection::Songs => "No songs in your library.",
            });
    }
    if let Some(error) = error {
        content = content.child(app.catalog_error_status(error, cx));
    } else if let Some(load) = load.filter(|load| load.next.is_some()) {
        let theme = app.theme();
        let entity = cx.weak_entity();
        let request = load.request;
        content = content.child(
            div()
                .relative()
                .self_start()
                .when(!load.pending, |footer| {
                    footer.child(viewport_intent(rems(12.), move |cx| {
                        let _ = entity.update(cx, |app, cx| {
                            if app.stage_view == StageView::Library(section)
                                && app.library_pages.loads.get(&section).is_some_and(|load| {
                                    load.request == request && load.error.is_none()
                                })
                            {
                                app.load_more_library(section, cx);
                            }
                        });
                    }))
                })
                .child(
                    Link::new("library-load-more")
                        .text_color(theme.accent_text)
                        .self_start()
                        .flex()
                        .items_center()
                        .gap_2()
                        .disabled(load.pending)
                        .child("Load more")
                        .when(load.pending && !empty, |link| {
                            link.child(sized_loading_indicator(&theme, theme.text_secondary, 0.875))
                        })
                        .on_activate(
                            cx.listener(move |app, _, _, cx| app.load_more_library(section, cx)),
                        ),
                ),
        );
    }
    let Some(request) = load.filter(|_| loading && empty).map(|load| load.request) else {
        return app.browse_page(section.title(), content.into_any_element(), window);
    };
    let opacity = delayed_loading_opacity(
        ElementId::from(("library-loading", request)),
        Duration::from_millis(180),
        app.theme().reduce_motion,
        window,
        cx,
    );
    div()
        .relative()
        .size_full()
        .child(app.browse_page(section.title(), content.into_any_element(), window))
        .when(opacity > 0., |stage| {
            stage.child(centered_loading_indicator(
                &app.theme(),
                "Loading your library",
                opacity,
            ))
        })
        .into_any_element()
}
