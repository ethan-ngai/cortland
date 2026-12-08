use cortland_core::LyricLine;
use gpui_kit::{
    Bounds, ContentMask, FontId, Hsla, Pixels, SUBPIXEL_VARIANTS_X, ShapedGlyph, Window, point, px,
    size,
};
use std::{ops::Range, time::Duration};

const SETTLE_TAIL: f32 = 0.65;
const REST_LIFT_EM: f32 = 0.085;

pub(super) fn line_envelope(line: &LyricLine, playhead: Duration) -> f32 {
    let Some(last_end) = line
        .spans
        .iter()
        .chain(line.background.iter().flat_map(|vocal| &vocal.spans))
        .chain(line.romanization.iter().flat_map(|vocal| &vocal.spans))
        .map(|span| span.end)
        .max()
    else {
        return 0.0;
    };
    let tail = playhead.saturating_sub(last_end).as_secs_f32();
    // Give the final syllable room to crest while the line's spotlight fades.
    1.0 - smoothstep((tail - 0.28) / (SETTLE_TAIL - 0.28))
}

#[derive(Clone, Copy, Default)]
pub(super) struct WordMotion {
    pub lift_em: f32,
    pub held: f32,
    elapsed: f32,
    held_elapsed: f32,
    spread: f32,
    rise_time: f32,
    release: f32,
    delays_base: bool,
}

#[derive(Clone, Copy, Default)]
pub(super) struct LetterMotion {
    pub lift_em: f32,
    pub growth: f32,
}

pub(super) struct HeldNote {
    timing: Range<Duration>,
    pub strength: f32,
}

impl HeldNote {
    pub(super) fn new(
        timing: Range<Duration>,
        voiced: Duration,
        width_em: f32,
        syllables: usize,
    ) -> Self {
        // Short vowels qualify sooner, but conversational syllables stay at regular size.
        let expected = 0.48
            + 0.07 * width_em.clamp(0.5, 4.0)
            + 0.12 * syllables.saturating_sub(1).min(4) as f32;
        Self {
            timing,
            strength: smoothstep((voiced.as_secs_f32() - expected) / 0.48),
        }
    }
}

impl WordMotion {
    pub(super) fn sample(playhead: Duration, start: Duration, hold: HeldNote) -> Self {
        let elapsed = playhead.saturating_sub(start).as_secs_f32();
        if elapsed <= 0.0 {
            return Self::default();
        }
        let held_duration = hold
            .timing
            .end
            .saturating_sub(hold.timing.start)
            .as_secs_f32();
        Self {
            lift_em: ordinary_lift(elapsed),
            held: hold.strength,
            elapsed,
            held_elapsed: playhead.saturating_sub(hold.timing.start).as_secs_f32(),
            spread: (held_duration * 0.48).min(0.66),
            rise_time: ((held_duration - 0.20) * 0.80).clamp(0.98, 2.5),
            release: 1.0
                - smoothstep(playhead.saturating_sub(hold.timing.end).as_secs_f32() / SETTLE_TAIL),
            delays_base: hold.timing.start == start,
        }
    }

    pub(super) fn letter(self, position: f32) -> LetterMotion {
        let strength = self.held * self.release;
        if strength <= 0.0 {
            return LetterMotion {
                lift_em: self.lift_em,
                growth: 0.0,
            };
        }

        // Each letter rises once. Later letters follow the same curve at a later onset.
        let delay = 0.20 + self.spread * position.clamp(0.0, 1.0);
        let progress = smoothstep((self.held_elapsed - delay) / self.rise_time);
        let base = if self.delays_base {
            ordinary_lift(self.elapsed - delay * strength)
        } else {
            self.lift_em
        };
        LetterMotion {
            lift_em: base + 0.10 * progress * strength,
            growth: 0.10 * progress * strength,
        }
    }
}

fn ordinary_lift(elapsed: f32) -> f32 {
    // A 4 px rise at 48 px type, ~90% complete 900 ms after the onset.
    let t = (elapsed * 6.2).clamp(0.0, 30.0);
    REST_LIFT_EM * (1.0 - (-t).exp() * (1.0 + t + 0.5 * t * t))
}

fn smoothstep(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy)]
pub(super) struct WordGlyphStyle {
    pub scale: f32,
    sizes: [Pixels; 2],
    fraction: f32,
}

impl WordGlyphStyle {
    pub(super) fn new(font_size: f32, scale: f32) -> Self {
        let steps = font_size * (scale - 1.0) * 16.0;
        let lower = steps.floor();
        Self {
            scale,
            sizes: [
                px(font_size + lower / 16.0),
                px(font_size + (lower + 1.0) / 16.0),
            ],
            fraction: steps - lower,
        }
    }

    fn columns(self, x: Pixels, device_scale: f32) -> ([Pixels; 2], f32) {
        if self.scale == 1.0 {
            return ([x, x], 0.0);
        }
        // Scaling shifts the shaped cluster horizontally, through the atlas' X variants.
        let step = device_scale * f32::from(SUBPIXEL_VARIANTS_X);
        let phase = f32::from(x) * step;
        let lower = phase.floor();
        ([px(lower / step), px((lower + 1.0) / step)], phase - lower)
    }
}

#[derive(Clone, Copy)]
pub(super) struct WordBaseline {
    y: Pixels,
    rows: [Pixels; 2],
    fraction: f32,
}

impl WordBaseline {
    pub(super) fn new(y: Pixels, scale: f32) -> Self {
        let device_y = f32::from(y) * scale;
        let row = device_y.floor();
        Self {
            y,
            rows: [px(row / scale), px((row + 1.0) / scale)],
            fraction: device_y - row,
        }
    }

    pub(super) fn paint_glyph(
        self,
        window: &mut Window,
        x: Pixels,
        glyph: &ShapedGlyph,
        font_id: FontId,
        style: WordGlyphStyle,
        color: Hsla,
    ) {
        let y = glyph.position.y * style.scale;
        let origin = point(x, self.y + y);
        if glyph.is_emoji {
            let font_size = style.sizes[usize::from(style.fraction >= 0.5)];
            let _ = window.paint_emoji(origin, font_id, glyph.id, font_size);
            return;
        }
        if self.fraction == 0.0 && style.scale == 1.0 {
            let _ = window.paint_glyph(origin, font_id, glyph.id, style.sizes[0], color);
            return;
        }

        // Interpolate adjacent atlas sizes and positions, keeping the atlas bounded.
        let (columns, x_fraction) = style.columns(x, window.scale_factor().max(1.0));
        let remaining = (1.0 - color.a).max(1e-4);
        for (font_size, size_weight) in style.sizes.into_iter().zip(weights(style.fraction)) {
            if size_weight == 0.0 {
                continue;
            }
            for (row, row_weight) in self.rows.into_iter().zip(weights(self.fraction)) {
                for (column, column_weight) in columns.into_iter().zip(weights(x_fraction)) {
                    let weight = size_weight * row_weight * column_weight;
                    if weight > 0.0005 {
                        let _ = window.paint_glyph(
                            point(column, row + y),
                            font_id,
                            glyph.id,
                            font_size,
                            color.alpha(1.0 - remaining.powf(weight)),
                        );
                    }
                }
            }
        }
    }
}

fn weights(fraction: f32) -> [f32; 2] {
    [1.0 - fraction, fraction]
}

pub(super) struct SweepFeather {
    pub left: f32,
    pub width: f32,
    pub held: f32,
    pub dim: f32,
    pub bright: f32,
}

impl SweepFeather {
    fn alpha_at(&self, x: f32) -> f32 {
        let t = ((x - self.left) / self.width).clamp(0.0, 1.0);
        let eased = smoothstep(t);
        self.bright + (self.dim - self.bright) * (eased + (t - eased) * self.held)
    }

    pub(super) fn paint(
        &self,
        window: &mut Window,
        clip: Bounds<Pixels>,
        paint_glyph: impl Fn(f32, &mut Window),
    ) {
        let left = f32::from(clip.origin.x);
        let right = f32::from(clip.right());
        let width = right - left;
        let max_strips = if self.held > 0.0 { 8 } else { 5 };
        let strips = ((width / 3.0).ceil() as usize).clamp(1, max_strips);
        let scale = window.scale_factor().max(1.0);
        let mut start = left;
        let mut previous = left;
        let mut run_alpha = None;

        // Keep the mask columns fixed. Only their opacity follows the sweep.
        let paint_run = |window: &mut Window, from: f32, to: f32, alpha| {
            let bounds = Bounds::new(
                point(px(from), clip.origin.y),
                size(px(to - from), clip.size.height),
            );
            window.with_content_mask(Some(ContentMask { bounds }), |window| {
                paint_glyph(alpha, window)
            });
        };
        for i in 1..=strips {
            let edge = left + width * i as f32 / strips as f32;
            let edge = (edge * scale).round() / scale;
            if edge <= previous {
                continue;
            }
            let alpha = self.alpha_at((previous + edge) * 0.5);
            if let Some(active) = run_alpha
                && active != alpha
            {
                paint_run(window, start, previous, active);
                start = previous;
            }
            run_alpha = Some(alpha);
            previous = edge;
        }
        if let Some(alpha) = run_alpha {
            paint_run(window, start, previous, alpha);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(ms: u64, duration_ms: u64, width_em: f32) -> WordMotion {
        let end = Duration::from_millis(duration_ms);
        WordMotion::sample(
            Duration::from_millis(ms),
            Duration::ZERO,
            HeldNote::new(Duration::ZERO..end, end, width_em, 1),
        )
    }

    #[test]
    fn ordinary_word_matches_measured_rise_and_keeps_rising_after_release() {
        for (ms, pixels) in [
            (150, 0.35),
            (350, 1.45),
            (550, 2.6),
            (900, 3.7),
            (1500, 4.05),
        ] {
            let lift = motion(ms, 180, 1.4).lift_em * 48.0;
            assert!(
                (lift - pixels).abs() < 0.30,
                "{ms} ms measured {pixels}, got {lift}"
            );
        }
        assert_eq!(motion(500, 180, 1.4).letter(0.5).growth, 0.0);
    }

    #[test]
    fn ordinary_vowels_stay_at_regular_size() {
        for ms in [220, 450, 520, 650] {
            let motion = motion(ms, 520, 1.1);
            assert_eq!(motion.letter(0.25).growth, 0.0);
            assert_eq!(motion.letter(0.25).lift_em, motion.letter(0.75).lift_em);
        }
    }

    #[test]
    fn long_vowel_grows_gradually_from_letter_to_letter() {
        let early = motion(250, 1450, 1.2);
        assert_eq!(early.letter(0.25).growth, 0.0);
        let middle = motion(760, 1450, 1.2);
        let first = middle.letter(0.25);
        let last = middle.letter(0.75);
        assert!(first.growth > 0.02 && first.growth < 0.06);
        assert!(first.growth > last.growth && first.lift_em > last.lift_em);
        let peak = motion(1450, 1450, 1.2);
        assert!(peak.letter(0.25).growth > 0.09);
        assert!(peak.letter(0.75).growth > 0.07);
        let settled = motion(2100, 1450, 1.2);
        assert_eq!(settled.letter(0.25).growth, 0.0);
        assert_eq!(settled.letter(0.25).lift_em, settled.letter(0.75).lift_em);
    }

    #[test]
    fn late_held_syllable_keeps_the_existing_baseline() {
        let motion = |ms| {
            WordMotion::sample(
                Duration::from_millis(ms),
                Duration::ZERO,
                HeldNote::new(
                    Duration::from_millis(300)..Duration::from_millis(1500),
                    Duration::from_millis(1200),
                    1.0,
                    1,
                ),
            )
            .letter(0.5)
        };
        assert_eq!(motion(250).growth, 0.0);
        assert!(motion(300).lift_em > motion(250).lift_em);
        assert!(motion(1500).growth > 0.07);
        assert_eq!(motion(2150).growth, 0.0);
    }

    #[test]
    fn baseline_resolves_fractional_motion_on_either_side_of_a_pixel() {
        for lift in [0.49, 0.5, 0.51] {
            let baseline = WordBaseline::new(px(12.0 - lift), 2.0);
            let [first, second] = baseline.rows.map(f32::from);
            let interpolated = first + (second - first) * baseline.fraction;
            assert!((interpolated - (12.0 - lift)).abs() < 1e-5);
        }
    }

    #[test]
    fn growth_crosses_atlas_sizes_without_an_opacity_step() {
        for steps in [0.015, 0.0624, 0.0625, 0.0626, 0.1] {
            let style = WordGlyphStyle::new(26.0, 1.0 + steps / 26.0);
            let [lo, hi] = style.sizes.map(f32::from);
            let sampled = lo + (hi - lo) * style.fraction;
            assert!((sampled - (26.0 + steps)).abs() < 1e-5);
        }
    }

    #[test]
    fn growing_glyph_tracks_fractional_horizontal_positions() {
        let style = WordGlyphStyle::new(26.0, 1.05);
        for x in [-0.126, -0.125, -0.124, 5.124, 5.125, 5.126] {
            let (columns, fraction) = style.columns(px(x), 2.0);
            let [lo, hi] = columns.map(f32::from);
            assert!((lo + (hi - lo) * fraction - x).abs() < 1e-6);
        }
    }
}
