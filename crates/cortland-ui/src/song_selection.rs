//! Multi-selection for song lists, and the actions that apply to a whole
//! selection. One list owns the selection at a time.
use super::*;
use crate::{
    components::item_menu::{MenuAction, MenuRow, MenuSubject, MenuTarget, subject_menu_trigger},
    metadata::{METADATA, Unit},
};
use cortland_core::{PlaybackList, Selection, SelectionGesture, traits::LibraryRating};
use gpui_kit::ClipboardItem;
use song_drag::SongDragSource;
use song_edits::PlaylistInsert;

const SELECT_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SongScope {
    Collection(String),
    Library,
    Artist(String),
    Search,
    /// Upcoming songs in one generation of the queue.
    Queue(u64),
}

/// One occurrence in a list. Duplicate songs differ by index. In the queue the
/// index is the occurrence ID, which survives reordering.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct SongRow {
    pub(crate) index: usize,
    pub(crate) id: String,
}

impl SongRow {
    pub(crate) fn new(index: usize, id: &str) -> Self {
        Self {
            index,
            id: id.to_owned(),
        }
    }

    /// Lists without duplicates identify rows by song, since later pages can
    /// sort new songs above the selection.
    pub(crate) fn unique(id: &str) -> Self {
        Self::new(0, id)
    }
}

#[derive(Default)]
pub(super) struct SongSelection {
    scope: Option<SongScope>,
    rows: Selection<SongRow>,
    /// Plain clicks toggle rows while the list shows checkmarks.
    picking: bool,
}

impl MenuTarget {
    /// The list row this menu was opened from.
    pub(crate) fn song_row(&self) -> Option<(SongScope, SongRow)> {
        let SearchResultId::Song(id) = &self.item else {
            return None;
        };
        if let Some((collection, index)) = &self.collection_row {
            return Some((
                SongScope::Collection(collection.clone()),
                SongRow::new(*index, id),
            ));
        }
        if let Some((generation, occurrence)) = self.queue_row {
            return Some((SongScope::Queue(generation), SongRow::new(occurrence, id)));
        }
        match self.song_origin.as_ref()? {
            SongOrigin::Library => Some((SongScope::Library, SongRow::unique(id))),
            SongOrigin::Artist(artist, index) => {
                Some((SongScope::Artist(artist.clone()), SongRow::new(*index, id)))
            }
            SongOrigin::Search => Some((SongScope::Search, SongRow::unique(id))),
            SongOrigin::Shelf(..) => None,
        }
    }
}

type PlayHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Selection, dragging and the item menu for one row of a song list.
#[derive(Clone)]
pub(crate) struct SongRowLink {
    source: SongDragSource,
    app: WeakEntity<CortlandApp>,
    selected: bool,
    dragged: bool,
    /// Whether this row and the one above or below it are both selected.
    joined: [bool; 2],
}

pub(crate) struct SongRowLook {
    tint: Hsla,
    pub(crate) opacity: f32,
    /// How far the tint has merged with the selected rows above and below.
    joined: [f32; 2],
}

impl SongRowLook {
    /// The selection tint, laid under a row's content. Neighboring selected rows
    /// share one shape: `spacing` is the space below the row, filled when they join.
    pub(crate) fn tint(&self, radius: Pixels, spacing: Pixels) -> Div {
        let [above, below] = self.joined;
        div()
            .absolute()
            .left_0()
            .right_0()
            .top_0()
            .bottom(-spacing * below)
            .rounded_t(radius * (1. - above))
            .rounded_b(radius * (1. - below))
            .bg(self.tint)
    }

    /// The opacity of the line under a row. Joined rows have none between them.
    pub(crate) fn divider(&self) -> f32 {
        1. - self.joined[1]
    }
}

impl SongRowLink {
    pub(crate) fn new(
        app: &CortlandApp,
        target: MenuTarget,
        entity: WeakEntity<CortlandApp>,
    ) -> Self {
        let row = target.song_row();
        let state = |check: fn(&CortlandApp, &SongScope, &SongRow) -> bool| {
            row.as_ref()
                .is_some_and(|(scope, row)| check(app, scope, row))
        };
        Self {
            selected: state(CortlandApp::song_selected),
            dragged: state(CortlandApp::song_row_dragged),
            joined: [false; 2],
            source: SongDragSource::Item(Rc::new(target)),
            app: entity,
        }
    }

    pub(crate) fn autoplay(
        app: &CortlandApp,
        id: &str,
        revision: u64,
        occurrence: usize,
        entity: WeakEntity<CortlandApp>,
    ) -> Self {
        Self {
            source: SongDragSource::Autoplay {
                revision,
                occurrence,
                target: Rc::new(MenuTarget::song(id)),
            },
            app: entity,
            selected: false,
            dragged: app.autoplay_row_dragged(occurrence),
            joined: [false; 2],
        }
    }

    /// Name the rows touching this one above and below, so their selection can merge.
    pub(crate) fn between(mut self, app: &CortlandApp, neighbors: [Option<SongRow>; 2]) -> Self {
        if self.selected
            && let SongDragSource::Item(target) = &self.source
            && let Some((scope, _)) = target.song_row()
        {
            self.joined =
                neighbors.map(|row| row.is_some_and(|row| app.song_selected(&scope, &row)));
        }
        self
    }

    /// How selecting or lifting the row changes it.
    pub(crate) fn look(
        &self,
        id: impl Into<ElementId>,
        theme: &CortlandTheme,
        window: &mut Window,
        cx: &mut App,
    ) -> SongRowLook {
        let id = id.into();
        let selected = spring(
            (id.clone(), "selected"),
            f32::from(self.selected),
            SELECT_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let mut join = |side: &'static str, joined: bool| {
            spring(
                (id.clone(), side),
                f32::from(joined),
                SELECT_SPRING.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0., 1.)
        };
        let joined = [
            join("joined-above", self.joined[0]),
            join("joined-below", self.joined[1]),
        ];
        SongRowLook {
            joined,
            tint: theme.accent_soft.alpha(theme.accent_soft.a * selected),
            opacity: song_drag::dragged_row_opacity(id, self.dragged, theme, window, cx),
        }
    }

    /// Modified clicks edit the selection. Any other click plays the row.
    pub(crate) fn bind<E: StatefulInteractiveElement>(
        self,
        row: E,
        play: Option<PlayHandler>,
    ) -> E {
        let (SongDragSource::Item(target) | SongDragSource::Autoplay { target, .. }) =
            self.source.clone();
        let app = self.app.clone();
        let click_target = target.clone();
        let row = row
            .aria_selected(self.selected)
            .on_mouse_down(
                MouseButton::Right,
                subject_menu_trigger(self.app.clone(), MenuSubject::Item(target)),
            )
            .on_click(move |event, window, cx| {
                let edited = app
                    .update(cx, |app, cx| {
                        app.click_selects(&click_target, event.modifiers(), window, cx)
                    })
                    .unwrap_or(true);
                if !edited && let Some(play) = &play {
                    play(event, window, cx);
                }
            });
        song_drag::draggable_songs(row, self.source, self.app)
    }
}

impl CortlandApp {
    /// Returns true when a click on this item edited the selection instead of activating it.
    pub(crate) fn click_selects(
        &mut self,
        target: &MenuTarget,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        target
            .song_row()
            .is_some_and(|(scope, row)| self.select_song_row(&scope, &row, modifiers, window, cx))
    }

    pub(crate) fn song_selected(&self, scope: &SongScope, row: &SongRow) -> bool {
        self.song_selection.scope.as_ref() == Some(scope) && self.song_selection.rows.contains(row)
    }

    /// Whether Escape has a selection or checkmarks to clear.
    pub(super) fn has_song_selection(&self) -> bool {
        self.song_selection.picking || !self.song_selection.rows.is_empty()
    }

    pub(crate) fn has_selected_songs(&self) -> bool {
        !self.song_selection.rows.is_empty()
    }

    pub(crate) fn picking_songs(&self) -> bool {
        self.song_selection.picking
    }

    pub(super) fn toggle_song_picking(&mut self, scope: SongScope, cx: &mut Context<Self>) {
        let picking = !self.song_selection.picking;
        self.song_selection = SongSelection::default();
        if picking {
            self.song_selection.scope = Some(scope);
            self.song_selection.picking = true;
        }
        cx.notify();
    }

    pub(super) fn clear_song_selection(&mut self) {
        self.song_selection = SongSelection::default();
    }

    /// The queue stays on screen when the page changes. Other lists don't.
    pub(super) fn clear_page_selection(&mut self) {
        if !matches!(self.song_selection.scope, Some(SongScope::Queue(_))) {
            self.clear_song_selection();
        }
    }

    /// Clear rows but stay in checkmark mode, as after filtering the list.
    pub(super) fn deselect_songs(&mut self) {
        self.song_selection.rows.clear();
    }

    /// Returns true when a click edits the selection instead of activating the row.
    fn select_song_row(
        &mut self,
        scope: &SongScope,
        row: &SongRow,
        modifiers: Modifiers,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let picking =
            self.song_selection.picking && self.song_selection.scope.as_ref() == Some(scope);
        let gesture = if modifiers.shift {
            SelectionGesture::Extend
        } else if modifiers.secondary(cx) || picking {
            SelectionGesture::Toggle
        } else {
            if !self.song_selection.rows.is_empty() {
                self.clear_song_selection();
                cx.notify();
            }
            return false;
        };
        self.enter_scope(scope);
        let order = self.scope_rows(scope);
        self.song_selection.rows.apply(row.clone(), gesture, &order);
        self.focus_handle.focus(window, cx);
        cx.notify();
        true
    }

    fn enter_scope(&mut self, scope: &SongScope) {
        if self.song_selection.scope.as_ref() != Some(scope) {
            self.song_selection = SongSelection {
                scope: Some(scope.clone()),
                ..SongSelection::default()
            };
        }
    }

    fn scope_rows(&self, scope: &SongScope) -> Vec<SongRow> {
        match scope {
            SongScope::Collection(id) => {
                self.library
                    .collection(id)
                    .map_or_else(Vec::new, |collection| {
                        collection
                            .tracks
                            .iter()
                            .enumerate()
                            .map(|(index, track)| SongRow::new(index, &track.id))
                            .collect()
                    })
            }
            SongScope::Library => self
                .library_song_ids()
                .iter()
                .map(|id| SongRow::unique(id))
                .collect(),
            SongScope::Search => crate::views::search::search_song_ids(self)
                .iter()
                .map(|id| SongRow::unique(id))
                .collect(),
            SongScope::Artist(id) => self.library.artist(id).map_or_else(Vec::new, |artist| {
                artist
                    .top_songs
                    .iter()
                    .enumerate()
                    .map(|(index, song)| SongRow::new(index, song.playback_id()))
                    .collect()
            }),
            SongScope::Queue(generation) if *generation == self.queue_generation => self
                .upcoming_queue_entries()
                .map(|(entry, _)| SongRow::new(entry.source_index, &entry.id))
                .collect(),
            SongScope::Queue(_) => Vec::new(),
        }
    }

    /// The selected rows that still exist, in display order.
    pub(crate) fn selected_songs(&self) -> Option<(SongScope, Vec<SongRow>)> {
        let scope = self.song_selection.scope.as_ref()?;
        if self.song_selection.rows.is_empty() {
            return None;
        }
        let rows = self.song_selection.rows.ordered(&self.scope_rows(scope));
        (!rows.is_empty()).then(|| (scope.clone(), rows))
    }

    /// The list a keyboard selection starts in.
    fn default_song_scope(&self) -> Option<SongScope> {
        if let Some(scope) = &self.song_selection.scope {
            return Some(scope.clone());
        }
        match self.stage_view {
            StageView::Collection => Some(SongScope::Collection(self.active_collection_id.clone())),
            StageView::Library(LibrarySection::Songs) => Some(SongScope::Library),
            StageView::TopSongs => Some(SongScope::Artist(self.active_artist_id.clone())),
            StageView::SearchSection(SearchSection::Songs) => Some(SongScope::Search),
            _ => None,
        }
    }

    pub(super) fn select_all_songs(&mut self, cx: &mut Context<Self>) {
        let Some(scope) = self.default_song_scope() else {
            return;
        };
        let order = self.scope_rows(&scope);
        if order.is_empty() {
            return;
        }
        self.enter_scope(&scope);
        self.song_selection.rows.select_all(&order);
        cx.notify();
    }

    fn step_song_selection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let Some(scope) = self.default_song_scope() else {
            return;
        };
        let order = self.scope_rows(&scope);
        self.enter_scope(&scope);
        let row = self.song_selection.rows.step(forward, &order);
        self.reveal_song_row(&scope, row);
        cx.notify();
    }

    fn reveal_song_row(&self, scope: &SongScope, row: Option<SongRow>) {
        if let SongScope::Collection(id) = scope
            && *id == self.active_collection_id
            && self.stage_view == StageView::Collection
            && let Some(row) = row
        {
            self.track_jump.replace(Some(TrackJump {
                id: row.id,
                isrc: None,
                source_index: Some(row.index),
            }));
        }
    }

    pub(super) fn song_row_track(&self, scope: &SongScope, row: &SongRow) -> Option<Track> {
        self.library_track(&row.id).cloned().or_else(|| {
            let SongScope::Artist(artist) = scope else {
                return None;
            };
            let song = self.library.artist(artist)?.top_songs.get(row.index)?;
            self.artist_song_metadata(artist, song)
        })
    }

    /// Queue entries look songs up by ID, including ones known only from an artist page.
    pub(super) fn remember_song_rows(&mut self, scope: &SongScope, rows: &[SongRow]) {
        for row in rows {
            if self.library_track(&row.id).is_none()
                && let Some(track) = self.song_row_track(scope, row)
            {
                self.queued_track_details.insert(row.id.clone(), track);
            }
        }
    }

    pub(super) fn playable_rows(&self, scope: &SongScope, rows: &[SongRow]) -> Vec<String> {
        rows.iter()
            .filter(|row| {
                self.library_track(&row.id).map_or_else(
                    || {
                        self.song_row_track(scope, row)
                            .is_some_and(|track| self.can_play_song(&track))
                    },
                    |track| self.can_play_song(track),
                )
            })
            .map(|row| row.id.clone())
            .collect()
    }

    pub(super) fn can_remove_song_rows(&self, scope: &SongScope) -> bool {
        match scope {
            SongScope::Collection(id) => self.can_remove_playlist_rows(id),
            SongScope::Queue(generation) => {
                *generation == self.queue_generation && !self.playback_pending()
            }
            _ => false,
        }
    }

    pub(super) fn remove_song_rows(
        &mut self,
        scope: &SongScope,
        rows: &[SongRow],
        cx: &mut Context<Self>,
    ) {
        if !self.can_remove_song_rows(scope) {
            if let SongScope::Collection(id) = scope
                && self
                    .library
                    .collection(id)
                    .is_some_and(|playlist| self.playlist_can_edit(playlist))
            {
                self.playback_error = Some(crate::labels::dialogs::BUSY.text().into());
                cx.notify();
            }
            return;
        }
        let count = METADATA.count(Unit::Song, rows.len() as u64);
        match scope {
            SongScope::Collection(id) => {
                let Some(playlist) = self.library.collection(id) else {
                    return;
                };
                // Menus and drags can outlive a refresh. Never remove a row that changed.
                if rows.iter().any(|row| {
                    playlist
                        .tracks
                        .get(row.index)
                        .is_none_or(|track| track.id != row.id)
                }) {
                    self.playback_error =
                        Some(crate::labels::PLAYLIST_CHANGED.with(&playlist.title).into());
                    cx.notify();
                    return;
                }
                let removed: HashSet<_> = rows.iter().map(|row| row.index).collect();
                let order: Vec<_> = (0..playlist.tracks.len())
                    .filter(|index| !removed.contains(index))
                    .collect();
                let notice = crate::labels::REMOVED_FROM.with_pair(&count, &playlist.title);
                self.arrange_playlist(id, &order, notice, cx);
            }
            SongScope::Queue(generation) => {
                let occurrences: Vec<_> = rows.iter().map(|row| row.index).collect();
                if self.remove_upcoming_tracks(*generation, &occurrences, cx) {
                    self.show_edit_notice(
                        crate::labels::QUEUE_REMOVED.with(&count),
                        Some(song_edits::Direction::Undo),
                        cx,
                    );
                }
            }
            _ => {}
        }
        if self.song_selection.scope.as_ref() == Some(scope) {
            self.clear_song_selection();
        }
        cx.notify();
    }

    /// Move playlist rows into the gap above row `before`.
    pub(super) fn move_playlist_rows(
        &mut self,
        id: &str,
        rows: &[SongRow],
        before: usize,
        cx: &mut Context<Self>,
    ) {
        if !self.can_reorder_playlist(id) {
            return;
        }
        let Some(playlist) = self.library.collection(id) else {
            return;
        };
        if rows.iter().any(|row| {
            playlist
                .tracks
                .get(row.index)
                .is_none_or(|track| track.id != row.id)
        }) {
            return;
        }
        let picked: Vec<_> = rows.iter().map(|row| row.index).collect();
        let Some(order) = cortland_core::move_block(playlist.tracks.len(), &picked, before) else {
            return;
        };
        let notice = crate::labels::PLAYLIST_REORDERED.with(&playlist.title);
        if self.arrange_playlist(id, &order, notice, cx) {
            let scope = SongScope::Collection(id.to_owned());
            // The selection follows its songs to their new rows.
            if self.song_selection.scope.as_ref() == Some(&scope) {
                let moved: HashSet<_> = picked.into_iter().collect();
                let rows = order
                    .iter()
                    .enumerate()
                    .filter(|(_, old)| moved.contains(old))
                    .filter_map(|(index, _)| {
                        let track = self.library.collection(id)?.tracks.get(index)?;
                        Some(SongRow::new(index, &track.id))
                    })
                    .collect::<Vec<_>>();
                self.song_selection.rows.replace(rows);
            }
        }
    }

    /// Move the selection one place up or down.
    fn nudge_selected_songs(&mut self, down: bool, cx: &mut Context<Self>) {
        let Some((scope, rows)) = self.selected_songs() else {
            return;
        };
        let order = self.scope_rows(&scope);
        let position = |row: &SongRow| order.iter().position(|candidate| candidate == row);
        let Some((first, last)) = rows
            .first()
            .and_then(position)
            .zip(rows.last().and_then(position))
        else {
            return;
        };
        let before = if down {
            last + 2
        } else {
            first.saturating_sub(1)
        };
        match &scope {
            SongScope::Collection(id) => {
                self.move_playlist_rows(id, &rows, before, cx);
                let moved = self.selected_songs().map(|(_, rows)| rows);
                let edge = moved.and_then(|rows| {
                    if down {
                        rows.last().cloned()
                    } else {
                        rows.first().cloned()
                    }
                });
                self.reveal_song_row(&scope, edge);
            }
            SongScope::Queue(generation) => {
                let occurrences: Vec<_> = rows.iter().map(|row| row.index).collect();
                let before = order.get(before).map(|row| row.index);
                self.move_upcoming_tracks(*generation, &occurrences, before, cx);
            }
            _ => {}
        }
    }

    fn play_song_rows(&mut self, scope: &SongScope, rows: &[SongRow], cx: &mut Context<Self>) {
        if self.playback_pending() || !self.can_play_queue() {
            return;
        }
        if let (SongScope::Queue(generation), Some(row)) = (scope, rows.first()) {
            if self
                .upcoming_occurrence_position(*generation, row.index)
                .is_some()
            {
                self.play_queue_entry(row.index, &row.id, cx);
            }
            return;
        }
        if let (SongScope::Collection(id), [row]) = (scope, rows) {
            self.play_collection_track(id, row.index, cx);
            return;
        }
        self.remember_song_rows(scope, rows);
        let ids = self.playable_rows(scope, rows);
        let source = PlaybackList {
            id: format!("selection:{}", self.queue_generation.wrapping_add(1)),
            title: METADATA.count(Unit::Song, ids.len() as u64),
        };
        let queue = ids
            .into_iter()
            .enumerate()
            .map(|(source_index, id)| QueuedTrack {
                id,
                source_index,
                placement: None,
            })
            .collect();
        self.play_list(queue, source, None, cx);
    }

    pub(super) fn enqueue_song_rows(
        &mut self,
        scope: &SongScope,
        rows: &[SongRow],
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        if self.can_queue_from_menu() {
            self.remember_song_rows(scope, rows);
            let ids = self.playable_rows(scope, rows);
            self.enqueue_with_notice(ids, cx, |app, ids, cx| {
                app.enqueue_track_ids(ids, placement, cx)
            });
        }
    }

    pub(super) fn enqueue_with_notice(
        &mut self,
        ids: Vec<String>,
        cx: &mut Context<Self>,
        enqueue: impl FnOnce(&mut Self, Vec<String>, &mut Context<Self>) -> bool,
    ) {
        let count = METADATA.count(Unit::Song, ids.len() as u64);
        if enqueue(self, ids, cx) {
            self.show_edit_notice(
                crate::labels::QUEUE_ADDED.with(&count),
                Some(song_edits::Direction::Undo),
                cx,
            );
        }
    }

    pub(super) fn move_queue_rows(
        &mut self,
        generation: u64,
        rows: &[SongRow],
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        let occurrences: Vec<_> = rows.iter().map(|row| row.index).collect();
        let before = match placement {
            QueuePlacement::Next => self
                .playback_order
                .get(self.upcoming_queue_start())
                .map(|entry| entry.source_index),
            _ => None,
        };
        self.move_upcoming_tracks(generation, &occurrences, before, cx);
    }

    fn song_links(&self, scope: &SongScope, rows: &[SongRow]) -> Vec<String> {
        rows.iter()
            .filter_map(|row| self.song_row_track(scope, row)?.web_url)
            .filter(|url| url.starts_with("https://music.apple.com/"))
            .collect()
    }

    /// A menu opened on a selected row applies to the whole selection.
    pub(super) fn menu_subject_for(&self, subject: MenuSubject) -> MenuSubject {
        if let MenuSubject::Item(target) = &subject
            && let Some((scope, row)) = target.song_row()
            && self.song_selected(&scope, &row)
            && self.song_selection.rows.len() > 1
        {
            return MenuSubject::Selection;
        }
        subject
    }

    pub(super) fn selection_menu_rows(&self) -> Vec<MenuRow> {
        use MenuAction::*;
        let Some((scope, rows)) = self.selected_songs() else {
            return Vec::new();
        };
        let playable = !self.playable_rows(&scope, &rows).is_empty();
        let mut menu = Vec::new();
        menu.extend(MenuRow::when_available(
            crate::labels::PLAY_NOW.text(),
            Play,
            playable && self.can_queue_from_menu(),
        ));
        if matches!(scope, SongScope::Queue(_)) {
            for (label, placement) in [
                (crate::labels::MOVE_NEXT.text(), QueuePlacement::Next),
                (crate::labels::MOVE_END.text(), QueuePlacement::Last),
            ] {
                menu.extend(MenuRow::when_available(
                    label,
                    MoveQueue(placement),
                    self.can_remove_song_rows(&scope),
                ));
            }
            menu.extend(MenuRow::when_available(
                crate::labels::REMOVE_QUEUE.text(),
                RemoveFromQueue,
                self.can_remove_song_rows(&scope),
            ));
        } else {
            for (label, placement) in [
                (crate::labels::PLAY_NEXT.text(), QueuePlacement::Next),
                (crate::labels::ENQUEUE.text(), QueuePlacement::Append),
            ] {
                menu.extend(MenuRow::when_available(
                    label,
                    Queue(placement),
                    playable && self.can_queue_from_menu(),
                ));
            }
        }
        let addable = self.is_live()
            && rows.iter().any(|row| {
                let item = SearchResultId::Song(row.id.clone());
                self.can_add_item(&item) && !self.menu_item_in_library(&item)
            });
        menu.extend(MenuRow::when_available(
            crate::labels::ADD_LIBRARY.text(),
            AddToLibrary,
            addable,
        ));
        menu.extend(MenuRow::when_available(
            crate::labels::ADD_PLAYLIST.text(),
            Playlists,
            self.can_create_playlist() || self.available_playlist_destinations().next().is_some(),
        ));
        if matches!(scope, SongScope::Collection(_)) {
            menu.extend(MenuRow::when_available(
                crate::labels::REMOVE_PLAYLIST.text(),
                RemoveFromPlaylist,
                self.can_remove_song_rows(&scope),
            ));
        }
        let favorite = !rows.iter().all(|row| self.is_track_favorited(&row.id));
        menu.push(MenuRow::new(
            if favorite {
                crate::labels::FAVORITE.text()
            } else {
                crate::labels::REMOVE_FAVORITE.text()
            },
            Favorite(favorite),
        ));
        menu.extend(MenuRow::when_available(
            crate::labels::COPY_LINK.text(),
            CopyLink,
            !self.song_links(&scope, &rows).is_empty(),
        ));
        menu
    }

    pub(super) fn run_selection_action(
        &mut self,
        action: MenuAction,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((scope, rows)) = self.selected_songs() else {
            return;
        };
        let items = || {
            rows.iter()
                .map(|row| SearchResultId::Song(row.id.clone()))
                .collect::<Vec<_>>()
        };
        match action {
            MenuAction::Play => self.play_song_rows(&scope, &rows, cx),
            MenuAction::Queue(placement) => self.enqueue_song_rows(&scope, &rows, placement, cx),
            MenuAction::MoveQueue(placement) => {
                if let SongScope::Queue(generation) = scope {
                    self.move_queue_rows(generation, &rows, placement, cx);
                }
            }
            MenuAction::RemoveFromQueue | MenuAction::RemoveFromPlaylist => {
                self.remove_song_rows(&scope, &rows, cx);
            }
            MenuAction::AddToLibrary => {
                for item in items() {
                    self.request_library_add(item, cx);
                }
            }
            MenuAction::Favorite(favorite) => self.favorite_songs(&rows, favorite, cx),
            MenuAction::CopyLink => cx.write_to_clipboard(ClipboardItem::new_string(
                self.song_links(&scope, &rows).join("\n"),
            )),
            MenuAction::NewPlaylist => self.open_new_playlist(items(), window, cx),
            MenuAction::AppendTo(playlist) => {
                self.remember_song_rows(&scope, &rows);
                self.insert_into_playlist(
                    PlaylistInsert {
                        playlist,
                        items: items(),
                        before: None,
                        window: window.window_handle(),
                    },
                    cx,
                );
            }
            _ => {}
        }
        cx.notify();
    }

    pub(super) fn favorite_songs(
        &mut self,
        rows: &[SongRow],
        favorite: bool,
        cx: &mut Context<Self>,
    ) {
        let rating = favorite.then_some(LibraryRating::Like);
        let ratings: Vec<_> = rows
            .iter()
            .filter(|row| self.is_track_favorited(&row.id) != favorite)
            .map(|row| (SearchResultId::Song(row.id.clone()), rating))
            .collect();
        self.change_feedback(ratings, None, cx);
    }

    /// The rows a drag starting on `source` carries.
    pub(super) fn dragged_rows(
        &self,
        source: &SongDragSource,
    ) -> Option<(SongScope, Vec<SongRow>)> {
        let SongDragSource::Item(target) = source else {
            return None;
        };
        let (scope, row) = target.song_row()?;
        if self.song_selected(&scope, &row)
            && let Some(selection) = self.selected_songs()
        {
            return Some(selection);
        }
        Some((scope, vec![row]))
    }

    /// Selection shortcuts apply only while the app itself has focus, so text
    /// fields and focused controls keep their own keys. Undo works everywhere else too.
    pub(super) fn handle_selection_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let modifiers = event.keystroke.modifiers;
        let secondary = modifiers.secondary(cx);
        let undo = event.keystroke.key == "z" && secondary && !modifiers.alt;
        // The button that made a change keeps focus, so undo has to work from there.
        if !undo && (!self.focus_handle.is_focused(window) || self.fullscreen_player.is_open()) {
            return false;
        }
        let selected = self.selected_songs().is_some();
        match event.keystroke.key.as_str() {
            "a" if secondary && !modifiers.shift && !modifiers.alt => self.select_all_songs(cx),
            "z" if undo => self.replay_song_edit(
                if modifiers.shift {
                    song_edits::Direction::Redo
                } else {
                    song_edits::Direction::Undo
                },
                cx,
            ),
            "c" if secondary && selected => {
                self.run_selection_action(MenuAction::CopyLink, window, cx);
            }
            key @ ("up" | "down") if modifiers.shift && !secondary && !modifiers.alt => {
                self.step_song_selection(key == "down", cx);
            }
            key @ ("up" | "down") if modifiers.alt && !secondary && !modifiers.shift => {
                if !selected {
                    return false;
                }
                self.nudge_selected_songs(key == "down", cx);
            }
            "enter" if selected && !modifiers.modified() && !event.is_held => {
                self.run_selection_action(MenuAction::Play, window, cx);
            }
            "backspace" | "delete" if selected && !modifiers.modified() && !event.is_held => {
                if let Some((scope, rows)) = self.selected_songs() {
                    self.remove_song_rows(&scope, &rows, cx);
                }
            }
            _ => return false,
        }
        cx.stop_propagation();
        true
    }
}
