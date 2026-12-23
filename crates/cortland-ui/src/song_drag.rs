//! Dragging songs, albums and playlists between lists. The app owns the drag,
//! so any surface can start one or accept it without knowing the others.
use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::{cover_image, icon},
        item_menu::MenuTarget,
    },
    theme::{RADIUS_FULL, tabular_sans_font, ui_font},
};
use song_edits::PlaylistInsert;
use std::{ops::Range, time::Instant};

/// A press that moves less than this is still a click.
const CLICK_TRAVEL: Pixels = px(4.);
/// Hovering this long opens the playlist or panel under the pointer.
const SPRING_LOAD_DELAY: Duration = Duration::from_millis(700);
const SCROLL_EDGE: Rems = rems(3.);
const DROP_SPRING: Spring = Spring::new(Duration::from_millis(150)).with_damping(0.9);
const PREVIEW_COVER: Rems = rems(2.);
const PREVIEW_COVER_LIMIT: usize = 3;
const PREVIEW_COVER_STEP: f32 = 0.375;
const PREVIEW_MAX_WIDTH: Rems = rems(18.);
const PREVIEW_GAP: Rems = rems(0.875);

/// GPUI's drag value. The songs live in the app because this is fixed at render.
struct SongDrag;

#[derive(Clone)]
pub(crate) enum SongDragSource {
    /// Anything with an item menu. A selected row brings its whole selection.
    Item(Rc<MenuTarget>),
    Autoplay {
        revision: u64,
        occurrence: usize,
        target: Rc<MenuTarget>,
    },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum SongDropTarget {
    Playlist(String),
    /// The gap above this row.
    PlaylistGap {
        id: String,
        before: usize,
    },
    NewPlaylist,
    Queue(QueuePlacement),
    /// The gap above this upcoming occurrence, or the end of the queue.
    QueueGap(Option<usize>),
    /// The gap above this recommendation, or the end of the list.
    AutoplayGap(Option<usize>),
    Library,
    Favorites,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DropEffect {
    Add,
    Move,
}

#[derive(Clone)]
enum SongBatch {
    Rows(SongScope, Vec<SongRow>),
    Item(Rc<MenuTarget>),
}

struct ActiveDrag {
    source: SongDragSource,
    batch: SongBatch,
    /// Set when the dragged rows are adjacent. Gaps touching them do nothing.
    block: Option<Range<usize>>,
    covers: Vec<CoverImage>,
    title: SharedString,
    count: usize,
    start: Point<Pixels>,
    travel: Pixels,
    target: Option<SongDropTarget>,
    target_since: Instant,
    spring_loaded: bool,
    /// Content moved under a still pointer, so the target must be found again.
    moved_content: bool,
}

/// A scroll area on screen, less the chrome that covers its edges.
struct DragScroll {
    handle: ScrollHandle,
    covered: Edges<Pixels>,
}

#[derive(Default)]
pub(super) struct SongDragState {
    active: Option<ActiveDrag>,
    /// The zone under the pointer in the current mouse event.
    probe: Option<SongDropTarget>,
    scrolls: RefCell<Vec<DragScroll>>,
}

/// The rows' extent if nothing sits between them.
fn adjacent(positions: &[usize]) -> Option<Range<usize>> {
    let first = *positions.iter().min()?;
    let end = positions.iter().max()? + 1;
    (end - first == positions.len()).then_some(first..end)
}

fn gap_moves_block(block: Option<&Range<usize>>, gap: usize) -> bool {
    block.is_none_or(|block| gap < block.start || gap > block.end)
}

/// How far to scroll this frame with the pointer `y` inside `top..bottom`.
fn edge_scroll(y: Pixels, top: Pixels, bottom: Pixels, edge: Pixels) -> Pixels {
    let edge = edge.min((bottom - top) / 3.).max(Pixels::ZERO);
    let up = (top + edge - y).clamp(Pixels::ZERO, edge);
    let down = (y - (bottom - edge)).clamp(Pixels::ZERO, edge);
    (up - down) * 0.25
}

impl CortlandApp {
    pub(crate) fn dragging_songs(&self) -> bool {
        self.song_drag
            .active
            .as_ref()
            .is_some_and(|drag| drag.travel >= CLICK_TRAVEL)
    }

    pub(super) fn begin_drag_scroll_frame(&self) {
        self.song_drag.scrolls.borrow_mut().clear();
    }

    /// Let a drag near the edges of this area scroll it.
    pub(crate) fn scroll_during_drag(&self, handle: &ScrollHandle, covered: Edges<Pixels>) {
        self.song_drag.scrolls.borrow_mut().push(DragScroll {
            handle: handle.clone(),
            covered,
        });
    }

    /// Whether this row is part of the current drag, so it can fade in place.
    pub(crate) fn song_row_dragged(&self, scope: &SongScope, row: &SongRow) -> bool {
        self.dragging_songs()
            && matches!(
                self.song_drag.active.as_ref().map(|drag| &drag.batch),
                Some(SongBatch::Rows(from, rows)) if from == scope && rows.contains(row)
            )
    }

    pub(crate) fn autoplay_row_dragged(&self, row: usize) -> bool {
        self.dragging_songs()
            && matches!(
                self.song_drag.active.as_ref().map(|drag| &drag.source),
                Some(SongDragSource::Autoplay { occurrence, .. }) if *occurrence == row
            )
    }

    fn begin_song_drag(
        &mut self,
        source: SongDragSource,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let batch = match (self.dragged_rows(&source), &source) {
            (Some((scope, rows)), _) => SongBatch::Rows(scope, rows),
            (None, SongDragSource::Item(target) | SongDragSource::Autoplay { target, .. }) => {
                SongBatch::Item(target.clone())
            }
        };
        let (covers, title, count) = match &batch {
            SongBatch::Rows(scope, rows) => {
                let tracks: Vec<_> = rows
                    .iter()
                    .take(PREVIEW_COVER_LIMIT)
                    .filter_map(|row| self.song_row_track(scope, row))
                    .collect();
                (
                    tracks
                        .iter()
                        .map(|track| self.track_cover_art(track).image.clone())
                        .collect(),
                    tracks
                        .first()
                        .map_or_else(SharedString::default, |track| track.title.clone().into()),
                    rows.len(),
                )
            }
            SongBatch::Item(target) => {
                let (cover, title) = self.drag_item_preview(target);
                (vec![cover], title, 1)
            }
        };
        let block = match &batch {
            SongBatch::Rows(SongScope::Collection(_), rows) => {
                adjacent(&rows.iter().map(|row| row.index).collect::<Vec<_>>())
            }
            SongBatch::Rows(SongScope::Queue(generation), rows) => rows
                .iter()
                .map(|row| {
                    self.upcoming_occurrence_position(*generation, row.index)
                        .map(|(position, _)| position)
                })
                .collect::<Option<Vec<_>>>()
                .and_then(|positions| adjacent(&positions)),
            _ => None,
        };
        self.tooltips.dismiss(cx);
        self.cancel_artwork_intent();
        self.song_drag.probe = None;
        self.song_drag.active = Some(ActiveDrag {
            source,
            batch,
            block,
            covers,
            title,
            count,
            start: window.mouse_position(),
            travel: Pixels::ZERO,
            target: None,
            target_since: Instant::now(),
            spring_loaded: false,
            moved_content: false,
        });
        let app = cx.weak_entity();
        window.on_next_frame(move |window, cx| advance_song_drag(app, window, cx));
        cx.notify();
    }

    fn drag_item_preview(&self, target: &MenuTarget) -> (CoverImage, SharedString) {
        if let Some(collection) = target
            .collection_id()
            .and_then(|id| self.library.collection(id))
        {
            return (
                self.cover_for(&collection.id),
                collection.title.clone().into(),
            );
        }
        if let Some(video) = &target.music_video {
            return (self.cover_for(&video.id), video.title.clone().into());
        }
        match self.menu_song(target) {
            Some(track) => (
                self.track_cover_art(&track).image.clone(),
                track.title.into(),
            ),
            None => (self.placeholder_cover(), SharedString::default()),
        }
    }

    fn batch_has_tracks(&self, batch: &SongBatch) -> bool {
        match batch {
            SongBatch::Rows(..) => true,
            SongBatch::Item(target) if target.music_video.is_some() => self.is_live(),
            SongBatch::Item(target) => target.collection_id().map_or_else(
                || self.menu_song(target).is_some() && !self.is_broadcast_item(&target.item),
                |id| self.can_request_collection_tracks(id, TrackPlayback::Standard),
            ),
        }
    }

    fn batch_can_queue(&self, batch: &SongBatch) -> bool {
        self.can_queue_from_menu()
            && match batch {
                SongBatch::Rows(_, rows) => rows.iter().any(|row| self.supports_song_id(&row.id)),
                SongBatch::Item(target) => target.collection_id().map_or_else(
                    || {
                        !self.is_broadcast_item(&target.item)
                            && self
                                .menu_song(target)
                                .is_some_and(|track| self.can_play_song(&track))
                    },
                    |id| self.can_request_collection_playback(id),
                ),
            }
    }

    /// What dropping here would do, or `None` if this place can't take the drag.
    fn drop_effect(&self, target: &SongDropTarget) -> Option<DropEffect> {
        let drag = self.song_drag.active.as_ref()?;
        let batch = &drag.batch;
        let from_playlist = |id: &str| {
            matches!(batch, SongBatch::Rows(SongScope::Collection(from), _) if from == id)
                || matches!(batch, SongBatch::Item(item) if item.collection_id() == Some(id))
        };
        match target {
            SongDropTarget::Playlist(id) => (self.can_insert_into_playlist(id)
                && !from_playlist(id)
                && self.batch_has_tracks(batch))
            .then_some(DropEffect::Add),
            SongDropTarget::PlaylistGap { id, before } => {
                if !self.can_reorder_playlist(id) {
                    return None;
                }
                if let SongBatch::Rows(SongScope::Collection(from), _) = batch
                    && from == id
                {
                    return gap_moves_block(drag.block.as_ref(), *before)
                        .then_some(DropEffect::Move);
                }
                (!from_playlist(id) && self.batch_has_tracks(batch)).then_some(DropEffect::Add)
            }
            SongDropTarget::NewPlaylist => (self.can_create_playlist()
                && self.batch_has_tracks(batch))
            .then_some(DropEffect::Add),
            SongDropTarget::Queue(_) => (!matches!(batch, SongBatch::Rows(SongScope::Queue(_), _))
                && self.batch_can_queue(batch))
            .then_some(DropEffect::Add),
            SongDropTarget::QueueGap(before) => {
                if let SongBatch::Rows(SongScope::Queue(generation), _) = batch {
                    if *generation != self.queue_generation || self.playback_pending() {
                        return None;
                    }
                    let gap = match before {
                        Some(before) => self.upcoming_occurrence_position(*generation, *before)?.0,
                        None => self.playback_order.len() - self.upcoming_queue_start(),
                    };
                    return gap_moves_block(drag.block.as_ref(), gap).then_some(DropEffect::Move);
                }
                self.batch_can_queue(batch).then_some(DropEffect::Add)
            }
            SongDropTarget::AutoplayGap(_) => matches!(
                &drag.source,
                SongDragSource::Autoplay { revision, .. } if *revision == self.autoplay_revision()
            )
            .then_some(DropEffect::Move),
            SongDropTarget::Library => {
                let addable = |item: &SearchResultId| {
                    self.can_add_item(item) && !self.menu_item_in_library(item)
                };
                (self.is_live()
                    && match batch {
                        SongBatch::Rows(_, rows) => rows
                            .iter()
                            .any(|row| addable(&SearchResultId::Song(row.id.clone()))),
                        SongBatch::Item(target) => addable(&target.item),
                    })
                .then_some(DropEffect::Add)
            }
            SongDropTarget::Favorites => match batch {
                SongBatch::Rows(_, rows) => {
                    rows.iter().any(|row| !self.is_track_favorited(&row.id))
                }
                SongBatch::Item(target) => match &target.item {
                    SearchResultId::Song(id) => {
                        !self.is_broadcast_item(&target.item) && !self.is_track_favorited(id)
                    }
                    SearchResultId::Album(_) | SearchResultId::Playlist(_) => {
                        !self.favorite_collections.contains(&target.item)
                    }
                    _ => false,
                },
            }
            .then_some(DropEffect::Add),
        }
    }

    pub(crate) fn drop_targeted(&self, target: &SongDropTarget) -> bool {
        self.dragging_songs()
            && self
                .song_drag
                .active
                .as_ref()
                .is_some_and(|drag| drag.target.as_ref() == Some(target))
    }

    /// True while a drag is under way that this place can't take.
    pub(crate) fn drop_unavailable(&self, target: &SongDropTarget) -> bool {
        self.dragging_songs() && self.drop_effect(target).is_none()
    }

    fn drop_label(&self, target: &SongDropTarget) -> Option<(DropEffect, SharedString)> {
        use crate::labels;
        let effect = self.drop_effect(target)?;
        let label = match target {
            SongDropTarget::Playlist(id) => labels::ADD_TO
                .with(&self.library.collection(id)?.title)
                .into(),
            SongDropTarget::NewPlaylist => labels::NEW_PLAYLIST.text().into(),
            SongDropTarget::Queue(QueuePlacement::Next) => labels::PLAY_NEXT.text().into(),
            SongDropTarget::Queue(_) => labels::ENQUEUE.text().into(),
            SongDropTarget::Library => labels::ADD_LIBRARY.text().into(),
            SongDropTarget::Favorites => labels::FAVORITE.text().into(),
            SongDropTarget::PlaylistGap { .. }
            | SongDropTarget::QueueGap(_)
            | SongDropTarget::AutoplayGap(_) => match effect {
                DropEffect::Add => labels::ADD_HERE.text().into(),
                DropEffect::Move => labels::MOVE_HERE.text().into(),
            },
        };
        Some((effect, label))
    }

    /// The innermost zone reports first and wins, if it can take the drag.
    fn probe_drop(&mut self, target: &SongDropTarget) {
        if self.song_drag.probe.is_none() && self.drop_effect(target).is_some() {
            self.song_drag.probe = Some(target.clone());
        }
    }

    fn settle_drop_target(&mut self) -> bool {
        let Some(drag) = &mut self.song_drag.active else {
            return false;
        };
        if drag.target == self.song_drag.probe {
            return false;
        }
        drag.target.clone_from(&self.song_drag.probe);
        drag.target_since = Instant::now();
        drag.spring_loaded = false;
        true
    }

    pub(super) fn cancel_song_drag(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.song_drag.active.take().is_none() {
            return false;
        }
        cx.stop_active_drag(window);
        cx.notify();
        true
    }

    fn scroll_under_drag(&mut self, window: &mut Window) -> bool {
        let Some(drag) = &self.song_drag.active else {
            return false;
        };
        // The dock floats over the bottom edge of the page.
        if matches!(drag.target, Some(SongDropTarget::Queue(_))) {
            return false;
        }
        let position = window.mouse_position();
        let edge = SCROLL_EDGE.to_pixels(window.rem_size());
        let scrolls = self.song_drag.scrolls.borrow();
        let Some(scroll) = scrolls
            .iter()
            .find(|scroll| scroll.handle.bounds().contains(&position))
        else {
            return false;
        };
        let bounds = scroll.handle.bounds();
        let step = edge_scroll(
            position.y,
            bounds.top() + scroll.covered.top,
            bounds.bottom() - scroll.covered.bottom,
            edge,
        );
        let current = scroll.handle.offset();
        let next = (current.y + step).clamp(-scroll.handle.max_offset().y, Pixels::ZERO);
        if next == current.y {
            return false;
        }
        scroll.handle.set_offset(point(current.x, next));
        true
    }

    /// Open what the pointer rests on, so a drop can go to an exact place in it.
    fn spring_load(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) =
            self.song_drag.active.as_mut().filter(|drag| {
                !drag.spring_loaded && drag.target_since.elapsed() >= SPRING_LOAD_DELAY
            })
        else {
            return false;
        };
        drag.spring_loaded = true;
        match drag.target.clone() {
            Some(SongDropTarget::Playlist(id))
                if !self.fullscreen_player.is_open()
                    && (self.stage_view != StageView::Collection
                        || self.active_collection_id != id) =>
            {
                self.select_collection(&id, cx);
                true
            }
            Some(SongDropTarget::Queue(QueuePlacement::Append))
                if !(self.companion_open && self.companion_tab == CompanionTab::Queue) =>
            {
                self.toggle_companion(CompanionTab::Queue, cx);
                true
            }
            _ => false,
        }
    }

    fn drop_songs(
        &mut self,
        drag: ActiveDrag,
        target: SongDropTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let items = |rows: &[SongRow]| -> Vec<_> {
            rows.iter()
                .map(|row| SearchResultId::Song(row.id.clone()))
                .collect()
        };
        if let SongBatch::Rows(scope, rows) = &drag.batch {
            self.remember_song_rows(scope, rows);
        }
        match (target, drag.batch) {
            (
                SongDropTarget::PlaylistGap { id, before },
                SongBatch::Rows(SongScope::Collection(from), rows),
            ) if from == id => self.move_playlist_rows(&id, &rows, before, cx),
            (
                target @ (SongDropTarget::Playlist(_) | SongDropTarget::PlaylistGap { .. }),
                batch,
            ) => {
                let (playlist, before) = match target {
                    SongDropTarget::PlaylistGap { id, before } => (id, Some(before)),
                    SongDropTarget::Playlist(id) => (id, None),
                    _ => return,
                };
                match batch {
                    SongBatch::Rows(_, rows) => self.insert_into_playlist(
                        PlaylistInsert {
                            playlist,
                            items: items(&rows),
                            before,
                            window: window.window_handle(),
                        },
                        cx,
                    ),
                    SongBatch::Item(item) => {
                        self.insert_item_into_playlist(&item, playlist, before, window, cx);
                    }
                }
            }
            (SongDropTarget::NewPlaylist, SongBatch::Rows(_, rows)) => {
                self.open_new_playlist(items(&rows), window, cx);
            }
            (SongDropTarget::NewPlaylist, SongBatch::Item(item)) => {
                self.open_playlist_from_item(&item, window, cx);
            }
            (
                SongDropTarget::QueueGap(before),
                SongBatch::Rows(SongScope::Queue(generation), rows),
            ) => {
                let occurrences: Vec<_> = rows.iter().map(|row| row.index).collect();
                self.move_upcoming_tracks(generation, &occurrences, before, cx);
            }
            (SongDropTarget::QueueGap(before), batch) => {
                let generation = self.queue_generation;
                let insert = move |app: &mut Self, ids, cx: &mut Context<Self>| {
                    app.insert_upcoming(generation, ids, before, cx)
                };
                match batch {
                    SongBatch::Rows(scope, rows) => {
                        let ids = self.playable_rows(&scope, &rows);
                        self.enqueue_with_notice(ids, cx, insert);
                    }
                    SongBatch::Item(item) => self.enqueue_item(&item, cx, insert),
                }
            }
            (SongDropTarget::Queue(placement), SongBatch::Rows(scope, rows)) => {
                self.enqueue_song_rows(&scope, &rows, placement, cx);
            }
            (SongDropTarget::Queue(placement), SongBatch::Item(item)) => {
                self.enqueue_item(&item, cx, move |app, ids, cx| {
                    app.enqueue_track_ids(ids, placement, cx)
                });
            }
            (SongDropTarget::AutoplayGap(before), _) => {
                if let SongDragSource::Autoplay {
                    revision,
                    occurrence,
                    ..
                } = drag.source
                {
                    self.move_autoplay_before(revision, occurrence, before, cx);
                }
            }
            (SongDropTarget::Library, SongBatch::Rows(_, rows)) => {
                for item in items(&rows) {
                    self.request_library_add(item, cx);
                }
            }
            (SongDropTarget::Library, SongBatch::Item(item)) => {
                self.request_library_add(item.item.clone(), cx);
            }
            (SongDropTarget::Favorites, SongBatch::Rows(_, rows)) => {
                self.favorite_songs(&rows, true, cx);
            }
            (SongDropTarget::Favorites, SongBatch::Item(item)) => {
                self.set_item_favorite(&item, true, cx);
            }
        }
        cx.notify();
    }

    fn release_song_drag(
        &mut self,
        event: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.settle_drop_target();
        let Some(mut drag) = self.song_drag.active.take() else {
            return;
        };
        // Nothing under the pointer should treat the release as a click.
        cx.stop_propagation();
        cx.notify();
        if drag.travel < CLICK_TRAVEL {
            replay_click(event.clone(), window, cx);
        } else if let Some(target) = drag.target.take() {
            // Zones were checked as the pointer moved. The app may have changed since.
            self.song_drag.active = Some(drag);
            let allowed = self.drop_effect(&target).is_some();
            if let Some(drag) = self.song_drag.active.take().filter(|_| allowed) {
                self.drop_songs(drag, target, window, cx);
            }
        }
    }
}

/// GPUI swallows the click once a drag starts, even if the pointer barely moved.
fn replay_click(event: MouseUpEvent, window: &mut Window, cx: &mut App) {
    window.defer(cx, move |window, cx| {
        window.dispatch_event(
            PlatformInput::MouseDown(MouseDownEvent {
                button: event.button,
                position: event.position,
                modifiers: event.modifiers,
                click_count: event.click_count,
                first_mouse: false,
            }),
            cx,
        );
        window.dispatch_event(PlatformInput::MouseUp(event), cx);
    });
}

fn advance_song_drag(app: WeakEntity<CortlandApp>, window: &mut Window, cx: &mut App) {
    let dragging = cx.has_active_drag();
    let Ok(Some(find_target)) = app.update(cx, |app, cx| {
        if !dragging {
            // The window lost the drag without a release.
            app.song_drag.active = None;
            cx.notify();
        }
        let find_target = std::mem::take(&mut app.song_drag.active.as_mut()?.moved_content);
        if app.settle_drop_target() {
            cx.notify();
        }
        if app.dragging_songs() {
            let moved = app.scroll_under_drag(window) || app.spring_load(cx);
            if moved && let Some(drag) = &mut app.song_drag.active {
                drag.moved_content = true;
                cx.notify();
            }
        }
        Some(find_target)
    }) else {
        return;
    };
    if find_target {
        let event = MouseMoveEvent {
            position: window.mouse_position(),
            pressed_button: Some(MouseButton::Left),
            modifiers: window.modifiers(),
        };
        window.dispatch_event(PlatformInput::MouseMove(event), cx);
    }
    window.on_next_frame(move |window, cx| advance_song_drag(app, window, cx));
}

/// Watches the pointer for the whole window. It must be the root's last child:
/// by then every element has seen the capture phase, and none the bubble phase.
pub(super) fn song_drag_events(app: WeakEntity<CortlandApp>) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |_, (), window, _| {
            window.on_mouse_event({
                let app = app.clone();
                move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase.capture() && cx.has_active_drag() {
                        let _ = app.update(cx, |app, _| {
                            app.song_drag.probe = None;
                            if let Some(drag) = &mut app.song_drag.active {
                                let moved = event.position - drag.start;
                                drag.travel = drag.travel.max(moved.x.abs()).max(moved.y.abs());
                            }
                        });
                    }
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase.capture() && event.button == MouseButton::Left && cx.has_active_drag() {
                    let _ = app.update(cx, |app, cx| app.release_song_drag(event, window, cx));
                }
            });
        },
    )
    .absolute()
}

/// Let an item be dragged. Artists have no songs of their own to carry.
pub(crate) fn draggable_item<E: StatefulInteractiveElement>(
    element: E,
    target: Rc<MenuTarget>,
    app: WeakEntity<CortlandApp>,
) -> E {
    if matches!(target.item, SearchResultId::Artist(_)) {
        return element;
    }
    draggable_songs(element, SongDragSource::Item(target), app)
}

pub(crate) fn draggable_songs<E: StatefulInteractiveElement>(
    element: E,
    source: SongDragSource,
    app: WeakEntity<CortlandApp>,
) -> E {
    element.on_drag(SongDrag, move |_, grab, window, cx| {
        let _ = app.update(cx, |app, cx| {
            app.begin_song_drag(source.clone(), window, cx);
        });
        cx.set_active_drag_cursor_style(CursorStyle::ClosedHand, window);
        let app = app.clone();
        cx.new(|_| SongDragPreview {
            app,
            grab,
            size: Rc::default(),
        })
    })
}

/// Accept dragged songs anywhere over this element. Nested zones take priority.
pub(crate) fn song_drop_zone<E: InteractiveElement>(
    element: E,
    target: SongDropTarget,
    app: WeakEntity<CortlandApp>,
) -> E {
    element.on_mouse_move(move |_, _, cx| {
        if cx.has_active_drag() {
            let _ = app.update(cx, |app, _| app.probe_drop(&target));
        }
    })
}

/// A ring that springs in around the zone a drop would go to.
pub(crate) fn drop_highlight(
    app: &CortlandApp,
    id: impl Into<ElementId>,
    target: &SongDropTarget,
    radius: impl Into<AbsoluteLength>,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    let theme = app.theme();
    let shown = spring(
        (id.into(), "drop-highlight"),
        f32::from(app.drop_targeted(target)),
        DROP_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    (shown > 0.01).then(|| {
        div()
            .absolute()
            .inset_0()
            .rounded(radius.into())
            .border_1()
            .border_color(theme.accent_text)
            .bg(theme.accent_soft)
            .opacity(shown)
    })
}

fn insertion_line(
    app: &CortlandApp,
    id: ElementId,
    target: &SongDropTarget,
    window: &mut Window,
    cx: &mut App,
) -> Option<Div> {
    let theme = app.theme();
    let shown = spring(
        (id, "drop-line"),
        f32::from(app.drop_targeted(target)),
        DROP_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    (shown > 0.01).then(|| {
        div()
            .absolute()
            .left(rems(0.5 + (1. - shown)))
            .right(rems(0.5 + (1. - shown)))
            .h(px(2.))
            .rounded(RADIUS_FULL)
            .bg(theme.accent_text)
            .opacity(shown)
    })
}

/// Drop zones for the gaps around one list row, laid over it. Each row draws
/// the line above itself, and the last one also draws the line below.
pub(crate) fn song_gap_zones(
    app: &CortlandApp,
    id: impl Into<ElementId>,
    above: SongDropTarget,
    below: SongDropTarget,
    last: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let id = id.into();
    let top_line = insertion_line(app, (id.clone(), "above").into(), &above, window, cx);
    let bottom_line = last
        .then(|| insertion_line(app, (id, "below").into(), &below, window, cx))
        .flatten();
    let entity = cx.weak_entity();
    div()
        .absolute()
        .inset_0()
        .when(app.dragging_songs(), |row| {
            row.child(
                song_drop_zone(div(), above, entity.clone())
                    .absolute()
                    .top_0()
                    .left_0()
                    .right_0()
                    .h(relative(0.5)),
            )
            .child(
                song_drop_zone(div(), below, entity)
                    .absolute()
                    .bottom_0()
                    .left_0()
                    .right_0()
                    .h(relative(0.5)),
            )
        })
        .children(top_line.map(|line| line.top(px(-1.))))
        .children(bottom_line.map(|line| line.bottom(px(-1.))))
}

/// The opacity of a row whose song may be in the air.
pub(crate) fn dragged_row_opacity(
    id: impl Into<ElementId>,
    dragged: bool,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let lifted = spring(
        (id.into(), "lifted"),
        f32::from(dragged),
        DROP_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    1. - 0.6 * lifted
}

struct SongDragPreview {
    app: WeakEntity<CortlandApp>,
    /// Where in its element the drag began. GPUI places the view against it.
    grab: Point<Pixels>,
    size: Rc<Cell<Size<Pixels>>>,
}

impl Render for SongDragPreview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div();
        };
        let app = app.read(cx);
        let theme = app.theme();
        let Some(drag) = app
            .song_drag
            .active
            .as_ref()
            .filter(|_| app.dragging_songs())
        else {
            return div();
        };
        let label = drag
            .target
            .as_ref()
            .and_then(|target| app.drop_label(target));
        let covers = drag.covers.clone();
        let title = drag.title.clone();
        let count = drag.count;

        let motion = DROP_SPRING.with_travel(!theme.reduce_motion);
        let labelled = spring(
            "song-drag-label",
            f32::from(label.is_some()),
            motion,
            window,
            cx,
        )
        .clamp(0., 1.);
        let rem = window.rem_size();
        let gap = PREVIEW_GAP.to_pixels(rem);
        let mouse = window.mouse_position();
        let viewport = window.viewport_size();
        let size = self.size.get();
        let above = spring(
            "song-drag-above",
            f32::from(mouse.y + gap + size.height > viewport.height),
            motion,
            window,
            cx,
        )
        .clamp(0., 1.);
        let x = (mouse.x + gap)
            .min(viewport.width - size.width - gap)
            .max(Pixels::ZERO);
        let y = mouse.y + gap - (size.height + gap * 2.) * above;
        let cover = PREVIEW_COVER.to_pixels(rem);
        let step = rems(PREVIEW_COVER_STEP).to_pixels(rem);
        let stack = step * covers.len().saturating_sub(1) as f32;
        let measured = self.size.clone();
        div()
            .on_children_prepainted(move |children, _, _| {
                if let Some(bounds) = children.first() {
                    measured.set(bounds.size);
                }
            })
            .child(
                div()
                    .absolute()
                    .left(self.grab.x + x - mouse.x)
                    .top(self.grab.y + y - mouse.y)
                    .max_w(PREVIEW_MAX_WIDTH)
                    .p_1p5()
                    .pr_3()
                    .flex()
                    .items_center()
                    .gap_2p5()
                    .rounded(rems(0.75))
                    .bg(theme.settings_surface)
                    .font(ui_font())
                    .text_color(theme.text_primary)
                    .shadow(vec![
                        BoxShadow::new(Pixels::ZERO, px(6.), theme.dock_shadow_color.alpha(0.4))
                            .blur_radius(px(18.)),
                    ])
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .w(cover + stack)
                            .h(cover + stack / 2.)
                            .children(covers.into_iter().enumerate().rev().map(
                                |(index, image)| {
                                    div()
                                        .absolute()
                                        .left(step * index as f32)
                                        .top(step * index as f32 / 2.)
                                        .child(cover_image(
                                            image,
                                            cover,
                                            rems(0.375).to_pixels(rem),
                                            &theme,
                                            false,
                                        ))
                                },
                            )),
                    )
                    .child(
                        div()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .truncate()
                                    .text_sm()
                                    .font_weight(FontWeight::MEDIUM)
                                    .child(title),
                            )
                            .children(label.map(|(effect, label)| {
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1()
                                    .opacity(labelled)
                                    .text_xs()
                                    .text_color(theme.accent_text)
                                    .when(effect == DropEffect::Add, |row| {
                                        row.child(icon(
                                            CortlandIcon::Plus,
                                            rems(0.625).to_pixels(rem),
                                            theme.accent_text,
                                        ))
                                    })
                                    .child(div().min_w_0().truncate().child(label))
                            })),
                    )
                    .when(count > 1, |chip| {
                        chip.child(
                            div()
                                .flex_none()
                                .min_w(rems(1.25))
                                .px_1p5()
                                .rounded(RADIUS_FULL)
                                .bg(theme.accent_soft)
                                .font(tabular_sans_font())
                                .text_xs()
                                .text_center()
                                .text_color(theme.accent_text)
                                .child(count.to_string()),
                        )
                    }),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::{adjacent, edge_scroll, gap_moves_block};
    use gpui_kit::px;

    #[test]
    fn gaps_touching_an_adjacent_block_leave_the_list_alone() {
        let block = adjacent(&[4, 3, 5]);
        assert_eq!(block, Some(3..6));
        let moves: Vec<_> = (0..9)
            .filter(|&gap| gap_moves_block(block.as_ref(), gap))
            .collect();
        assert_eq!(moves, [0, 1, 2, 7, 8]);
        // Scattered rows always gather into a block.
        let scattered = adjacent(&[1, 3]);
        assert_eq!(scattered, None);
        assert!((0..5).all(|gap| gap_moves_block(scattered.as_ref(), gap)));
    }

    #[test]
    fn scrolling_speeds_up_toward_the_edges_and_stops_between_them() {
        let step = |y| edge_scroll(px(y), px(100.), px(500.), px(40.));
        assert_eq!(step(300.), px(0.));
        assert_eq!(step(140.), px(0.));
        assert_eq!(step(120.), px(5.));
        assert_eq!(step(100.), px(10.));
        assert_eq!(step(480.), px(-5.));
        assert_eq!(step(560.), px(-10.));
    }
}
