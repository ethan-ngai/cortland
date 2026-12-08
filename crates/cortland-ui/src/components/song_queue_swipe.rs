use super::{
    glass::icon,
    scroll_edge_blur::{ScrollEdgeSurface, slide_edge_blur},
    scroll_gesture::{SCROLL_GESTURE_GAP, dominant_axis},
};
use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    theme::{COMPACT_SCROLL_EDGE_LENGTHS, CortlandTheme},
};
use cortland_core::{ArtistTopSong, QueuePlacement};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{rc::Rc, time::Duration};

const FIRST_STOP: f32 = 58.;
const SECOND_STOP: f32 = 114.;
const RELEASE_MARGIN: f32 = 10.;
const SWIPE_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.9);

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum SwipeStop {
    #[default]
    Free,
    First,
    Second,
}

impl SwipeStop {
    fn at(self, distance: f32, two_stops: bool) -> Self {
        // Require a deliberate reverse motion before leaving a snapped position.
        if two_stops
            && (distance >= SECOND_STOP
                || self == Self::Second && distance >= SECOND_STOP - RELEASE_MARGIN)
        {
            Self::Second
        } else if distance >= FIRST_STOP
            || self != Self::Free && distance >= FIRST_STOP - RELEASE_MARGIN
        {
            Self::First
        } else {
            Self::Free
        }
    }

    fn offset(self, distance: f32) -> f32 {
        match self {
            Self::Free => distance.clamp(0., FIRST_STOP),
            Self::First => FIRST_STOP,
            Self::Second => SECOND_STOP,
        }
    }

    fn placement(self, two_stops: bool) -> Option<QueuePlacement> {
        match self {
            Self::Free => None,
            Self::First if two_stops => Some(QueuePlacement::Last),
            _ => Some(QueuePlacement::Next),
        }
    }
}

#[derive(Default)]
struct SwipeState {
    travel: Point<Pixels>,
    claimed: Option<bool>,
    started: bool,
    two_stops: bool,
    stop: SwipeStop,
    shown: Option<QueuePlacement>,
    timer: Option<Task<()>>,
    pin: Option<SwipePin>,
}

impl SwipeState {
    fn finish(&mut self, keep_momentum: bool) -> Option<QueuePlacement> {
        let placement = self.stop.placement(self.two_stops);
        *self = Self {
            shown: self.shown,
            claimed: keep_momentum.then_some(true),
            ..Self::default()
        };
        placement
    }
}

struct SwipePin(Rc<dyn Fn(bool)>);

impl Drop for SwipePin {
    fn drop(&mut self) {
        (self.0)(false);
    }
}

type SwipeCommit = dyn Fn(QueuePlacement, &mut App);

pub(crate) struct SongQueueSwipe {
    two_stops: bool,
    commit: Rc<SwipeCommit>,
    pin: Option<Rc<dyn Fn(bool)>>,
}

impl SongQueueSwipe {
    pub(crate) fn for_song(
        app: &CortlandApp,
        id: &str,
        artist_song: Option<(String, ArtistTopSong)>,
        cx: &Context<CortlandApp>,
    ) -> Option<Self> {
        if app.playback_pending() {
            return None;
        }
        let two_stops = app.has_upcoming_tracks();
        let entity = cx.weak_entity();
        let id = id.to_owned();
        Some(Self {
            two_stops,
            pin: None,
            commit: Rc::new(move |placement, cx| {
                let _ = entity.update(cx, |app, cx| {
                    app.enqueue_song(&id, artist_song.as_ref(), placement, cx)
                });
            }),
        })
    }

    pub(crate) fn reorder(commit: impl Fn(QueuePlacement, &mut App) + 'static) -> Self {
        Self {
            two_stops: true,
            commit: Rc::new(commit),
            pin: None,
        }
    }

    pub(crate) fn pin_while_swiping(mut self, pin: impl Fn(bool) + 'static) -> Self {
        self.pin = Some(Rc::new(pin));
        self
    }

    pub(crate) fn wrap(
        self,
        id: SharedString,
        row: impl IntoElement,
        theme: CortlandTheme,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        window.with_id(ElementId::from(id.clone()), |window| {
            let state = window.use_keyed_state("queue-swipe", cx, |_, _| SwipeState::default());
            let snapshot = state.read(cx);
            let stop = snapshot.stop;
            let shown = snapshot.shown;
            let distance = if snapshot.claimed == Some(true) {
                f32::from(snapshot.travel.x)
            } else {
                0.
            };
            let offset = spring(
                "queue-swipe-offset",
                stop.offset(distance),
                SWIPE_SPRING.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0., SECOND_STOP);
            let motion = SWIPE_SPRING.with_travel(!theme.reduce_motion);
            let visible = spring(
                "queue-swipe-glyph-opacity",
                f32::from(distance > 0.),
                motion,
                window,
                cx,
            )
            .clamp(0., 1.);
            let first = if self.two_stops {
                QueuePlacement::Last
            } else {
                QueuePlacement::Next
            };
            let play_next = shown.unwrap_or(first) == QueuePlacement::Next;
            let emphasis = spring(
                "queue-swipe-glyph-position",
                f32::from(play_next),
                motion,
                window,
                cx,
            )
            .clamp(0., 1.);
            let color = theme.queue_swipe_background(emphasis);
            let label = if play_next {
                "Play Next"
            } else {
                "Add to Queue"
            };
            div()
                .id(id)
                .relative()
                .w_full()
                .min_w_0()
                .flex_none()
                .overflow_hidden()
                .on_scroll(move |event, _, cx| {
                    let ScrollDelta::Pixels(delta) = event.delta else {
                        return;
                    };
                    if cx.has_active_drag() {
                        return;
                    }
                    let weak = state.downgrade();
                    state.update(cx, |swipe, cx| {
                        match event.touch_phase {
                            TouchPhase::Started => {
                                *swipe = SwipeState {
                                    started: true,
                                    two_stops: self.two_stops,
                                    shown: Some(first),
                                    ..SwipeState::default()
                                };
                            }
                            TouchPhase::Ended | TouchPhase::Cancelled => {
                                let handled = swipe.claimed == Some(true);
                                let placement = swipe.finish(handled);
                                if handled {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                                if event.touch_phase == TouchPhase::Ended
                                    && let Some(placement) = placement
                                {
                                    (self.commit)(placement, cx);
                                }
                                return;
                            }
                            // Phased devices can emit momentum after liftoff.
                            TouchPhase::Moved
                                if !swipe.started
                                    && (cfg!(target_os = "macos")
                                        || event.source == ScrollSource::Touch) =>
                            {
                                if swipe.claimed == Some(true) {
                                    cx.stop_propagation();
                                }
                                return;
                            }
                            TouchPhase::Moved => {}
                        }
                        if !swipe.started && swipe.travel == Point::default() {
                            swipe.two_stops = self.two_stops;
                            swipe.shown = Some(first);
                        }
                        swipe.travel += delta;
                        if swipe.claimed.is_none()
                            && swipe.travel.x.abs().max(swipe.travel.y.abs()) >= px(6.)
                        {
                            swipe.claimed = dominant_axis(swipe.travel)
                                .map(|axis| axis == Axis::Horizontal && swipe.travel.x > px(0.));
                        }
                        if swipe.claimed == Some(true) {
                            if swipe.pin.is_none()
                                && let Some(pin) = &self.pin
                            {
                                pin(true);
                                swipe.pin = Some(SwipePin(pin.clone()));
                            }
                            let distance = f32::from(swipe.travel.x);
                            swipe.stop = swipe.stop.at(distance, swipe.two_stops);
                            swipe.shown =
                                Some(swipe.stop.placement(swipe.two_stops).unwrap_or(first));
                            cx.stop_propagation();
                            cx.notify();
                        }
                        if !swipe.started {
                            let commit = self.commit.clone();
                            swipe.timer = Some(cx.spawn(async move |_, cx| {
                                // Devices without phase events settle once input goes quiet.
                                cx.background_executor().timer(SCROLL_GESTURE_GAP).await;
                                let _ = weak.update(cx, |swipe, cx| {
                                    let placement = swipe.finish(false);
                                    cx.notify();
                                    if let Some(placement) = placement {
                                        commit(placement, cx);
                                    }
                                });
                            }));
                        }
                    });
                })
                .child(
                    div()
                        .relative()
                        .left(px(if theme.reduce_motion { 0. } else { offset }))
                        .child(row),
                )
                .when(offset >= 1., |container| {
                    container.child(
                        div()
                            .id("queue-swipe-action")
                            .aria_label(label)
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .when(theme.reduce_motion, |el| el.right_0())
                            .when(!theme.reduce_motion, |el| el.left_0())
                            .w(if theme.reduce_motion {
                                rems(2.75).to_pixels(window.rem_size())
                            } else {
                                px(offset)
                            })
                            .overflow_hidden()
                            .rounded_md()
                            .bg(color)
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(rems(2.75))
                                    .flex_none()
                                    .flex()
                                    .justify_center()
                                    .opacity(visible)
                                    .child(queue_action_glyph(
                                        rems(1.125).to_pixels(window.rem_size()),
                                        emphasis,
                                        theme.text_primary,
                                    )),
                            ),
                    )
                })
                .when(offset >= 1. && !theme.reduce_motion, |container| {
                    container.child(slide_edge_blur(
                        px(offset),
                        ScrollEdgeSurface::Glass {
                            fallback: theme.settings_surface,
                        },
                        COMPACT_SCROLL_EDGE_LENGTHS[1],
                    ))
                })
        })
    }
}

fn queue_action_glyph(side: Pixels, play_next: f32, color: Hsla) -> Div {
    let unit = side / 24.;
    let line = |center: f32, emphasis: f32| {
        let height = unit * (1.55 + 1.2 * emphasis);
        div()
            .absolute()
            .left(unit * 7.)
            .top(unit * center - height / 2.)
            .w(unit * 15.5)
            .h(height)
            .rounded((height / 2.).min(unit * 1.1))
            .bg(color)
    };
    div()
        .relative()
        .size(side)
        .flex_none()
        .child(line(6., play_next))
        .child(line(10.175, 0.))
        .child(line(14.325, 0.))
        .child(line(18., 1. - play_next))
        .child(
            div()
                .absolute()
                .left(unit * -0.6)
                .top(unit * (2.15 + 12. * (1. - play_next)))
                .child(icon(CortlandIcon::Play, unit * 8., color)),
        )
}

#[cfg(test)]
mod tests {
    use super::{FIRST_STOP, QueuePlacement, SECOND_STOP, SwipeStop};

    #[test]
    fn empty_queue_has_one_play_next_stop() {
        let stop = SwipeStop::Free.at(SECOND_STOP + 20., false);
        assert_eq!(stop.placement(false), Some(QueuePlacement::Next));
        assert_eq!(stop.offset(SECOND_STOP + 20.), FIRST_STOP);
    }

    #[test]
    fn occupied_queue_locks_to_append_then_play_next() {
        let append = SwipeStop::Free.at(FIRST_STOP + 20., true);
        assert_eq!(append.placement(true), Some(QueuePlacement::Last));
        assert_eq!(append.offset(FIRST_STOP + 20.), FIRST_STOP);
        let next = append.at(SECOND_STOP, true);
        assert_eq!(next.placement(true), Some(QueuePlacement::Next));
        assert_eq!(
            next.at(SECOND_STOP - 1., true).offset(SECOND_STOP - 1.),
            SECOND_STOP
        );
        let reversed = next.at(FIRST_STOP + 2., true);
        assert_eq!(reversed.placement(true), Some(QueuePlacement::Last));
        assert_eq!(reversed.at(0., true).placement(true), None);
    }
}
