use super::{COLLECTION_BOTTOM_INSET, COLLECTION_TOP_INSET, TRACK_JUMP_SPRING};
use crate::{app::CortlandApp, components::viewport_visual::viewport_elements};
use cortland_core::{Collection, CollectionKind};
use gpui_kit::{base::spring, *};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

#[derive(Clone, Default)]
pub(super) struct TrackLinkFocus {
    pub(super) artist: Option<FocusHandle>,
    pub(super) album: Option<FocusHandle>,
}

impl TrackLinkFocus {
    fn contains(&self, handle: &FocusHandle) -> bool {
        self.artist.as_ref() == Some(handle) || self.album.as_ref() == Some(handle)
    }
}

struct TrackOccurrenceFocus {
    id: String,
    artist_enabled: bool,
    album_enabled: bool,
}

#[derive(Default)]
struct TrackViewportFocus {
    rows: Vec<TrackOccurrenceFocus>,
    // Only visible rows and clipped-run boundaries need native focus handles.
    links: HashMap<usize, TrackLinkFocus>,
    previous: Option<FocusHandle>,
    focused_row: Option<usize>,
    pressed_heart: Option<usize>,
    queue_swipe: Option<usize>,
    reveal: Option<FocusReveal>,
}

struct FocusReveal {
    target: Pixels,
    applied: Pixels,
}

impl FocusReveal {
    fn for_row(index: usize, scroll: &ScrollHandle) -> Option<Self> {
        // Only playlists have destination links in their track rows. The hero
        // is their sole item preceding the first track.
        let row = scroll.bounds_for_item(index + 1)?;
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
    pub(super) fn set_heart(&self, active: bool) {
        self.set(active, |state| &mut state.pressed_heart);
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
}

#[derive(Default)]
struct OffscreenGap {
    first: Option<usize>,
    last: Option<usize>,
}

impl OffscreenGap {
    fn visit(&mut self, index: usize, artist_enabled: bool, album_enabled: bool) -> Option<usize> {
        let artist = artist_enabled.then_some(index * 2);
        let album = album_enabled.then_some(index * 2 + 1);
        self.last = album.or(artist).or(self.last);
        let first = artist.or(album);
        if self.first.is_some() {
            None
        } else {
            self.first = first;
            first
        }
    }

    fn close(&mut self) -> Option<usize> {
        let gap = std::mem::take(self);
        gap.last.filter(|last| Some(*last) != gap.first)
    }
}

impl TrackViewportFocus {
    fn link(&mut self, index: usize, album: bool, cx: &mut App) -> Option<&FocusHandle> {
        let row = &self.rows[index];
        let enabled = if album {
            row.album_enabled
        } else {
            row.artist_enabled
        };
        if !enabled {
            return None;
        }
        let links = self.links.entry(index).or_default();
        let slot = if album {
            &mut links.album
        } else {
            &mut links.artist
        };
        Some(slot.get_or_insert_with(|| cx.focus_handle().tab_stop(true)))
    }

    fn focus_proxy(&mut self, index: usize, cx: &mut App) -> Option<AnyElement> {
        let handle = self.link(index / 2, !index.is_multiple_of(2), cx)?;
        Some(
            div()
                .id(("offscreen-track-link", index))
                .size_0()
                .track_focus(handle)
                .into_any_element(),
        )
    }
}

impl TrackViewport {
    pub(super) fn prepare(
        collection: &Collection,
        app: &CortlandApp,
        show_album: bool,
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
            if state.rows.len() > collection.tracks.len() {
                state
                    .links
                    .retain(|&index, _| index < collection.tracks.len());
                state.rows.truncate(collection.tracks.len());
            }
            for (index, track) in collection.tracks.iter().enumerate() {
                if index == state.rows.len() {
                    state.rows.push(TrackOccurrenceFocus {
                        id: track.id.clone(),
                        artist_enabled: false,
                        album_enabled: false,
                    });
                }
                let row = &mut state.rows[index];
                if row.id != track.id {
                    row.id.clone_from(&track.id);
                    state.links.remove(&index);
                }
                let artist_enabled =
                    playlist && !track.artist.trim().is_empty() && app.can_open_track_artist(track);
                let album_enabled = show_album && app.track_album_id(track).is_some();
                if (row.artist_enabled && !artist_enabled || row.album_enabled && !album_enabled)
                    && let Some(links) = state.links.get_mut(&index)
                {
                    if !artist_enabled {
                        links.artist = None;
                    }
                    if !album_enabled {
                        links.album = None;
                    }
                }
                row.artist_enabled = artist_enabled;
                row.album_enabled = album_enabled;
            }

            let current = window.focused(cx);
            if current != state.previous {
                state.focused_row = current.as_ref().and_then(|handle| {
                    state
                        .links
                        .iter()
                        .find_map(|(&index, links)| links.contains(handle).then_some(index))
                });
                state.previous = current;
                state.reveal = state
                    .focused_row
                    .filter(|_| playlist && window.last_input_was_keyboard())
                    .and_then(|index| FocusReveal::for_row(index, app.stage_scroll()));
            }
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
        }
    }

    pub(super) fn link_focus(&self, index: usize, cx: &mut App) -> TrackLinkFocus {
        let mut state = self.focus.borrow_mut();
        TrackLinkFocus {
            artist: state.link(index, false, cx).cloned(),
            album: state.link(index, true, cx).cloned(),
        }
    }

    pub(super) fn pin(&self, index: usize) -> TrackInteractionPin {
        TrackInteractionPin {
            index,
            focus: self.focus.clone(),
        }
    }

    pub(super) fn reserve(
        &self,
        index: usize,
        height: f32,
        build: Rc<DeferredTrackRenderer>,
    ) -> AnyElement {
        let focus = self.focus.clone();
        let gap = self.gap.clone();
        viewport_elements(
            size(relative(1.).into(), rems(height).into()),
            move |bounds, window, cx| {
                let overscan = bounds
                    .size
                    .height
                    .max(rems(4.).to_pixels(window.rem_size()));
                let clip = window.content_mask().bounds.dilate(overscan);
                let state = focus.borrow();
                let pinned = [state.focused_row, state.pressed_heart, state.queue_swipe]
                    .contains(&Some(index));
                if pinned || clip.intersects(&bounds) {
                    drop(state);
                    let prior = gap
                        .borrow_mut()
                        .close()
                        .and_then(|stop| focus.borrow_mut().focus_proxy(stop, cx));
                    return [prior, build(index, window, cx)];
                }
                // A dirty focus change is redrawn before GPUI dispatches the next key.
                // Keep both entrances to each clipped run in native tab order.
                let row = &state.rows[index];
                let mut gap = gap.borrow_mut();
                let first = gap.visit(index, row.artist_enabled, row.album_enabled);
                let last = if index + 1 == state.rows.len() {
                    gap.close()
                } else {
                    None
                };
                drop(state);
                [
                    first.and_then(|stop| focus.borrow_mut().focus_proxy(stop, cx)),
                    last.and_then(|stop| focus.borrow_mut().focus_proxy(stop, cx)),
                ]
            },
        )
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::OffscreenGap;

    #[test]
    fn gap_skips_empty_rows_and_does_not_repeat_a_single_link() {
        let mut gap = OffscreenGap::default();
        assert_eq!(gap.visit(0, false, false), None);
        assert_eq!(gap.visit(1, false, true), Some(3));
        assert_eq!(gap.visit(2, false, false), None);
        assert_eq!(gap.close(), None);
    }

    #[test]
    fn materialized_rows_end_each_gap_at_its_last_eligible_link() {
        let mut gap = OffscreenGap::default();
        assert_eq!(gap.visit(0, true, true), Some(0));
        assert_eq!(gap.visit(1, true, false), None);
        assert_eq!(gap.close(), Some(2));

        assert_eq!(gap.visit(3, true, true), Some(6));
        assert_eq!(gap.visit(4, false, false), None);
        assert_eq!(gap.close(), Some(7));
    }
}
