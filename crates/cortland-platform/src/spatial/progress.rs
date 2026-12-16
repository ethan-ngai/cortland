use std::{
    cell::Cell,
    time::{Duration, Instant},
};

const STALL_INTERVAL: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy)]
struct Observation {
    frame: i64,
    since: Instant,
    retried: bool,
}

#[derive(Default)]
pub(super) struct ClockWatch(Cell<Option<Observation>>);

#[derive(Debug, PartialEq)]
pub(super) enum Action {
    Wait,
    Restart,
    Failed,
}

impl ClockWatch {
    pub(super) fn reset(&self) {
        self.0.set(None);
    }

    pub(super) fn observe(&self, frame: i64, queued_until: i64, now: Instant) -> Action {
        if frame >= queued_until {
            self.reset();
            return Action::Wait;
        }
        let previous = self.0.get().filter(|sample| sample.frame == frame);
        if let Some(sample) = previous {
            if now.duration_since(sample.since) < STALL_INTERVAL {
                return Action::Wait;
            }
            if sample.retried {
                return Action::Failed;
            }
        }
        self.0.set(Some(Observation {
            frame,
            since: now,
            retried: previous.is_some(),
        }));
        if previous.is_some() {
            Action::Restart
        } else {
            Action::Wait
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Action::*, *};

    #[test]
    fn retries_once_per_stall_and_ignores_pauses_and_empty_queues() {
        let watch = ClockWatch::default();
        let start = Instant::now();
        let observe = |frame, end, n| watch.observe(frame, end, start + STALL_INTERVAL * n);
        assert_eq!(observe(0, 10, 0), Wait);
        assert_eq!(observe(0, 20, 0), Wait);
        assert_eq!(observe(0, 20, 1), Restart);
        assert_eq!(observe(1, 20, 2), Wait);
        assert_eq!(observe(1, 20, 3), Restart);
        assert_eq!(observe(1, 20, 4), Failed);
        assert_eq!(observe(1, 20, 5), Failed);
        watch.reset();
        assert_eq!(observe(1, 20, 10), Wait);
        assert_eq!(observe(20, 20, 20), Wait);
        assert_eq!(observe(20, 30, 30), Wait);
    }
}
