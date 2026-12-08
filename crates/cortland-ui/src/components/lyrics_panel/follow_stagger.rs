use std::{
    collections::VecDeque,
    time::{Duration, Instant},
};

const ROW_DELAY: Duration = Duration::from_millis(16);
const MAX_DELAY: Duration = Duration::from_millis(48);

#[derive(Clone, Default)]
pub(super) struct FollowStagger {
    samples: VecDeque<(Instant, f32)>,
}

impl FollowStagger {
    pub(super) fn record(&mut self, now: Instant, offset: f32) {
        self.samples.push_back((now, offset));
        while self.samples.len() > 2 && now.duration_since(self.samples[1].0) >= MAX_DELAY {
            self.samples.pop_front();
        }
    }

    pub(super) fn row_offset(&self, row: usize, anchor: f32) -> f32 {
        let Some(&(now, current)) = self.samples.back() else {
            return 0.0;
        };
        let distance = (row as f32 - (anchor - 1.0).max(0.0)).clamp(0.0, 3.0);
        let target = now - ROW_DELAY.mul_f32(distance);
        let mut before = self.samples[0];
        for &after in self.samples.iter().skip(1) {
            if after.0 >= target {
                let fraction = target.saturating_duration_since(before.0).as_secs_f32()
                    / after.0.duration_since(before.0).as_secs_f32().max(1e-6);
                return current - (before.1 + (after.1 - before.1) * fraction);
            }
            before = after;
        }
        current - before.1
    }

    pub(super) fn is_moving(&self) -> bool {
        self.samples
            .front()
            .zip(self.samples.back())
            .is_some_and(|(first, last)| first.1 != last.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn later_rows_follow_at_sixteen_millisecond_intervals() {
        let mut stagger = FollowStagger::default();
        let now = Instant::now();
        for t in 0..=64 {
            stagger.record(now + Duration::from_millis(t), t as f32);
        }
        assert_eq!(stagger.row_offset(3, 4.0), 0.0);
        assert_eq!(stagger.row_offset(4, 4.0), 16.0);
        assert_eq!(stagger.row_offset(5, 4.0), 32.0);
        assert_eq!(stagger.row_offset(6, 4.0), 48.0);
        assert_eq!(stagger.row_offset(5, 4.5), 24.0);
        stagger.record(now + Duration::from_millis(128), 64.0);
        assert!(!stagger.is_moving());
    }
}
