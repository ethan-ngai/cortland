//! Row geometry for Playing Next.
//!
//! A queue edit moves long stretches of rows by the same distance, and rows
//! that share a displacement and velocity follow the same spring from then on.
//! The layout therefore animates runs of rows and derives each visible row's
//! position from its run. A settled queue has one run at rest, whatever its
//! length.

use crate::app::{CortlandApp, QueueSection};
use cortland_core::QueuedTrack;
use gpui_kit::{App, SpringConfig, SpringState, Window};
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    hash::{Hash, Hasher},
    sync::{Arc, Weak},
    time::{Duration, Instant},
};

pub(crate) const QUEUE_ROW_STRIDE: f32 = 54.0;
pub(crate) const QUEUE_REORDER_RESPONSE: Duration = Duration::from_millis(280);
pub(crate) const QUEUE_REORDER_DAMPING: f32 = 0.82;
/// How far above its slot a hidden row starts.
pub(crate) const QUEUE_REVEAL_RISE: f32 = 6.;
/// Matches the settling tolerance of `gpui_kit::base::Spring`.
const SETTLED: f32 = 0.001;

fn reorder_spring() -> SpringConfig {
    let frequency = std::f32::consts::TAU / QUEUE_REORDER_RESPONSE.as_secs_f32();
    SpringConfig::new(
        frequency * frequency,
        2. * QUEUE_REORDER_DAMPING * frequency,
        1.,
    )
}

#[derive(Clone, Copy)]
struct Row {
    track: u64,
    occurrence: usize,
    /// Position in the upcoming queue or the Autoplay list.
    offset: usize,
}

impl Row {
    fn new(track: &str, occurrence: usize, offset: usize, autoplay: bool) -> Self {
        let mut hasher = DefaultHasher::new();
        (track, autoplay).hash(&mut hasher);
        Self {
            track: hasher.finish(),
            occurrence,
            offset,
        }
    }

    fn key(self) -> (u64, usize) {
        (self.track, self.occurrence)
    }
}

/// Rows from `row` onward sit `inset` below an unbroken list.
#[derive(Clone, Copy, PartialEq)]
struct Break {
    row: usize,
    inset: f32,
}

fn inset(breaks: &[Break], row: usize) -> f32 {
    breaks[..breaks.partition_point(|item| item.row <= row)]
        .last()
        .map_or(0., |item| item.inset)
}

fn resting_y(breaks: &[Break], row: usize) -> f32 {
    row as f32 * QUEUE_ROW_STRIDE + inset(breaks, row)
}

/// Consecutive rows with the same offset from their resting positions.
#[derive(Clone, Copy)]
struct Run {
    start: usize,
    motion: SpringState,
}

impl Run {
    fn moving(self) -> bool {
        self.motion.position != 0. || self.motion.velocity != 0.
    }
}

fn push_run(runs: &mut Vec<Run>, start: usize, motion: SpringState) {
    if runs.last().is_none_or(|last| last.motion != motion) {
        runs.push(Run { start, motion });
    }
}

#[derive(Default)]
struct Geometry {
    rows: Vec<Row>,
    breaks: Vec<Break>,
    runs: Vec<Run>,
    /// Highest row edge at or after each run, for the reveal of the row above.
    floors: Vec<f32>,
    updated_at: Option<Instant>,
}

impl Geometry {
    fn y(&self, row: usize) -> f32 {
        let run = self.runs.partition_point(|run| run.start <= row);
        resting_y(&self.breaks, row)
            + run
                .checked_sub(1)
                .map_or(0., |run| self.runs[run].motion.position)
    }

    /// Advance to `now` and adopt new rows. Returns whether rows still move.
    fn update(
        &mut self,
        rows: Option<Vec<Row>>,
        breaks: Vec<Break>,
        now: Instant,
        travel: bool,
    ) -> bool {
        let retargeted = rows.is_some() || breaks != self.breaks;
        let was_moving = self.runs.iter().any(|run| run.moving());
        if !retargeted && !was_moving {
            return false;
        }
        let spring = reorder_spring();
        if travel {
            // The old targets governed the frame that just elapsed.
            let elapsed = self
                .updated_at
                .map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
            let shown = if retargeted {
                self.runs.clone()
            } else {
                Vec::new()
            };
            if was_moving {
                for run in self.runs.iter_mut().filter(|run| run.moving()) {
                    run.motion = spring.step(run.motion, 0., elapsed);
                }
            }
            if retargeted {
                self.runs = self.retarget(rows.as_deref().unwrap_or(&self.rows), &breaks, &shown);
            }
            for run in &mut self.runs {
                if spring.is_settled(run.motion, 0., SETTLED) {
                    run.motion = SpringState::default();
                }
            }
            self.runs
                .dedup_by(|run, previous| run.motion == previous.motion);
        } else {
            self.runs.clear();
        }
        self.updated_at = Some(now);
        if let Some(rows) = rows {
            self.rows = rows;
        }
        self.breaks = breaks;
        let mut floor = f32::INFINITY;
        self.floors.clear();
        for run in self.runs.iter().rev() {
            floor = floor.min(resting_y(&self.breaks, run.start) + run.motion.position);
            self.floors.push(floor);
        }
        self.floors.reverse();
        self.runs.iter().any(|run| run.moving())
    }

    /// Hand each surviving row its current position and velocity against its
    /// new resting position. New rows start at rest. `shown` holds the runs
    /// from the last frame.
    fn retarget(&self, rows: &[Row], breaks: &[Break], shown: &[Run]) -> Vec<Run> {
        let old = &self.rows;
        let shorter = old.len().min(rows.len());
        let same = |(a, b): &(&Row, &Row)| a.key() == b.key();
        let prefix = old.iter().zip(rows).take_while(same).count();
        let suffix = old
            .iter()
            .rev()
            .zip(rows.iter().rev())
            .take(shorter - prefix)
            .take_while(same)
            .count();
        let mut runs = Vec::new();
        self.carry(&mut runs, (breaks, shown), 0, 0, prefix);
        let middle = prefix..old.len() - suffix;
        let mut positions = None;
        let mut row = prefix;
        let end = rows.len() - suffix;
        while row < end {
            let positions = positions.get_or_insert_with(|| {
                middle
                    .clone()
                    .map(|index| (old[index].key(), index))
                    .collect::<HashMap<_, _>>()
            });
            let Some(&from) = positions.get(&rows[row].key()) else {
                push_run(&mut runs, row, SpringState::default());
                row += 1;
                continue;
            };
            let count = old[from..middle.end]
                .iter()
                .zip(&rows[row..end])
                .take_while(same)
                .count();
            self.carry(&mut runs, (breaks, shown), row, from, count);
            row += count;
        }
        self.carry(&mut runs, (breaks, shown), end, old.len() - suffix, suffix);
        runs
    }

    fn carry(
        &self,
        runs: &mut Vec<Run>,
        (breaks, shown): (&[Break], &[Run]),
        to: usize,
        from: usize,
        count: usize,
    ) {
        let mut done = 0;
        while done < count {
            let (new, old) = (to + done, from + done);
            let new_break = breaks.partition_point(|item| item.row <= new);
            let old_break = self.breaks.partition_point(|item| item.row <= old);
            let old_run = self.runs.partition_point(|run| run.start <= old);
            let shift = (old as f32 - new as f32) * QUEUE_ROW_STRIDE + inset(&self.breaks, old)
                - inset(breaks, new);
            let mut motion = SpringState::default();
            // A row sent back before it left keeps still.
            if let Some(run) = old_run.checked_sub(1)
                && (shown[run].motion.velocity != 0. || shown[run].motion.position + shift != 0.)
            {
                motion = self.runs[run].motion;
                motion.position += shift;
            } else if old_run == 0 {
                motion.position = shift;
            }
            push_run(runs, new, motion);
            // The displacement holds until a section or an earlier run changes.
            done = [
                breaks.get(new_break).map(|item| item.row - to),
                self.breaks.get(old_break).map(|item| item.row - from),
                self.runs.get(old_run).map(|run| run.start - from),
            ]
            .into_iter()
            .flatten()
            .fold(count, usize::min);
        }
    }

    fn reveal(&self, row: usize, height: f32) -> f32 {
        // Clipped rows still constrain the row above them. The list edge
        // staggers new tail rows.
        let next_run = self.runs.partition_point(|run| run.start <= row);
        let run_end = self
            .runs
            .get(next_run)
            .map_or(self.rows.len(), |run| run.start);
        let mut bottom = height;
        if row + 1 < run_end {
            bottom = bottom.min(self.y(row + 1));
        }
        if let Some(floor) = self.floors.get(next_run) {
            bottom = bottom.min(*floor);
        }
        ((bottom - (self.y(row) + QUEUE_ROW_STRIDE * 0.45)) / (QUEUE_ROW_STRIDE * 0.55))
            .clamp(0., 1.)
    }

    /// Rows whose resting line can lie between `top` and `bottom`, in order.
    fn rows_between(&self, top: f32, bottom: f32) -> Vec<usize> {
        let mut found = Vec::new();
        let mut collect = |start: usize, end: usize, shift: f32| {
            let edge = |limit: f32| {
                let (mut low, mut high) = (start, end);
                while low < high {
                    let middle = low + (high - low) / 2;
                    if resting_y(&self.breaks, middle) + shift < limit {
                        low = middle + 1;
                    } else {
                        high = middle;
                    }
                }
                low
            };
            found.extend(edge(top)..edge(bottom));
        };
        if self.runs.is_empty() {
            collect(0, self.rows.len(), 0.);
        }
        for (index, run) in self.runs.iter().enumerate() {
            let end = self
                .runs
                .get(index + 1)
                .map_or(self.rows.len(), |next| next.start);
            collect(run.start, end, run.motion.position);
        }
        found
    }
}

/// What the rows were last read from. A queue edit replaces its allocation
/// while this weak reference is held, so the address identifies the contents.
#[derive(Default)]
struct RowSource {
    order: Weak<Vec<QueuedTrack>>,
    start: usize,
    queued_only: bool,
    details: u64,
}

#[derive(Clone, Copy)]
pub(crate) enum QueueRowSource {
    /// Offset from the first upcoming entry.
    Upcoming(usize),
    /// Offset in the Autoplay list.
    Autoplay(usize),
}

pub(crate) struct QueueRowGeometry {
    pub(crate) source: QueueRowSource,
    /// Offset of the next row in the same list.
    pub(crate) below: Option<usize>,
    /// Offsets of the upcoming rows touching this one, with no heading between.
    pub(crate) neighbors: [Option<usize>; 2],
    pub(crate) slot_y: f32,
    pub(crate) reveal_alpha: f32,
}

impl QueueRowGeometry {
    pub(crate) fn top(&self) -> f32 {
        self.slot_y - (1. - self.reveal_alpha) * QUEUE_REVEAL_RISE
    }
}

#[derive(Default)]
pub(crate) struct QueueLayout {
    source: Option<RowSource>,
    /// Upcoming rows read this draw, ahead of the Autoplay rows.
    upcoming: Option<Vec<Row>>,
    upcoming_len: usize,
    unresolved: bool,
    sections: Vec<(usize, QueueSection)>,
    geometry: Geometry,
    height: f32,
}

impl QueueLayout {
    /// Read the upcoming rows when the queue or its song details changed.
    /// `queued_only` leaves out source rows while one song repeats.
    pub(crate) fn read_upcoming(&mut self, app: &CortlandApp, queued_only: bool) {
        let (order, start) = app.queue_order();
        let details = app.queue_details_revision();
        if !self.unresolved
            && let Some(source) = &mut self.source
            && source.order.as_ptr() == Arc::as_ptr(order)
            && source.queued_only == queued_only
            && source.details == details
            && source.start <= start
        {
            let played = start - source.start;
            if played == 0 {
                return;
            }
            if !queued_only {
                // Playback advanced through an unchanged queue.
                source.start = start;
                let rows = &self.geometry.rows[..self.upcoming_len];
                let rows = rows[played.min(rows.len())..].iter().map(|row| Row {
                    offset: row.offset - played,
                    ..*row
                });
                self.upcoming = Some(rows.collect());
                self.read_sections(&order[start..]);
                return;
            }
        }
        let entries = &order[start..];
        self.unresolved = false;
        let mut rows = Vec::with_capacity(entries.len());
        for (offset, entry) in entries.iter().enumerate() {
            if queued_only && entry.placement.is_none() {
                continue;
            }
            if app.library_track(&entry.id).is_some() {
                rows.push(Row::new(&entry.id, entry.source_index, offset, false));
            } else {
                self.unresolved = true;
            }
        }
        self.source = Some(RowSource {
            order: Arc::downgrade(order),
            start,
            queued_only,
            details,
        });
        self.upcoming = Some(rows);
        self.read_sections(entries);
    }

    fn read_sections(&mut self, entries: &[QueuedTrack]) {
        let rows = self.upcoming.as_deref().unwrap_or_default();
        self.upcoming_len = rows.len();
        self.sections.clear();
        for (index, row) in rows.iter().enumerate() {
            let section = QueueSection::for_placement(entries[row.offset].placement);
            if self.sections.last().is_none_or(|last| last.1 != section) {
                self.sections.push((index, section));
            }
        }
    }

    pub(crate) fn has_source(&self) -> bool {
        self.sections
            .iter()
            .any(|(_, section)| *section == QueueSection::Source)
    }

    pub(crate) fn upcoming_len(&self) -> usize {
        self.upcoming_len
    }

    pub(crate) fn autoplay_len(&self) -> usize {
        self.geometry.rows.len() - self.upcoming_len
    }

    /// Resting height of the list, before its own spring.
    pub(crate) fn height(&self) -> f32 {
        self.height
    }

    /// Resting height of the upcoming rows and their headings.
    pub(crate) fn upcoming_height(&self, heading_h: f32) -> f32 {
        self.sections.len() as f32 * heading_h + self.upcoming_len as f32 * QUEUE_ROW_STRIDE
    }

    /// Place the rows below `lead`. `autoplay` holds the space above the
    /// Autoplay rows and their song IDs.
    pub(crate) fn place<'a>(
        &mut self,
        lead: f32,
        heading_h: f32,
        autoplay: (f32, impl Iterator<Item = &'a str>),
        travel: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        let (autoplay_gap, autoplay) = autoplay;
        let autoplay: Vec<_> = autoplay
            .enumerate()
            .map(|(offset, id)| Row::new(id, 0, offset, true))
            .collect();
        let mut inset = lead;
        let mut breaks = vec![Break { row: 0, inset }];
        for &(row, _) in &self.sections {
            inset += heading_h;
            breaks.push(Break { row, inset });
        }
        inset += autoplay_gap;
        breaks.push(Break {
            row: self.upcoming_len,
            inset,
        });
        self.height = (self.upcoming_len + autoplay.len()) as f32 * QUEUE_ROW_STRIDE + inset;
        let mut rows = self.upcoming.take();
        if let Some(rows) = &mut rows {
            rows.extend(autoplay);
        } else {
            let shown = &self.geometry.rows[self.upcoming_len..];
            if !shown
                .iter()
                .map(|row| row.key())
                .eq(autoplay.iter().map(|row| row.key()))
            {
                let upcoming = &self.geometry.rows[..self.upcoming_len];
                rows = Some(upcoming.iter().copied().chain(autoplay).collect());
            }
        }
        let travel = travel && !cx.reduce_motion();
        let now = cx.background_executor().now();
        if self.geometry.update(rows, breaks, now, travel) {
            window.request_animation_frame();
        }
    }

    /// Section headings with their top edge and opacity.
    pub(crate) fn headings(&self, heading_h: f32) -> Vec<(QueueSection, f32, f32)> {
        self.sections
            .iter()
            .map(|&(row, section)| {
                let y = self.geometry.y(row);
                let above = row
                    .checked_sub(1)
                    .map_or(0., |row| self.geometry.y(row) + QUEUE_ROW_STRIDE);
                let gap = (y - above).clamp(0., heading_h);
                (section, y - gap, gap / heading_h)
            })
            .collect()
    }

    /// The upcoming row for a queue occurrence.
    pub(crate) fn upcoming_row(&self, occurrence: usize) -> Option<usize> {
        self.geometry.rows[..self.upcoming_len]
            .iter()
            .position(|row| row.occurrence == occurrence)
    }

    /// The offset of the row below in the same list, and of the upcoming rows
    /// above and below with no heading between.
    fn around(&self, row: usize) -> (Option<usize>, [Option<usize>; 2]) {
        let offset = |row: usize| self.geometry.rows[row].offset;
        let headed = |row| {
            self.sections
                .binary_search_by_key(&row, |section| section.0)
                .is_ok()
        };
        let len = self.upcoming_len;
        let end = if row < len {
            len
        } else {
            self.geometry.rows.len()
        };
        let below = (row + 1 < end).then_some(row + 1);
        let above = row.checked_sub(1).filter(|_| row < len && !headed(row));
        let joined = below.filter(|&below| row < len && !headed(below));
        (below.map(offset), [above.map(offset), joined.map(offset)])
    }

    /// Rows near a vertical range, plus `pinned` rows, in list order. `None`
    /// covers every row.
    pub(crate) fn rows_near(
        &self,
        range: Option<(f32, f32)>,
        pinned: impl IntoIterator<Item = usize>,
        height: f32,
    ) -> Vec<QueueRowGeometry> {
        let rows = match range {
            Some((top, bottom)) => {
                let mut rows = self.geometry.rows_between(top, bottom);
                for row in pinned {
                    if let Err(slot) = rows.binary_search(&row)
                        && row < self.geometry.rows.len()
                    {
                        rows.insert(slot, row);
                    }
                }
                rows
            }
            None => (0..self.geometry.rows.len()).collect(),
        };
        rows.into_iter()
            .map(|row| {
                let offset = self.geometry.rows[row].offset;
                let (below, neighbors) = self.around(row);
                QueueRowGeometry {
                    below,
                    neighbors,
                    source: if row < self.upcoming_len {
                        QueueRowSource::Upcoming(offset)
                    } else {
                        QueueRowSource::Autoplay(offset)
                    },
                    slot_y: self.geometry.y(row),
                    reveal_alpha: self.geometry.reveal(row, height),
                }
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::{Rng, SeedableRng, rngs::StdRng, seq::SliceRandom};

    /// One spring per row, as the panel animated before rows shared runs.
    #[derive(Default)]
    struct PerRow {
        springs: HashMap<(u64, usize), (SpringState, f32)>,
        slots: Vec<f32>,
        updated_at: Option<Instant>,
    }

    impl PerRow {
        fn update(&mut self, rows: &[Row], breaks: &[Break], now: Instant, travel: bool) -> bool {
            let spring = reorder_spring();
            let elapsed = self
                .updated_at
                .replace(now)
                .map_or(0., |at| now.saturating_duration_since(at).as_secs_f32());
            let mut moving = false;
            let mut springs = HashMap::new();
            self.slots.clear();
            for (index, row) in rows.iter().enumerate() {
                let target = resting_y(breaks, index);
                let rest = SpringState {
                    position: target,
                    velocity: 0.,
                };
                let (state, previous) = self
                    .springs
                    .get(&row.key())
                    .copied()
                    .unwrap_or((rest, target));
                let mut next = spring.step(state, previous, elapsed);
                if !travel || state == rest || spring.is_settled(next, target, SETTLED) {
                    next = rest;
                } else {
                    moving = true;
                }
                springs.insert(row.key(), (next, target));
                self.slots.push(next.position);
            }
            self.springs = springs;
            moving
        }

        fn reveals(&self, height: f32) -> Vec<f32> {
            let mut bottom = height;
            let mut reveals = vec![1.; self.slots.len()];
            for (y, reveal) in self.slots.iter().zip(&mut reveals).rev() {
                *reveal = ((bottom - (y + QUEUE_ROW_STRIDE * 0.45)) / (QUEUE_ROW_STRIDE * 0.55))
                    .clamp(0., 1.);
                bottom = bottom.min(*y);
            }
            reveals
        }
    }

    fn breaks(rows: usize, rng: &mut StdRng) -> Vec<Break> {
        let mut inset = 0.;
        let mut starts: Vec<_> = (0..rng.random_range(0..4))
            .map(|_| rng.random_range(0..=rows))
            .collect();
        starts.sort_unstable();
        starts
            .into_iter()
            .map(|row| {
                inset += 28.;
                Break { row, inset }
            })
            .collect()
    }

    #[test]
    fn shared_runs_match_one_spring_per_row_through_interrupted_edits() {
        for seed in 0..40 {
            let mut rng = StdRng::seed_from_u64(seed);
            let mut now = Instant::now();
            let mut next_id = 300;
            let mut rows: Vec<_> = (0..300).map(|id| Row::new("song", id, 0, false)).collect();
            let mut sections = breaks(rows.len(), &mut rng);
            let mut shared = Geometry::default();
            let mut reference = PerRow::default();
            for step in 0..120 {
                let mut changed = step == 0;
                if rng.random_bool(0.25) {
                    changed = true;
                    let at = rng.random_range(0..rows.len());
                    match rng.random_range(0..7) {
                        0 => drop(rows.drain(..1)),
                        1 => {
                            let row = rows.remove(at);
                            rows.insert(rng.random_range(0..=rows.len()), row);
                        }
                        2 => {
                            rows.insert(at, Row::new("song", next_id, 0, false));
                            next_id += 1;
                        }
                        3 => drop(rows.remove(at)),
                        4 => rows[at..].shuffle(&mut rng),
                        5 => rows.extend((0..20).map(|id| {
                            next_id += 1;
                            Row::new("page", next_id + id, 0, false)
                        })),
                        _ => sections = breaks(rows.len(), &mut rng),
                    }
                    next_id += 20;
                }
                let travel = step % 50 != 49;
                let moving =
                    shared.update(changed.then(|| rows.clone()), sections.clone(), now, travel);
                assert_eq!(
                    moving,
                    reference.update(&rows, &sections, now, travel),
                    "seed {seed}, step {step}"
                );
                let height = resting_y(&sections, rows.len()) - rng.random_range(0. ..90.);
                let reveals = reference.reveals(height);
                for (row, (y, reveal)) in reference.slots.iter().zip(&reveals).enumerate() {
                    assert!(
                        (shared.y(row) - y).abs() < 0.05,
                        "seed {seed}, step {step}, row {row}"
                    );
                    assert!((shared.reveal(row, height) - reveal).abs() < 0.005);
                }
                let (top, bottom) = (2_000., 2_800.);
                let expected: Vec<_> = (0..rows.len())
                    .filter(|&row| (top..bottom).contains(&shared.y(row)))
                    .collect();
                assert_eq!(shared.rows_between(top, bottom), expected);
                now += Duration::from_millis(rng.random_range(4..40));
            }
        }
    }

    #[test]
    fn rows_touch_neighbors_only_within_their_section() {
        // Offsets skip source songs, as they do while one song repeats.
        let row = |offset, autoplay| Row::new("song", offset, offset, autoplay);
        let mut layout = QueueLayout {
            upcoming_len: 3,
            sections: vec![(0, QueueSection::Manual), (2, QueueSection::Last)],
            ..Default::default()
        };
        layout.geometry.rows = vec![
            row(1, false),
            row(4, false),
            row(6, false),
            row(0, true),
            row(1, true),
        ];
        let around: Vec<_> = (0..5).map(|row| layout.around(row)).collect();
        assert_eq!(
            around,
            [
                (Some(4), [None, Some(4)]),
                (Some(6), [Some(1), None]),
                (None, [None, None]),
                (Some(1), [None, None]),
                (None, [None, None]),
            ]
        );
    }

    #[test]
    fn settled_rows_share_one_run_at_their_resting_positions() {
        let mut rows: Vec<_> = (0..10_000)
            .map(|id| Row::new("song", id, id, false))
            .collect();
        let sections = vec![Break { row: 0, inset: 28. }];
        let mut geometry = Geometry::default();
        let mut now = Instant::now();
        assert!(!geometry.update(Some(rows.clone()), sections.clone(), now, true));
        rows.remove(0);
        assert!(geometry.update(Some(rows), sections.clone(), now, true));
        assert_eq!(geometry.runs.len(), 1);
        assert_eq!(geometry.y(0), 28. + QUEUE_ROW_STRIDE);
        while geometry.update(None, sections.clone(), now, true) {
            now += Duration::from_millis(16);
        }
        assert_eq!(geometry.runs.len(), 1);
        assert_eq!(geometry.y(9_998), 28. + 9_998. * QUEUE_ROW_STRIDE);
        assert_eq!(geometry.rows_between(0., 800.).len(), 15);
    }
}
