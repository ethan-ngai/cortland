use cortland_core::LyricLine;
use gpui_kit::{FontId, Hsla, Pixels, ShapedGlyph, SpringConfig, SpringState, Window, point, px};
use std::time::Duration;

const SETTLE_TAIL: f32 = 0.65;
const REST_LIFT_EM: f32 = 0.075;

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

pub(super) fn lift_em(playhead: Duration, start: Duration, end: Duration, width_em: f32) -> f32 {
    let sung_for = end.saturating_sub(start).as_secs_f32();
    let elapsed = playhead.saturating_sub(start).as_secs_f32();
    if elapsed <= 0.0 {
        return 0.0;
    }
    if elapsed >= sung_for + SETTLE_TAIL {
        return REST_LIFT_EM;
    }

    let pace = width_em.max(0.3) / sung_for.max(0.025);
    let held = 8.0 / (8.0 + pace);

    let frequency = 18.0 - 6.0 * held;
    let drive = SpringConfig::new(frequency * frequency, 1.5 * frequency, 1.0);
    let pushed = drive.step(
        SpringState::default(),
        1.25 + 0.95 * held,
        elapsed.min(sung_for),
    );

    // Release toward the reading baseline with the velocity from the sung phase.
    let after_release = (elapsed - sung_for).max(0.0);
    let release = SpringConfig::new(324.0, 21.6, 1.0);
    let position = release.step(pushed, 1.0, after_release).position;
    // Resolve the last imperceptible subpixel so a paused or seeked frame is exact.
    let fade = smoothstep((elapsed - sung_for - 0.5) / (SETTLE_TAIL - 0.5));
    REST_LIFT_EM * (position + (1.0 - position) * fade)
}

fn smoothstep(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[derive(Clone, Copy)]
pub(super) struct WordBaseline {
    y: Pixels,
    rows: [Pixels; 2],
    fraction: f32,
}

impl WordBaseline {
    pub(super) fn new(baseline_y: Pixels, lift: f32, scale: f32) -> Self {
        let y = baseline_y - px(lift);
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
        font_size: Pixels,
        color: Hsla,
    ) {
        let origin = point(x, self.y + glyph.position.y);
        if glyph.is_emoji {
            let _ = window.paint_emoji(origin, font_id, glyph.id, font_size);
        } else if self.fraction <= 0.002 || self.fraction >= 0.998 {
            let _ = window.paint_glyph(origin, font_id, glyph.id, font_size, color);
        } else {
            // GPUI snaps Y to device pixels. Blend the same two baseline rows for
            // every glyph, preserving the font's original mark and letter offsets.
            let alphas = blend_alphas(color.a, self.fraction);
            for (row, alpha) in self.rows.into_iter().zip(alphas) {
                if alpha > 0.002 {
                    let _ = window.paint_glyph(
                        point(x, row + glyph.position.y),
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

    fn lift(ms: u64, duration_ms: u64, width_em: f32) -> f32 {
        lift_em(
            Duration::from_millis(ms),
            Duration::ZERO,
            Duration::from_millis(duration_ms),
            width_em,
        )
    }

    #[test]
    fn quick_syllable_keeps_rising_after_release_then_settles() {
        let at_release = lift(65, 65, 0.8);
        let peak = (66..400).map(|ms| lift(ms, 65, 0.8)).fold(0.0, f32::max);
        assert!(lift(8, 65, 0.8) < 0.002);
        assert!(lift(66, 65, 0.8) > at_release);
        assert!(peak > REST_LIFT_EM * 1.04);
        assert_eq!(lift(800, 65, 0.8), REST_LIFT_EM);
    }

    #[test]
    fn sustained_short_word_climbs_higher() {
        let held = lift(350, 750, 0.8);
        assert!(held > lift(350, 750, 5.0));
        assert!(held > REST_LIFT_EM * 1.7);
        assert_eq!(lift(1400, 750, 5.0), REST_LIFT_EM);
    }

    #[test]
    fn baseline_resolves_fractional_motion_on_either_side_of_a_pixel() {
        for lift in [0.49, 0.5, 0.51] {
            let baseline = WordBaseline::new(px(12.0), lift, 2.0);
            let [first, second] = baseline.rows.map(f32::from);
            let interpolated = first + (second - first) * baseline.fraction;
            assert!((interpolated - (12.0 - lift)).abs() < 1e-5);
            let [a, b] = blend_alphas(0.96, baseline.fraction);
            assert!((1.0 - (1.0 - a) * (1.0 - b) - 0.96).abs() < 1e-5);
        }
    }
}
