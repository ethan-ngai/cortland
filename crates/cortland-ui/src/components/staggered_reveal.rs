use gpui_kit::{
    App, ElementId, Entity, Window,
    base::{Spring, Stagger, StaggerOrigin, spring},
};
use std::time::{Duration, Instant};

const GROUPS: usize = 8;
const STAGGER: Stagger = Stagger::new(Duration::from_millis(16), StaggerOrigin::First);
const FADE: Spring = Spring::new(Duration::from_millis(100)).with_epsilon(0.01);

pub(crate) struct StaggeredReveal {
    len: usize,
    batches: Vec<Batch>,
}

struct Batch {
    start: usize,
    end: usize,
    started_at: Instant,
    opacity: [f32; GROUPS],
}

impl StaggeredReveal {
    /// Keep existing rows visible while newly appended rows fade in order.
    pub(crate) fn sample(
        id: ElementId,
        len: usize,
        reduce_motion: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Entity<Self> {
        window.with_id(id, |window| {
            let state = window.use_keyed_state("rows", cx, |_, _| Self {
                len,
                batches: Vec::new(),
            });
            if state.read(cx).len == len && state.read(cx).batches.is_empty() {
                return state;
            }

            let now = cx.background_executor().now();
            let reduce_motion = reduce_motion || cx.reduce_motion();
            state.update(cx, |state, cx| {
                if reduce_motion || len < state.len {
                    state.batches.clear();
                } else if len > state.len {
                    state.batches.push(Batch {
                        start: state.len,
                        end: len,
                        started_at: now,
                        opacity: [0.; GROUPS],
                    });
                }
                state.len = len;

                state.batches.retain_mut(|batch| {
                    let elapsed = now.saturating_duration_since(batch.started_at);
                    let groups = (batch.end - batch.start).min(GROUPS);
                    if elapsed.is_zero() || elapsed < STAGGER.delay(groups - 1, groups) {
                        window.request_animation_frame();
                    }
                    // Seed the springs before retargeting. The final group includes the tail.
                    for (group, opacity) in batch.opacity[..groups].iter_mut().enumerate() {
                        let ready = !elapsed.is_zero() && elapsed >= STAGGER.delay(group, groups);
                        *opacity = spring(batch.start + group, f32::from(ready), FADE, window, cx)
                            .clamp(0., 1.);
                    }
                    batch.opacity[groups - 1] < 1.
                });
            });
            state
        })
    }

    pub(crate) fn opacity(&self, index: usize) -> f32 {
        self.batches
            .iter()
            .find(|batch| (batch.start..batch.end).contains(&index))
            .map_or(1., |batch| {
                batch.opacity[(index - batch.start).min(GROUPS - 1)]
            })
    }
}
