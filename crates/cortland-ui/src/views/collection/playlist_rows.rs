use super::{COLLECTION_BOTTOM_INSET, COLLECTION_TOP_INSET, TRACK_JUMP_SPRING};
use crate::{app::CortlandApp, components::viewport_visual::viewport_element};
use cortland_core::Collection;
use gpui_kit::{base::spring, *};
use std::{cell::RefCell, rc::Rc};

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
    links: TrackLinkFocus,
}

#[derive(Default)]
struct PlaylistTrackFocus {
    rows: Vec<TrackOccurrenceFocus>,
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
    focus: Rc<RefCell<PlaylistTrackFocus>>,
}

impl TrackInteractionPin {
    pub(super) fn set_heart(&self, active: bool) {
        self.set(active, |state| &mut state.pressed_heart);
    }

    pub(super) fn set_swipe(&self, active: bool) {
        self.set(active, |state| &mut state.queue_swipe);
    }

    fn set(&self, active: bool, slot: impl FnOnce(&mut PlaylistTrackFocus) -> &mut Option<usize>) {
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
pub(super) struct PlaylistRows(Rc<RefCell<PlaylistTrackFocus>>);

impl PlaylistRows {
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
                Rc::new(RefCell::new(PlaylistTrackFocus::default()))
            })
            .read(cx)
            .clone();
        {
            let mut state = focus.borrow_mut();
            state.rows.truncate(collection.tracks.len());
            for (index, track) in collection.tracks.iter().enumerate() {
                if index == state.rows.len() {
                    state.rows.push(TrackOccurrenceFocus {
                        id: track.id.clone(),
                        links: TrackLinkFocus::default(),
                    });
                }
                let row = &mut state.rows[index];
                if row.id != track.id {
                    row.id.clone_from(&track.id);
                    row.links = TrackLinkFocus::default();
                }
                if !track.artist.trim().is_empty() && app.can_open_track_artist(track) {
                    row.links
                        .artist
                        .get_or_insert_with(|| cx.focus_handle().tab_stop(true));
                } else {
                    row.links.artist = None;
                }
                if show_album && app.track_album_id(track).is_some() {
                    row.links
                        .album
                        .get_or_insert_with(|| cx.focus_handle().tab_stop(true));
                } else {
                    row.links.album = None;
                }
            }

            let current = window.focused(cx);
            if current != state.previous {
                state.focused_row = current.as_ref().and_then(|handle| {
                    state.rows.iter().position(|row| row.links.contains(handle))
                });
                state.previous = current;
                state.reveal = state
                    .focused_row
                    .filter(|_| window.last_input_was_keyboard())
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
        Self(focus)
    }

    pub(super) fn link_focus(&self, index: usize) -> TrackLinkFocus {
        self.0.borrow().rows[index].links.clone()
    }

    pub(super) fn pin(&self, index: usize) -> TrackInteractionPin {
        TrackInteractionPin {
            index,
            focus: self.0.clone(),
        }
    }

    pub(super) fn reserve(
        &self,
        index: usize,
        height: f32,
        build: Rc<DeferredTrackRenderer>,
    ) -> AnyElement {
        let focus = self.0.clone();
        viewport_element(
            size(relative(1.).into(), rems(height).into()),
            move |bounds, window, cx| {
                let overscan = bounds
                    .size
                    .height
                    .max(rems(4.).to_pixels(window.rem_size()));
                let clip = window.content_mask().bounds.dilate(overscan);
                let pinned = {
                    let state = focus.borrow();
                    [state.focused_row, state.pressed_heart, state.queue_swipe]
                        .contains(&Some(index))
                };
                if pinned || clip.intersects(&bounds) {
                    return build(index, window, cx);
                }
                let focus = focus.borrow();
                let links = &focus.rows[index].links;
                if links.artist.is_none() && links.album.is_none() {
                    return None;
                }
                // These lightweight slots keep offscreen links in native Tab order.
                Some(
                    div()
                        .children(
                            [links.artist.as_ref(), links.album.as_ref()]
                                .into_iter()
                                .enumerate()
                                .filter_map(|(link, handle)| {
                                    Some(
                                        div()
                                            .id(("offscreen-track-link", index * 2 + link))
                                            .track_focus(handle?),
                                    )
                                }),
                        )
                        .into_any_element(),
                )
            },
        )
        .into_any_element()
    }
}
