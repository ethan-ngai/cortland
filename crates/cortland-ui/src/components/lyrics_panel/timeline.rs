//! Timing derived once per lyrics document instead of on every frame.
use super::*;

/// Lifts and sweeps are still to within a thousandth of a pixel by now.
const LIFT_SETTLES: Duration = Duration::from_millis(2_500);
const RELEASE_SETTLES: Duration = Duration::from_millis(700);

pub(super) struct RowTiming {
    pub vocal_end: Option<Duration>,
    /// The end of the last timed syllable of any voice.
    pub sung_until: Option<Duration>,
    /// When the word sweep can look different from one frame to the next.
    moves: Range<Duration>,
    /// The instrumental break that ends as this line starts.
    pub break_before: Option<(Duration, Duration)>,
}

impl RowTiming {
    fn new(lyrics: &[LyricLine], index: usize) -> Self {
        let line = &lyrics[index];
        let mut sung_until = None;
        let mut moves: Option<Range<Duration>> = None;
        for span in timed_spans(line) {
            sung_until = sung_until.max(Some(span.end));
            let settled = (span.start + LIFT_SETTLES).max(span.end + RELEASE_SETTLES);
            let range = moves.get_or_insert(span.start..settled);
            range.start = range.start.min(span.start);
            range.end = range.end.max(settled);
        }
        Self {
            vocal_end: line.vocal_end(),
            sung_until,
            moves: moves.unwrap_or_default(),
            break_before: instrumental_break_before(lyrics, index),
        }
    }

    pub(super) fn is_moving(&self, playhead: Duration) -> bool {
        self.moves.contains(&playhead)
    }
}

fn timed_spans(line: &LyricLine) -> impl Iterator<Item = &LyricSpan> {
    line.spans
        .iter()
        .chain(line.romanization.iter().flat_map(|part| &part.spans))
        .chain(line.background.iter().flat_map(|part| {
            part.vocal
                .spans
                .iter()
                .chain(part.romanization.iter().flat_map(|part| &part.spans))
        }))
}

#[derive(Default)]
pub(super) struct Timeline {
    pub rows: Vec<RowTiming>,
    pub has_duet: bool,
    /// When a line, break or sweep begins or ends, in order.
    changes: Vec<Duration>,
}

impl Timeline {
    pub(super) fn new(lyrics: &[LyricLine]) -> Self {
        let rows: Vec<_> = (0..lyrics.len())
            .map(|index| RowTiming::new(lyrics, index))
            .collect();
        let mut changes: Vec<_> = lyrics
            .iter()
            .zip(&rows)
            .flat_map(|(line, row)| {
                [
                    Some(line.start),
                    row.vocal_end,
                    (!row.moves.is_empty()).then_some(row.moves.start),
                    row.break_before.map(|(start, _)| start),
                ]
            })
            .flatten()
            .collect();
        changes.sort_unstable();
        changes.dedup();
        Self {
            has_duet: lyrics
                .iter()
                .any(|line| line.vocalist == LyricVocalist::Secondary),
            rows,
            changes,
        }
    }

    pub(super) fn changes_within(&self, playhead: Duration, window: Duration) -> bool {
        let next = self.changes.partition_point(|at| *at <= playhead);
        self.changes
            .get(next)
            .is_some_and(|at| *at <= playhead + window)
    }
}

#[cfg(test)]
mod tests {
    use super::Timeline;
    use crate::components::lyrics_panel::tests::sample_line;
    use cortland_core::LyricSpan;
    use std::time::Duration;

    fn animates(timeline: &Timeline, ms: u64) -> bool {
        let playhead = Duration::from_millis(ms);
        timeline.changes_within(playhead, Duration::from_millis(300))
            || timeline.rows.iter().any(|row| row.is_moving(playhead))
    }

    #[test]
    fn frames_stop_between_words_that_have_settled_and_after_the_final_line() {
        let mut lines = vec![
            sample_line(1000, 2000, "one"),
            sample_line(9000, 9500, "two"),
        ];
        for line in &mut lines {
            line.spans = vec![LyricSpan {
                range: 0..3,
                start: line.start,
                end: line.end.unwrap(),
            }];
        }
        let timeline = Timeline::new(&lines);
        for (ms, expected) in [
            (0, false),
            (700, true),
            (1000, true),
            (3400, true),
            (3600, false),
            (8600, false),
            (8700, true),
            (9000, true),
            (11_400, true),
            (11_600, false),
        ] {
            assert_eq!(animates(&timeline, ms), expected, "{ms}");
        }
        lines[1].spans[0].end = Duration::from_millis(14_000);
        let timeline = Timeline::new(&lines);
        assert!(animates(&timeline, 14_600));
        assert!(!animates(&timeline, 14_800));
    }

    #[test]
    fn untimed_words_only_animate_as_lines_change() {
        let timeline = Timeline::new(&[sample_line(1000, 2000, "one")]);
        assert!(animates(&timeline, 800));
        assert!(!animates(&timeline, 1200));
        assert!(animates(&timeline, 1800));
        assert!(!animates(&timeline, 2000));
    }
}
