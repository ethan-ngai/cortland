use cortland_core::LyricLine;
use gpui_kit::{FontId, Hsla, Pixels, ShapedGlyph, Window, point, px};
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
    pub emphasis: f32,
    pub held: f32,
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
        // A short vowel needs less time to sound stretched than a long word.
        let expected = 0.22
            + 0.08 * width_em.clamp(0.5, 4.0)
            + 0.12 * syllables.saturating_sub(1).min(4) as f32;
        Self {
            timing,
            strength: smoothstep((voiced.as_secs_f32() - expected) / 0.28),
        }
    }

    fn emphasis(&self, playhead: Duration) -> f32 {
        let duration = self
            .timing
            .end
            .saturating_sub(self.timing.start)
            .as_secs_f32();
        if duration <= 0.0 {
            return 0.0;
        }
        let elapsed = playhead.saturating_sub(self.timing.start).as_secs_f32();
        let rise = smoothstep(elapsed / duration.min(1.6)).powf(1.2);
        let release =
            smoothstep(playhead.saturating_sub(self.timing.end).as_secs_f32() / SETTLE_TAIL);
        self.strength * rise * (1.0 - release)
    }
}

impl WordMotion {
    pub(super) fn scale(self) -> f32 {
        1.0 + 0.075 * self.emphasis
    }

    pub(super) fn sample(playhead: Duration, start: Duration, hold: HeldNote) -> Self {
        let elapsed = playhead.saturating_sub(start).as_secs_f32();
        if elapsed <= 0.0 {
            return Self::default();
        }
        // A 4 px rise at 48 px type, ~90% complete 900 ms after the onset.
        let t = (elapsed * 6.2).min(30.0);
        let rise = 1.0 - (-t).exp() * (1.0 + t + 0.5 * t * t);
        let emphasis = hold.emphasis(playhead);
        Self {
            lift_em: REST_LIFT_EM * (rise + (1.0 - rise) * emphasis) + 0.080 * emphasis,
            emphasis,
            held: hold.strength,
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct MagneticLift {
    center: f32,
    radius: f32,
    amplitude: f32,
}

impl MagneticLift {
    pub(super) fn new(
        center: f32,
        font_size: f32,
        strength: f32,
        playhead: Duration,
        start: Duration,
        end: Duration,
    ) -> Self {
        let attack = smoothstep(playhead.saturating_sub(start).as_secs_f32() / 0.16);
        let release = smoothstep(playhead.saturating_sub(end).as_secs_f32() / 0.28);
        Self {
            center,
            radius: font_size * 1.80,
            amplitude: font_size * 0.014 * strength * attack * (1.0 - release),
        }
    }

    pub(super) fn at(self, x: f32) -> f32 {
        // A broad crest keeps adjacent letters close to the shared baseline.
        self.amplitude * smoothstep(1.0 - (x - self.center).abs() / self.radius)
    }
}

fn smoothstep(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy)]
pub(super) struct WordGlyphStyle {
    pub scale: f32,
    pub font_size: Pixels,
}

impl WordGlyphStyle {
    pub(super) fn new(font_size: f32, scale: f32) -> Self {
        // Bound the number of font sizes cached by GPUI while a word grows.
        let scaled = if scale == 1.0 {
            font_size
        } else {
            (font_size * scale * 16.0).round() / 16.0
        };
        Self {
            scale,
            font_size: px(scaled),
        }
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

    pub(super) fn lifted(self, lift: f32, scale: f32) -> Self {
        if lift > 0.0 {
            Self::new(self.y - px(lift), scale)
        } else {
            self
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
        let font_size = style.font_size;
        let origin = point(x, self.y + y);
        if glyph.is_emoji {
            let _ = window.paint_emoji(origin, font_id, glyph.id, font_size);
        } else if self.fraction <= 0.002 || self.fraction >= 0.998 {
            let _ = window.paint_glyph(origin, font_id, glyph.id, font_size, color);
        } else {
            // Blend the adjacent device-pixel rows to preserve fractional lift.
            let alphas = blend_alphas(color.a, self.fraction);
            for (row, alpha) in self.rows.into_iter().zip(alphas) {
                if alpha > 0.002 {
                    let _ = window.paint_glyph(
                        point(x, row + y),
                        font_id,
                        glyph.id,
                        font_size,
                        color.alpha(alpha),
                    );
                }
            }
        }
    }
}

fn blend_alphas(alpha: f32, fraction: f32) -> [f32; 2] {
    // Preserve interior opacity under source-over compositing.
    let remaining = (1.0 - alpha).max(1e-4);
    [
        1.0 - remaining.powf(1.0 - fraction),
        1.0 - remaining.powf(fraction),
    ]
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
        assert_eq!(motion(500, 180, 1.4).emphasis, 0.0);
    }

    #[test]
    fn held_note_grows_and_releases_as_one_word() {
        let held = motion(1_300, 1_300, 1.2);
        assert!((held.lift_em * 48.0 - 7.9).abs() < 0.15);
        assert!((held.scale() - 1.075).abs() < 0.001);
        assert_eq!(motion(1_950, 1_300, 1.2).emphasis, 0.0);
    }

    #[test]
    fn short_held_vowel_grows_before_release() {
        let quick = motion(220, 220, 1.1);
        let held = motion(490, 520, 1.1);
        assert_eq!(quick.scale(), 1.0);
        assert!(held.scale() > 1.05 && held.lift_em > 0.135);
    }

    #[test]
    fn late_held_syllable_emphasizes_its_word_after_the_syllable_starts() {
        let motion = |ms| {
            WordMotion::sample(
                Duration::from_millis(ms),
                Duration::ZERO,
                HeldNote::new(
                    Duration::from_millis(300)..Duration::from_millis(850),
                    Duration::from_millis(550),
                    1.0,
                    1,
                ),
            )
        };
        assert_eq!(motion(250).scale(), 1.0);
        assert!(motion(850).scale() > 1.06);
        assert_eq!(motion(1500).scale(), 1.0);
    }

    #[test]
    fn magnetic_crest_favors_the_sung_letter_without_a_sharp_step() {
        let sample = |ms| {
            MagneticLift::new(
                100.0,
                48.0,
                1.0,
                Duration::from_millis(ms),
                Duration::ZERO,
                Duration::from_millis(500),
            )
        };
        assert_eq!(sample(0).at(100.0), 0.0);
        let crest = sample(240);
        let peak = crest.at(100.0);
        let neighbor = crest.at(124.0);
        assert!(peak > neighbor && peak - neighbor < 0.2);
        assert_eq!(crest.at(195.0), 0.0);
        assert!(sample(610).at(100.0) > 0.0);
        assert_eq!(sample(780).at(100.0), 0.0);
    }

    #[test]
    fn baseline_resolves_fractional_motion_on_either_side_of_a_pixel() {
        for lift in [0.49, 0.5, 0.51] {
            let baseline = WordBaseline::new(px(12.0 - lift), 2.0);
            let [first, second] = baseline.rows.map(f32::from);
            let interpolated = first + (second - first) * baseline.fraction;
            assert!((interpolated - (12.0 - lift)).abs() < 1e-5);
            let [a, b] = blend_alphas(0.96, baseline.fraction);
            assert!((1.0 - (1.0 - a) * (1.0 - b) - 0.96).abs() < 1e-5);
        }
    }
}
