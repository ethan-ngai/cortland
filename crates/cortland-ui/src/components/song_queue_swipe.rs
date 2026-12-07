use super::scroll_gesture::{SCROLL_GESTURE_GAP, dominant_axis};
use crate::{app::CortlandApp, theme::CortlandTheme};
use cortland_core::{ArtistTopSong, QueuePlacement};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{rc::Rc, time::Duration};

const COMMIT_DISTANCE: f32 = 72.;
const REVEAL_WIDTH: f32 = 112.;
const SWIPE_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.9);

#[derive(Default)]
struct SwipeState {
    travel: Point<Pixels>,
    claimed: Option<bool>,
    started: bool,
    timer: Option<Task<()>>,
}

pub(crate) struct SongQueueSwipe {
    label: &'static str,
    commit: Rc<dyn Fn(&mut App)>,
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
        let placement = app.contextual_queue_placement();
        let entity = cx.weak_entity();
        let id = id.to_owned();
        Some(Self {
            label: match placement {
                QueuePlacement::Next => "Play Next",
                QueuePlacement::Last => "Add to Queue",
            },
            commit: Rc::new(move |cx| {
                let _ = entity.update(cx, |app, cx| {
                    app.enqueue_song(&id, artist_song.as_ref(), placement, cx)
                });
            }),
        })
    }

    pub(crate) fn play_next(commit: impl Fn(&mut App) + 'static) -> Self {
        Self {
            label: "Play Next",
            commit: Rc::new(commit),
        }
    }

    pub(crate) fn wrap(
        self,
        id: SharedString,
        row: impl IntoElement,
        theme: CortlandTheme,
        window: &mut Window,
        cx: &mut App,
    ) -> impl IntoElement {
        window.with_id(ElementId::from(id), |window| {
            let state = window.use_keyed_state("queue-swipe", cx, |_, _| SwipeState::default());
            let snapshot = state.read(cx);
            let distance = if snapshot.claimed == Some(true) {
                f32::from(snapshot.travel.x)
            } else {
                0.
            };
            let offset = spring(
                "queue-swipe-offset",
                distance.clamp(0., REVEAL_WIDTH),
                SWIPE_SPRING.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0., REVEAL_WIDTH);
            let armed = spring(
                "queue-swipe-armed",
                f32::from(distance >= COMMIT_DISTANCE),
                SWIPE_SPRING,
                window,
                cx,
            )
            .clamp(0., 1.);
            let color = theme.row_active.blend(theme.row_hover);
            div()
                .id("queue-swipe-input")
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
                                    ..SwipeState::default()
                                };
                            }
                            TouchPhase::Ended | TouchPhase::Cancelled => {
                                let handled = swipe.claimed == Some(true);
                                let commit = handled
                                    && swipe.travel.x >= px(COMMIT_DISTANCE)
                                    && event.touch_phase == TouchPhase::Ended;
                                *swipe = SwipeState {
                                    claimed: handled.then_some(true),
                                    ..SwipeState::default()
                                };
                                if handled {
                                    cx.stop_propagation();
                                    cx.notify();
                                }
                                if commit {
                                    (self.commit)(cx);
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
                        swipe.travel += delta;
                        if swipe.claimed.is_none()
                            && swipe.travel.x.abs().max(swipe.travel.y.abs()) >= px(6.)
                        {
                            swipe.claimed = dominant_axis(swipe.travel)
                                .map(|axis| axis == Axis::Horizontal && swipe.travel.x > px(0.));
                        }
                        if swipe.claimed == Some(true) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                        let commit = self.commit.clone();
                        let quiet = if swipe.started {
                            Duration::from_millis(500)
                        } else {
                            SCROLL_GESTURE_GAP
                        };
                        swipe.timer = Some(cx.spawn(async move |_, cx| {
                            cx.background_executor().timer(quiet).await;
                            let _ = weak.update(cx, |swipe, cx| {
                                let should_commit = !swipe.started
                                    && swipe.claimed == Some(true)
                                    && swipe.travel.x >= px(COMMIT_DISTANCE);
                                // Devices without phase events settle once input goes quiet.
                                *swipe = SwipeState::default();
                                cx.notify();
                                if should_commit {
                                    commit(cx);
                                }
                            });
                        }));
                    });
                })
                .when(offset >= 1., |container| {
                    container.child(
                        div()
                            .absolute()
                            .top_0()
                            .bottom_0()
                            .when(theme.reduce_motion, |el| el.right_0())
                            .when(!theme.reduce_motion, |el| el.left_0())
                            .w(px(if theme.reduce_motion {
                                REVEAL_WIDTH
                            } else {
                                offset
                            }))
                            .overflow_hidden()
                            .rounded_md()
                            .bg(if theme.reduce_motion {
                                theme.settings_surface
                            } else {
                                color
                            })
                            .flex()
                            .items_center()
                            .child(
                                div()
                                    .w(px(REVEAL_WIDTH))
                                    .flex_none()
                                    .pl_3()
                                    .text_sm()
                                    .text_color(theme.text_primary)
                                    .opacity(0.75 + 0.25 * armed)
                                    .child(self.label),
                            ),
                    )
                })
                .child(
                    div()
                        .relative()
                        .left(px(if theme.reduce_motion { 0. } else { offset }))
                        .child(row),
                )
        })
    }
}
