use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::{SpringIconButton, icon},
        liquid_glass::{GlassKind, LiquidGlass},
    },
};
use crate::{
    components::loading_indicator::{
        centered_loading_indicator, delayed_loading_opacity, sized_loading_indicator,
    },
    components::viewport_intent::viewport_intent,
    views::search::{SearchHit, artwork_grid, library_song_rows},
};
use cortland_core::{
    CatalogResults, CoreError, CoreResult, LibraryItem, LibraryPage, LibrarySection,
    LibrarySettings, LibrarySortOrder,
};
use gpui_kit::base::{Input, Link};

mod artist_links;

#[derive(Default)]
pub(super) struct LibraryPages {
    links: artist_links::ArtistLinks,
    loads: HashMap<LibrarySection, LibraryLoad>,
    next_request: u64,
    pub(super) filter: Option<Entity<InputState>>,
    query: String,
    selection: Option<HashSet<String>>,
    undo: Option<QueueUndo>,
}

struct QueueUndo {
    before: Arc<Vec<QueuedTrack>>,
    after: std::sync::Weak<Vec<QueuedTrack>>,
    cursor: Option<usize>,
}

impl QueueUndo {
    fn valid(&self, queue: &Arc<Vec<QueuedTrack>>, cursor: Option<usize>) -> bool {
        self.cursor == cursor && self.after.ptr_eq(&Arc::downgrade(queue))
    }
}

#[derive(Default)]
struct LibraryLoad {
    request: u64,
    restarted: bool,
    play_all: Option<PlayAll>,
    pending: bool,
    items: Vec<SearchResultId>,
    sorted: std::collections::BTreeSet<((String, String), usize)>,
    seen: HashSet<SearchResultId>,
    visited: HashSet<String>,
    next: Option<String>,
    error: Option<CoreError>,
}

impl LibraryLoad {
    // A changing library must never trigger an unbounded reload or release a
    // partial Play All. One fresh pass can retain the original queue intent.
    fn restart_after_change(&mut self) -> bool {
        let previous = std::mem::take(self);
        if previous.restarted {
            self.error = Some(CoreError::LibraryChanged);
            return false;
        }
        self.restarted = true;
        self.play_all = previous.play_all;
        true
    }

    // Preserve the current cursor for an explicit retry. A repeated page must
    // never release a pending Play All with a truncated list.
    fn finish_page(&mut self, next: Option<String>) -> bool {
        if let Some(cursor) = next.as_ref()
            && (cursor.is_empty()
                || Some(cursor) == self.next.as_ref()
                || self.visited.contains(cursor))
        {
            self.play_all = None;
            self.error = Some(CoreError::Network("Apple Music returned an invalid library page. Refresh your library to start again.".into()));
            return false;
        }
        self.visited.extend(self.next.take());
        self.next = next;
        true
    }

    fn insert(&mut self, id: SearchResultId) {
        if self.seen.insert(id.clone()) {
            self.items.push(id);
        }
    }
}

#[derive(Clone)]
struct PlayAll {
    selected: Option<String>,
    shuffle: bool,
    generation: u64,
}

fn song_queue(scope: TrackPlayback, hits: &[SearchHit<'_>]) -> Vec<QueuedTrack> {
    collect_queue(
        scope,
        hits.iter().filter_map(|hit| match hit {
            SearchHit::Song(track, _) if hit.playback_id().is_some() => Some(*track),
            _ => None,
        }),
    )
}

fn sort_text(text: &str, ignore_articles: bool) -> String {
    let mut key = crate::metadata::search_key(text.trim());
    if ignore_articles
        && let Some((article, rest)) = key.split_once(char::is_whitespace)
        && matches!(article, "the" | "a" | "an")
        && !rest.trim().is_empty()
    {
        key = rest.trim_start().to_owned();
    }
    key
}

fn sort_key(hit: SearchHit<'_>, settings: &LibrarySettings) -> (String, String) {
    let title = sort_text(hit.title(), settings.ignore_leading_articles);
    if settings.default_sort == LibrarySortOrder::Artist
        && settings.group_compilations
        && let SearchHit::Collection(album) = hit
        && album
            .album_details
            .as_ref()
            .is_some_and(|info| info.compilation)
    {
        ("various artists".into(), title)
    } else if settings.default_sort == LibrarySortOrder::Artist
        && let Some(artist) = hit.creator()
    {
        (sort_text(artist, settings.ignore_leading_articles), title)
    } else {
        (title, String::new())
    }
}

impl CortlandApp {
    pub(crate) fn library_selected(&self, id: &str) -> Option<bool> {
        self.library_pages
            .selection
            .as_ref()
            .map(|set| set.contains(id))
    }

    pub(crate) fn toggle_library_selection(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(selected) = self.library_pages.selection.as_mut() {
            if !selected.remove(id) {
                selected.insert(id.to_owned());
            }
            cx.notify();
        }
    }

    pub(super) fn finish_library_selection(&mut self) {
        self.library_pages.selection = None;
    }

    pub(super) fn selected_songs(&self) -> Vec<String> {
        let Some(set) = &self.library_pages.selection else {
            return Vec::new();
        };
        self.library_hits(LibrarySection::Songs)
            .into_iter()
            .filter_map(|hit| hit.playback_id())
            .filter(|id| set.contains(*id))
            .map(str::to_owned)
            .collect()
    }

    fn queue_selected_songs(&mut self, placement: QueuePlacement, cx: &mut Context<Self>) {
        if self.playback_pending() {
            return;
        }
        let before = self.playback_order.clone();
        if !self.enqueue_track_ids(self.selected_songs(), placement, cx) {
            return;
        }
        self.library_pages.undo = Some(QueueUndo {
            before,
            after: Arc::downgrade(&self.playback_order),
            cursor: self.queue_cursor,
        });
        self.finish_library_selection();
        cx.notify();
    }

    fn undo_library_queue(&mut self, cx: &mut Context<Self>) {
        if !self.playback_pending()
            && let Some(undo) = self.library_pages.undo.take()
            && undo.valid(&self.playback_order, self.queue_cursor)
        {
            self.playback_order = undo.before;
            self.prepare_autoplay(cx);
            self.prepare_playback_boundary();
            cx.notify();
        }
    }

    pub(super) fn reset_library_filter(&mut self) {
        self.finish_library_selection();
        self.library_pages.undo = None;
        self.library_pages.filter = None;
        self.library_pages.query.clear();
        self.cancel_library_play();
    }

    fn library_filter(
        &mut self,
        section: LibrarySection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme();
        let input = self
            .library_pages
            .filter
            .get_or_insert_with(|| {
                let label = crate::labels::FILTER.with(crate::labels::library_title(section));
                let input = cx.new(|cx| {
                    let mut field = InputState::new(window, cx).placeholder(label.clone());
                    field.set_editor_style(theme.search_input_style());
                    field.set_accessibility(
                        InputAccessibility::new(Some(Role::SearchInput))
                            .with_label(Some(label.into())),
                    );
                    field
                });
                cx.subscribe_in(
                    &input,
                    window,
                    move |app, input, event: &InputEvent, window, cx| {
                        if app.library_pages.filter.as_ref() != Some(input) {
                            return;
                        }
                        match event {
                            InputEvent::Change => {
                                app.cancel_library_play();
                                if let Some(set) = app.library_pages.selection.as_mut() {
                                    set.clear();
                                }
                                app.library_pages.query =
                                    crate::metadata::search_key(input.read(cx).value().trim());
                                app.stage_scroll
                                    .set_offset(point(Pixels::ZERO, Pixels::ZERO));
                                if !app.library_pages.query.is_empty()
                                    && app.library_pages.loads.get(&section).is_some_and(|load| {
                                        load.next.is_some() && load.error.is_none()
                                    })
                                {
                                    app.load_more_library(section, cx);
                                }
                                cx.notify();
                            }
                            InputEvent::PressEnter { .. } => app.focus_handle.focus(window, cx),
                            _ => {}
                        }
                    },
                )
                .detach();
                input
            })
            .clone();
        let has_text = !input.read(cx).value().is_empty();
        let (backdrop, id) = self.active_backdrop();
        let rem = window.rem_size();
        let field = input.clone();
        LiquidGlass::new("library-filter", GlassKind::Pill, theme)
            .glass_size(
                f32::from(rems(13.).to_pixels(rem)),
                f32::from(rems(2.).to_pixels(rem)),
            )
            .backdrop(backdrop, id)
            .px_2()
            .gap_2()
            .flex()
            .items_center()
            .cursor_text()
            .on_click(move |_, window, cx| field.update(cx, |field, cx| field.focus(window, cx)))
            .child(icon(
                CortlandIcon::Search,
                rems(0.875).to_pixels(rem),
                theme.text_secondary,
            ))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .overflow_hidden()
                    .text_sm()
                    .child(Input::new(&input)),
            )
            .when(has_text, |bar| {
                bar.child(
                    SpringIconButton::new(
                        "clear-library-filter",
                        CortlandIcon::Close,
                        19.,
                        10.,
                        false,
                        theme.text_muted,
                        theme.accent_soft,
                        theme.row_hover,
                        move |_, window, cx| {
                            cx.stop_propagation();
                            input.update(cx, |input, cx| {
                                input.replace_all("", window, cx);
                                input.focus(window, cx);
                            });
                        },
                    )
                    .tooltip("Clear filter", theme),
                )
            })
            .into_any_element()
    }

    fn library_hits(&self, section: LibrarySection) -> Vec<SearchHit<'_>> {
        let load = self.library_pages.loads.get(&section);
        let mut hits = if self.is_live() {
            load.into_iter()
                .flat_map(|load| {
                    let alphabetical = load.sorted.iter().map(|(_, index)| &load.items[*index]);
                    let original = load.items.iter().skip(load.sorted.len());
                    alphabetical.chain(original)
                })
                .filter_map(|id| self.library_hit(id))
                .collect()
        } else {
            self.demo_library_hits(section)
        };
        if section == LibrarySection::Artists && self.is_live() {
            let mut favorites: Vec<_> = self
                .favorite_artists
                .iter()
                .filter(|id| {
                    load.is_none_or(|load| {
                        !load.seen.contains(&SearchResultId::Artist((*id).clone()))
                    })
                })
                .filter_map(|id| self.library.artist(id))
                .collect();
            favorites.sort_by(|left, right| left.name.cmp(&right.name));
            let has_extras = !favorites.is_empty();
            hits.extend(favorites.into_iter().map(SearchHit::artist));
            if has_extras && self.alphabetical_library(section) {
                hits.sort_by_cached_key(|hit| sort_key(*hit, &self.app_settings().library));
            }
        } else if !self.is_live() && self.alphabetical_library(section) {
            hits.sort_by_cached_key(|hit| sort_key(*hit, &self.app_settings().library));
        }
        SearchHit::link_artists(self, &mut hits);
        if !self.library_pages.query.is_empty() {
            let terms = self
                .library_pages
                .query
                .split_whitespace()
                .collect::<Vec<_>>();
            let mut scratch = String::new();
            hits.retain(|hit| hit.matches(&terms, &mut scratch));
        }
        hits
    }

    pub(super) fn cancel_library_play(&mut self) {
        if let Some(load) = self.library_pages.loads.get_mut(&LibrarySection::Songs) {
            load.play_all = None;
        }
    }

    pub(super) fn library_play_pending(&self) -> bool {
        self.library_pages
            .loads
            .get(&LibrarySection::Songs)
            .is_some_and(|load| load.play_all.is_some())
    }

    pub(super) fn library_song_source(&self) -> cortland_core::PlaybackList {
        let query = self.library_pages.query.trim();
        cortland_core::PlaybackList {
            id: format!("library:songs:{query}"),
            title: if query.is_empty() {
                "Library Songs".into()
            } else {
                format!("Library Songs · {query}")
            },
        }
    }

    pub(super) fn play_library_songs(&mut self, shuffle: bool, cx: &mut Context<Self>) {
        self.start_library_songs(shuffle, None, cx);
    }

    pub(super) fn start_library_songs(
        &mut self,
        shuffle: bool,
        selected: Option<String>,
        cx: &mut Context<Self>,
    ) {
        if self.stage_view != StageView::Library(LibrarySection::Songs)
            || !self.can_play_queue()
            || self.playback_pending()
        {
            return;
        }
        let generation = self.queue_generation();
        if let Some(load) = self.library_pages.loads.get_mut(&LibrarySection::Songs)
            && (load.pending || load.next.is_some() || load.error.is_some())
        {
            load.play_all = Some(PlayAll {
                selected,
                shuffle,
                generation,
            });
            self.load_more_library(LibrarySection::Songs, cx);
            cx.notify();
            return;
        }
        let queue = song_queue(
            self.track_playback(),
            &self.library_hits(LibrarySection::Songs),
        );
        if queue.is_empty() {
            self.playback_error = Some("No songs in your library are available to play.".into());
            cx.notify();
            return;
        }
        let current = match selected {
            Some(id) => {
                let Some(row) = queue.iter().find(|row| row.id == id) else {
                    return;
                };
                Some(row.source_index)
            }
            None => None,
        };
        self.playback.shuffle = shuffle;
        self.play_list(queue, self.library_song_source(), current, cx);
    }

    fn alphabetical_library(&self, section: LibrarySection) -> bool {
        section != LibrarySection::RecentlyAdded
            && self.app_settings().library.default_sort != LibrarySortOrder::RecentlyAdded
    }

    pub(super) fn reorder_library(&mut self, cx: &mut Context<Self>) {
        for section in [
            LibrarySection::Albums,
            LibrarySection::Artists,
            LibrarySection::Songs,
        ] {
            if let Some(load) = self.library_pages.loads.get_mut(&section) {
                load.sorted.clear();
            }
            self.order_library_page(section, cx);
        }
    }

    fn order_library_page(&mut self, section: LibrarySection, cx: &mut Context<Self>) {
        let Some(load) = self.library_pages.loads.get(&section) else {
            return;
        };
        let sorted = self.alphabetical_library(section);
        let more = (sorted || !self.library_pages.query.is_empty())
            && load.next.is_some()
            && load.error.is_none()
            && self.stage_view == StageView::Library(section);
        if sorted {
            let added = (load.sorted.len()..load.items.len())
                .map(|index| {
                    let key = self
                        .library_hit(&load.items[index])
                        .map(|hit| sort_key(hit, &self.app_settings().library))
                        .unwrap_or_default();
                    (key, index)
                })
                .collect::<Vec<_>>();
            self.library_pages
                .loads
                .get_mut(&section)
                .unwrap()
                .sorted
                .extend(added);
        }
        if more {
            self.load_more_library(section, cx);
        }
    }

    pub(super) fn library_requested(&self, section: LibrarySection) -> bool {
        self.library_pages.loads.contains_key(&section)
    }

    pub(super) fn load_library_section(&mut self, section: LibrarySection, cx: &mut Context<Self>) {
        if !self.is_live() {
            return;
        }
        if let Some(load) = self.library_pages.loads.get(&section) {
            if self.alphabetical_library(section) && load.next.is_some() && load.error.is_none() {
                self.load_more_library(section, cx);
            }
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
        self.catalog_request_progressively(
            cx,
            None,
            move |provider, preview| {
                provider.fetch_library_page_progressively(section, cursor.as_deref(), preview)
            },
            move |app, page, cx| app.apply_library_page(section, request, Ok(page), false, cx),
            move |app, result, cx| app.apply_library_page(section, request, result, true, cx),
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
        self.finish_library_selection();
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
        complete: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(load) = self.library_pages.loads.get_mut(&section) else {
            return;
        };
        if load.request != request || !load.pending {
            return;
        }
        load.pending = !complete;
        let LibraryPage { items, next } = match result {
            Ok(page) => page,
            Err(CoreError::LibraryChanged) => {
                if let Some(live) = self.live.as_mut() {
                    live.discard_library_rows(&load.items);
                }
                for id in &load.items {
                    self.added_items.remove(id);
                }
                if self.stage_view != StageView::Library(section) {
                    self.library_pages.loads.remove(&section);
                    return;
                }
                let restart = load.restart_after_change();
                if section == LibrarySection::Songs {
                    self.finish_library_selection();
                }
                if restart {
                    self.load_more_library(section, cx);
                }
                return;
            }
            Err(error) => {
                load.play_all = None;
                load.error = Some(error);
                return;
            }
        };
        // Only the completed response can advance pagination or release a queued Play All.
        if complete && !load.finish_page(next) {
            return;
        }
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
                LibraryItem::Artist { artist, favorite } => {
                    if favorite {
                        self.favorite_artists.insert(artist.id.clone());
                    }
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
            load.insert(id);
        }
        let play = if complete { load.play_all.take() } else { None };
        self.cache_browse_results(cache);
        self.order_library_page(section, cx);
        if let Some(play) = play
            && play.generation == self.queue_generation()
        {
            self.start_library_songs(play.shuffle, play.selected, cx);
        }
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
    app: &mut CortlandApp,
    section: LibrarySection,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let filter = app.library_filter(section, window, cx);
    let load = app.library_pages.loads.get(&section);
    let hits = app.library_hits(section);
    let loading = app.is_live() && load.is_none_or(|load| load.pending);
    let error = load.and_then(|load| load.error.as_ref());
    let empty = hits.is_empty();
    let mut actions = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap_3()
        .child(filter);
    if section == LibrarySection::Songs && !empty && !app.library_play_pending() {
        use crate::components::settings_controls::{
            SelectOption, SettingsActionButton, SettingsSelect,
        };
        let theme = app.theme();
        let selecting = app.library_pages.selection.is_some();
        actions = actions.child(SettingsActionButton::new(
            "songs-select",
            if selecting { "Cancel" } else { "Select" },
            theme,
            cx.listener(|app, _, _, cx| {
                app.library_pages.selection = if app.library_pages.selection.is_some() {
                    None
                } else {
                    Some(HashSet::new())
                };
                cx.notify();
            }),
        ));
        if let Some(selected) = &app.library_pages.selection {
            actions = actions.child(
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child(format!("{} selected", selected.len())),
            );
            if app.can_play_queue() {
                let can_queue = selected.iter().any(|id| app.supports_song_id(id));
                for (label, placement) in [
                    (crate::labels::PLAY_NEXT.text(), QueuePlacement::Next),
                    (crate::labels::ENQUEUE.text(), QueuePlacement::Append),
                ] {
                    actions = actions.child(
                        SettingsActionButton::new(
                            format!("songs-{label}"),
                            label,
                            theme,
                            cx.listener(move |app, _, _, cx| {
                                app.queue_selected_songs(placement, cx)
                            }),
                        )
                        .disabled(!can_queue || app.playback_pending()),
                    );
                }
            }
            if app.can_create_playlist() {
                let options = std::iter::once(SelectOption::new(
                    "new",
                    format!("{}…", crate::labels::NEW_PLAYLIST.text()),
                ))
                .chain(
                    app.available_playlist_destinations()
                        .map(|item| SelectOption::new(item.id.clone(), item.title.clone())),
                )
                .collect();
                let entity = cx.weak_entity();
                actions = actions.child(
                    SettingsSelect::new(
                        "bulk-playlist",
                        crate::labels::ADD_PLAYLIST.text(),
                        options,
                        theme,
                        move |value, window, cx| {
                            let _ = entity.update(cx, |app, cx| {
                                let tracks: Vec<_> = app
                                    .selected_songs()
                                    .into_iter()
                                    .map(SearchResultId::Song)
                                    .collect();
                                if tracks.is_empty() {
                                    return;
                                }
                                if value.as_ref() == "new" {
                                    app.open_new_playlist(tracks, window, cx);
                                } else {
                                    app.append_selection(value.to_string(), tracks, window, cx);
                                }
                            });
                        },
                    )
                    .disabled(selected.is_empty()),
                );
            }
        } else if app.can_play_queue() {
            if app
                .library_pages
                .undo
                .as_ref()
                .is_some_and(|undo| undo.valid(&app.playback_order, app.queue_cursor))
            {
                actions = actions.child(
                    SettingsActionButton::new(
                        "songs-undo",
                        "Undo Queue Addition",
                        theme,
                        cx.listener(|app, _, _, cx| app.undo_library_queue(cx)),
                    )
                    .disabled(app.playback_pending()),
                );
            }
            let can_play = app.track_playback() == TrackPlayback::Standard
                || loading
                || load.is_some_and(|l| l.next.is_some())
                || hits
                    .iter()
                    .any(|hit| matches!(hit, SearchHit::Song(song, _) if app.can_play_song(song)));
            for (label, shuffle) in [
                (crate::labels::PLAY_ALL.text(), false),
                (crate::labels::SHUFFLE.text(), true),
            ] {
                let (link, _) = crate::views::search::result_link(
                    format!("library-{label}").into(),
                    app.theme(),
                    false,
                    None,
                    window,
                    move |app, _, cx| app.play_library_songs(shuffle, cx),
                    cx,
                );
                actions = actions.child(
                    link.accessibility_label(label)
                        .disabled(!app.can_play_queue() || !can_play || app.playback_pending())
                        .child(
                            div()
                                .px_2()
                                .py_1()
                                .text_sm()
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(app.theme().accent_text)
                                .child(label),
                        ),
                );
            }
        }
    }
    let mut content = div().flex().flex_col().gap_4().flex_none().child(actions);
    if section == LibrarySection::Songs && app.library_play_pending() {
        content = content.child(
            Link::new("cancel-library-play")
                .self_start()
                .flex()
                .items_center()
                .gap_2()
                .text_color(app.theme().accent_text)
                .child(sized_loading_indicator(
                    &app.theme(),
                    app.theme().text_secondary,
                    0.875,
                ))
                .child("Cancel loading songs for playback")
                .on_activate(cx.listener(|app, _, _, cx| {
                    app.cancel_library_play();
                    cx.notify();
                })),
        );
    }
    if !empty {
        content = content.child(if section == LibrarySection::Songs {
            library_song_rows(
                app,
                app.library_pages.selection.is_some(),
                &hits,
                window,
                cx,
            )
        } else {
            artwork_grid(
                app,
                crate::labels::library_title(section),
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
                _ if !app.library_pages.query.is_empty() => crate::labels::NO_MATCHES.text(),
                LibrarySection::RecentlyAdded => crate::labels::NO_ADDITIONS.text(),
                LibrarySection::Artists => crate::labels::NO_ARTISTS.text(),
                LibrarySection::Albums => crate::labels::NO_ALBUMS.text(),
                LibrarySection::Songs => crate::labels::NO_SONGS.text(),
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
        return app.browse_page(
            crate::labels::library_title(section),
            content.into_any_element(),
            window,
        );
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
        .child(app.browse_page(
            crate::labels::library_title(section),
            content.into_any_element(),
            window,
        ))
        .when(opacity > 0., |stage| {
            stage.child(centered_loading_indicator(
                &app.theme(),
                "Loading your library",
                opacity,
            ))
        })
        .into_any_element()
}

#[cfg(test)]
mod tests {
    use super::{
        LibrarySettings, LibrarySortOrder, SearchHit, sample_library, sort_key, sort_text,
    };

    #[test]
    fn queue_undo_rejects_cursor_changes_and_in_place_edits() {
        use std::sync::Arc;
        let mut queue = Arc::new(Vec::new());
        let undo = super::QueueUndo {
            before: Arc::default(),
            after: Arc::downgrade(&queue),
            cursor: None,
        };
        assert!(undo.valid(&queue, None));
        assert!(!undo.valid(&queue, Some(0)));
        Arc::make_mut(&mut queue).clear();
        assert!(!undo.valid(&queue, None));
    }

    #[test]
    fn play_all_keeps_display_order_and_skips_unavailable_imports() {
        let sample = sample_library();
        let mut track = sample.collections()[0].tracks[0].clone();
        let mut imported = track.clone();
        imported.id = "i.local".into();
        let mut upload = imported.clone();
        upload.id = "i.upload".into();
        upload.cloud_upload = true;
        track.id = "42".into();
        let mut second = track.clone();
        second.id = "12".into();
        let queue = super::song_queue(
            super::TrackPlayback::Standard,
            &[
                SearchHit::Song(&track, ""),
                SearchHit::Song(&imported, ""),
                SearchHit::Song(&second, ""),
                SearchHit::Song(&upload, ""),
            ],
        );
        assert_eq!(
            queue
                .iter()
                .map(|entry| (entry.id.as_str(), entry.source_index))
                .collect::<Vec<_>>(),
            [("42", 0), ("12", 1), ("i.upload", 2)]
        );
    }

    #[test]
    fn articles_require_whole_words_and_a_remaining_title() {
        assert_eq!(sort_text("  THE   Beatles", true), "beatles");
        assert_eq!(sort_text("An Ending", true), "ending");
        assert_eq!(sort_text("A Song", false), "a song");
        assert_eq!(sort_text("The", true), "the");
        assert_eq!(sort_text("Therapy", true), "therapy");
    }

    #[test]
    fn changed_library_restarts_once_without_releasing_partial_shuffle() {
        use super::{CoreError, LibraryLoad, PlayAll, SearchResultId};
        let mut load = LibraryLoad {
            request: 17,
            pending: true,
            play_all: Some(PlayAll {
                selected: Some("chosen".into()),
                shuffle: true,
                generation: 4,
            }),
            ..Default::default()
        };
        load.insert(SearchResultId::Song("stale".into()));
        load.sorted.insert((("artist".into(), "title".into()), 0));
        assert!(load.finish_page(Some("a".into())));
        assert!(load.finish_page(Some("b".into())));
        assert!(load.restart_after_change());
        assert!(load.items.is_empty() && load.seen.is_empty() && load.sorted.is_empty());
        assert!(load.next.is_none() && load.visited.is_empty() && !load.pending);
        assert_eq!(load.request, 0);
        assert!(matches!(
            load.play_all,
            Some(PlayAll {
                selected: Some(ref selected),
                shuffle: true,
                generation: 4
            }) if selected == "chosen"
        ));
        assert!(load.finish_page(Some("a".into())));
        assert!(!load.restart_after_change());
        assert!(load.play_all.is_none() && load.next.is_none());
        assert!(matches!(load.error, Some(CoreError::LibraryChanged)));
        assert!(load.error.unwrap().can_retry_read());
    }

    #[test]
    fn paged_library_keeps_first_occurrences_and_recovers_from_cursor_cycles() {
        use super::{LibraryLoad, PlayAll, SearchResultId};
        let mut load = LibraryLoad {
            play_all: Some(PlayAll {
                selected: None,
                shuffle: true,
                generation: 1,
            }),
            ..Default::default()
        };
        for page in 0..1000 {
            assert!(load.finish_page(Some(format!("page-{}", page + 1))));
            // One repeated song at each page boundary simulates a concurrent insertion.
            for id in (page * 100_u32).saturating_sub(1)..(page + 1) * 100 {
                load.insert(SearchResultId::Song(id.to_string()));
            }
        }
        assert_eq!(load.items.len(), 100_000);
        assert!(
            load.items
                .iter()
                .enumerate()
                .all(|(i, id)| matches!(id,SearchResultId::Song(song) if *song == i.to_string()))
        );
        assert!(load.play_all.is_some());
        assert!(!load.finish_page(Some("page-14".into())));
        assert!(load.play_all.is_none());
        assert!(load.error.is_some());
        assert_eq!(load.next.as_deref(), Some("page-1000"));
        load.error = None;
        assert!(load.finish_page(None));
        assert!(load.next.is_none());
    }

    #[test]
    fn compilation_grouping_only_changes_the_album_artist_sort_key() {
        let mut album = sample_library().collections()[0].clone();
        album.subtitle = "The Band".into();
        album.title = "A Record".into();
        album.album_details = Some(Box::new(cortland_core::model::AlbumDetails {
            compilation: true,
            ..Default::default()
        }));
        let mut settings = LibrarySettings {
            default_sort: LibrarySortOrder::Artist,
            ..Default::default()
        };
        let hit = SearchHit::Collection(&album);
        assert_eq!(
            sort_key(hit, &settings),
            ("various artists".into(), "record".into())
        );
        settings.group_compilations = false;
        assert_eq!(sort_key(hit, &settings), ("band".into(), "record".into()));
        settings.default_sort = LibrarySortOrder::Title;
        settings.group_compilations = true;
        assert_eq!(sort_key(hit, &settings), ("record".into(), String::new()));
    }

    #[test]
    fn artist_sort_uses_title_to_break_ties() {
        let sample = sample_library();
        let mut song = sample.collections()[0].tracks[0].clone();
        song.artist = "The Band".into();
        song.title = "A Song".into();
        let settings = LibrarySettings {
            default_sort: LibrarySortOrder::Artist,
            ..Default::default()
        };
        assert_eq!(
            sort_key(SearchHit::Song(&song, ""), &settings),
            ("band".into(), "song".into())
        );
    }
}
