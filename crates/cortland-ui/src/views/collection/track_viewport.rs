use super::{COLLECTION_BOTTOM_INSET, COLLECTION_TOP_INSET, TRACK_JUMP_SPRING};
use crate::{
    app::CortlandApp,
    components::{
        artist_credit_line::ArtistCreditLine,
        viewport_run::{RunContent, slot_bounds, viewport_run},
        viewport_visual::OffscreenGap,
    },
};
use cortland_core::{Collection, CollectionKind, Track};
use gpui_kit::{base::spring, *};
use std::{cell::RefCell, collections::HashMap, ops::Range, rc::Rc};

/// A row within a run of tracks that occupies one stage scroll item.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RowSlot {
    pub(super) item: usize,
    pub(super) offset: usize,
}

impl RowSlot {
    /// Bounds from the last layout, without the scroll offset.
    pub(super) fn bounds(self, height: Pixels, scroll: &ScrollHandle) -> Option<Bounds<Pixels>> {
        let run = scroll.bounds_for_item(self.item)?;
        let row = slot_bounds(run, self.offset, height);
        // A row appended since that layout has no slot yet.
        (row.top() < run.bottom()).then_some(row)
    }
}

#[derive(Clone, Default)]
pub(super) struct TrackLinkFocus {
    pub(super) artists: Vec<FocusHandle>,
    pub(super) album: Option<FocusHandle>,
}

impl TrackLinkFocus {
    fn contains(&self, handle: &FocusHandle) -> bool {
        self.artists.contains(handle) || self.album.as_ref() == Some(handle)
    }
}

struct TrackOccurrenceFocus {
    id: String,
    handles: TrackLinkFocus,
    /// Registered since the last draw began.
    registered: bool,
}

/// Idle handles kept so focus saved by a menu or sheet can return to its link.
const IDLE_LINK_ROWS: usize = 128;

#[derive(Default)]
struct TrackViewportFocus {
    // Only visible rows and clipped-run boundaries need native focus handles.
    links: HashMap<usize, TrackOccurrenceFocus>,
    previous: Option<FocusHandle>,
    focused_row: Option<usize>,
    pressed_favorite: Option<usize>,
    queue_swipe: Option<usize>,
    reveal: Option<FocusReveal>,
}

struct FocusReveal {
    target: Pixels,
    applied: Pixels,
}

impl FocusReveal {
    fn for_row(index: usize, row_height: Pixels, scroll: &ScrollHandle) -> Option<Self> {
        // Only playlists have destination links in their track rows. The hero
        // is their sole item preceding the run of tracks.
        let row = RowSlot {
            item: 1,
            offset: index,
        }
        .bounds(row_height, scroll)?;
        let viewport = scroll.bounds();
        let top = viewport.top() + px(COLLECTION_TOP_INSET);
        let bottom = viewport.bottom() - px(COLLECTION_BOTTOM_INSET);
        let current = scroll.offset().y;
        let target = if row.top() + current < top {
            top - row.top()
        } else if row.bottom() + current > bottom {
            bottom - row.bottom()
        } else {
            return None;
        };
        let target = target.clamp(-scroll.max_offset().y, Pixels::ZERO);
        (target != current).then_some(Self {
            target,
            applied: current,
        })
    }

    fn advance(
        reveal: &mut Option<Self>,
        scroll: &ScrollHandle,
        window: &mut Window,
        reduce_motion: bool,
        cx: &mut App,
    ) {
        let current = scroll.offset();
        if reveal
            .as_ref()
            .is_some_and(|reveal| (current.y - reveal.applied).abs() > px(0.5))
        {
            *reveal = None;
        }
        let max = scroll.max_offset().y;
        let target = reveal.as_mut().map_or(current.y, |reveal| {
            reveal.target = reveal.target.clamp(-max, Pixels::ZERO);
            reveal.target
        });
        let offset = px(spring(
            "playlist-focus-reveal",
            f32::from(target),
            TRACK_JUMP_SPRING.with_travel(reveal.is_some() && !reduce_motion),
            window,
            cx,
        ))
        .clamp(-max, Pixels::ZERO);
        if let Some(animation) = reveal {
            scroll.set_offset(point(current.x, offset));
            animation.applied = offset;
            if offset == animation.target {
                *reveal = None;
            }
        }
    }
}

#[derive(Clone)]
pub(super) struct TrackInteractionPin {
    index: usize,
    focus: Rc<RefCell<TrackViewportFocus>>,
}

impl TrackInteractionPin {
    pub(super) fn set_favorite(&self, active: bool) {
        self.set(active, |state| &mut state.pressed_favorite);
    }

    pub(super) fn set_swipe(&self, active: bool) {
        self.set(active, |state| &mut state.queue_swipe);
    }

    fn set(&self, active: bool, slot: impl FnOnce(&mut TrackViewportFocus) -> &mut Option<usize>) {
        let mut state = self.focus.borrow_mut();
        let row = slot(&mut state);
        if active {
            *row = Some(self.index);
        } else if *row == Some(self.index) {
            *row = None;
        }
    }
}

pub(super) type DeferredTrackRenderer = dyn Fn(usize, &mut Window, &mut App) -> Option<AnyElement>;

#[derive(Clone)]
pub(super) struct TrackViewport {
    focus: Rc<RefCell<TrackViewportFocus>>,
    gap: Rc<RefCell<OffscreenGap>>,
    tracks: Rc<ViewportTracks>,
}

struct ViewportTracks {
    app: WeakEntity<CortlandApp>,
    collection_id: String,
    show_album: bool,
    has_links: bool,
    len: usize,
}

fn track_links(
    app: &CortlandApp,
    track: &Track,
    playlist: bool,
    show_album: bool,
) -> (usize, bool) {
    if !track.is_playable() {
        return (0, false);
    }
    let artists = if playlist {
        ArtistCreditLine::for_track(app, track).link_count()
    } else {
        0
    };
    (artists, show_album && app.track_album_id(track).is_some())
}

#[derive(PartialEq)]
struct FocusEndpoint {
    row: usize,
    id: String,
    artists: usize,
    album: bool,
    link: usize,
}

impl TrackViewportFocus {
    fn row(&mut self, index: usize, id: &str) -> &mut TrackLinkFocus {
        let row = self
            .links
            .entry(index)
            .or_insert_with(|| TrackOccurrenceFocus {
                id: id.to_owned(),
                handles: TrackLinkFocus::default(),
                registered: false,
            });
        row.registered = true;
        &mut row.handles
    }

    /// Scrolling registers new rows without end. Drop those out of reach once
    /// enough collect, so a long scroll does not slow every later draw.
    fn release_idle_links(&mut self) {
        let excess = self.links.len() > IDLE_LINK_ROWS;
        let focused = self.focused_row;
        self.links.retain(|&index, row| {
            let registered = std::mem::take(&mut row.registered);
            !excess || registered || focused == Some(index)
        });
    }
}

fn focus_proxy(row: usize, link: usize, handle: &FocusHandle) -> AnyElement {
    div()
        .id(SharedString::from(format!(
            "offscreen-track-link-{row}-{link}"
        )))
        .size_0()
        .track_focus(handle)
        .into_any_element()
}

impl TrackViewport {
    pub(super) fn prepare(
        collection: &Collection,
        app: &CortlandApp,
        show_album: bool,
        row_height: Pixels,
        entity: WeakEntity<CortlandApp>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let key = (
            ElementId::from("playlist-track-focus"),
            SharedString::from(collection.id.clone()),
        );
        let focus = window
            .use_keyed_state(key, cx, |_, _| {
                Rc::new(RefCell::new(TrackViewportFocus::default()))
            })
            .read(cx)
            .clone();
        {
            let playlist = collection.kind == CollectionKind::Playlist;
            let mut focus_state = focus.borrow_mut();
            let state = &mut *focus_state;
            state.links.retain(|&index, row| {
                collection
                    .tracks
                    .get(index)
                    .is_some_and(|track| track.id == row.id)
            });

            let current = window.focused(cx);
            if current != state.previous {
                state.focused_row = current.as_ref().and_then(|handle| {
                    state
                        .links
                        .iter()
                        .find_map(|(&index, links)| links.handles.contains(handle).then_some(index))
                });
                state.previous = current;
                state.reveal = state
                    .focused_row
                    .filter(|_| playlist && window.last_input_was_keyboard())
                    .and_then(|index| FocusReveal::for_row(index, row_height, app.stage_scroll()));
            }
            state.release_idle_links();
            FocusReveal::advance(
                &mut state.reveal,
                app.stage_scroll(),
                window,
                app.theme().reduce_motion,
                cx,
            );
        }
        Self {
            focus,
            gap: Rc::new(RefCell::new(OffscreenGap::default())),
            tracks: Rc::new(ViewportTracks {
                app: entity,
                collection_id: collection.id.clone(),
                show_album,
                has_links: show_album || collection.kind == CollectionKind::Playlist,
                len: collection.tracks.len(),
            }),
        }
    }

    pub(super) fn link_focus(
        &self,
        index: usize,
        id: &str,
        artists: usize,
        album: bool,
        cx: &mut App,
    ) -> TrackLinkFocus {
        if artists == 0 && !album {
            return TrackLinkFocus::default();
        }
        let mut state = self.focus.borrow_mut();
        let handles = state.row(index, id);
        handles
            .artists
            .resize_with(artists, || cx.focus_handle().tab_stop(true));
        TrackLinkFocus {
            artists: handles.artists.clone(),
            album: album.then(|| {
                handles
                    .album
                    .get_or_insert_with(|| cx.focus_handle().tab_stop(true))
                    .clone()
            }),
        }
    }

    fn gap_endpoints(&self, range: Range<usize>, cx: &App) -> [Option<FocusEndpoint>; 2] {
        if !self.tracks.has_links {
            return [None, None];
        }
        self.tracks
            .app
            .read_with(cx, |app, _| {
                let Some(collection) = app
                    .active_collection()
                    .filter(|collection| collection.id == self.tracks.collection_id)
                else {
                    return [None, None];
                };
                let playlist = collection.kind == CollectionKind::Playlist;
                let end = range.end.min(collection.tracks.len());
                let Some(rows) = collection.tracks.get(range.start..end) else {
                    return [None, None];
                };
                let mut links = rows.iter().enumerate().filter_map(|(offset, track)| {
                    let (artists, album) =
                        track_links(app, track, playlist, self.tracks.show_album);
                    (artists > 0 || album).then_some((range.start + offset, track, artists, album))
                });
                let Some(first) = links.next() else {
                    return [None, None];
                };
                let last = links.next_back().unwrap_or(first);
                let endpoint =
                    |(row, track, artists, album): (_, &Track, _, _), link| FocusEndpoint {
                        row,
                        id: track.id.clone(),
                        artists,
                        album,
                        link,
                    };
                let first = endpoint(first, 0);
                let last = endpoint(last, last.2 + usize::from(last.3) - 1);
                let last = (first != last).then_some(last);
                [Some(first), last]
            })
            .unwrap_or_default()
    }

    fn proxy(&self, endpoint: FocusEndpoint, cx: &mut App) -> AnyElement {
        let FocusEndpoint {
            row,
            id,
            artists,
            album,
            link,
        } = endpoint;
        let handles = self.link_focus(row, &id, artists, album, cx);
        let handle = handles
            .artists
            .get(link)
            .or(handles.album.as_ref())
            .unwrap();
        focus_proxy(row, link, handle)
    }

    fn close_gap(&self, cx: &mut App) -> [Option<AnyElement>; 2] {
        let Some(gap) = self.gap.borrow_mut().close() else {
            return [None, None];
        };
        // A clipped run has no other tab stops. Register its two entrances
        // together before the next materialized row, preserving native order.
        self.gap_endpoints(gap, cx)
            .map(|endpoint| endpoint.map(|endpoint| self.proxy(endpoint, cx)))
    }

    pub(super) fn pin(&self, index: usize) -> TrackInteractionPin {
        TrackInteractionPin {
            index,
            focus: self.focus.clone(),
        }
    }

    /// Reserves the extent of consecutive rows and builds those near the clip.
    pub(super) fn run(
        &self,
        rows: Range<usize>,
        row_height: Pixels,
        window: &Window,
        build: Rc<DeferredTrackRenderer>,
    ) -> AnyElement {
        let viewport = self.clone();
        let overscan = row_height.max(rems(4.).to_pixels(window.rem_size()));
        viewport_run(
            rows.len(),
            row_height,
            Pixels::ZERO,
            overscan,
            move |nearby, window, cx| viewport.materialize(rows, nearby, &*build, window, cx),
        )
        .into_any_element()
    }

    fn materialize(
        &self,
        rows: Range<usize>,
        nearby: Range<usize>,
        build: &DeferredTrackRenderer,
        window: &mut Window,
        cx: &mut App,
    ) -> RunContent {
        let state = self.focus.borrow();
        let pinned = [state.focused_row, state.pressed_favorite, state.queue_swipe];
        drop(state);
        let mut mounted: Vec<_> = nearby
            .map(|slot| rows.start + slot)
            .chain(
                pinned
                    .into_iter()
                    .flatten()
                    .filter(|row| rows.contains(row)),
            )
            .collect();
        mounted.sort_unstable();
        mounted.dedup();

        let mut content = RunContent::with_capacity(mounted.len() + 4);
        let mut place = |row: usize, elements: [Option<AnyElement>; 2]| {
            let slot = row - rows.start;
            content.extend(
                elements
                    .into_iter()
                    .flatten()
                    .map(|element| (slot, element)),
            );
        };
        let mut next = rows.start;
        for row in mounted {
            self.gap.borrow_mut().visit(next..row);
            place(row, self.close_gap(cx));
            place(row, [build(row, window, cx), None]);
            next = row + 1;
        }
        self.gap.borrow_mut().visit(next..rows.end);
        if rows.end == self.tracks.len {
            place(rows.end - 1, self.close_gap(cx));
        }
        content
    }
}

#[cfg(test)]
mod tests {
    use super::OffscreenGap;

    #[test]
    fn gap_spans_only_the_clipped_rows() {
        let mut gap = OffscreenGap::default();
        assert_eq!(gap.close(), None);
        gap.visit(2..2);
        assert_eq!(gap.close(), None);
        gap.visit(3..5);
        gap.visit(5..8);
        assert_eq!(gap.close(), Some(3..8));
        gap.visit(9..10);
        assert_eq!(gap.close(), Some(9..10));
    }
}
