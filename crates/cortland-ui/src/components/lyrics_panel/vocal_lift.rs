use cortland_core::LyricLine;
use gpui_kit::{SpringConfig, SpringState};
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

pub(super) fn lift_em(
    playhead: Duration,
    start: Duration,
    end: Duration,
    width_em: f32,
    glyph_progress: f32,
) -> f32 {
    let sung_for = end.saturating_sub(start).as_secs_f32();
    let after_start = playhead.saturating_sub(start).as_secs_f32();
    if after_start >= sung_for + SETTLE_TAIL {
        return REST_LIFT_EM;
    }

    let width_em = width_em.max(0.3);
    let pace = width_em / sung_for.max(0.025);
    let held = 8.0 / (8.0 + pace);
    // Long sounds ripple across the glyphs. Quick sounds move together.
    let delay = 0.10 * (width_em * 0.5).min(1.0) * (sung_for * 2.0).min(1.0).powi(2);
    let elapsed = after_start - delay * glyph_progress.clamp(0.0, 1.0);
    if elapsed <= 0.0 {
        return 0.0;
    }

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
    let fade = smoothstep((after_start - sung_for - 0.5) / (SETTLE_TAIL - 0.5));
    REST_LIFT_EM * (position + (1.0 - position) * fade)
}

fn smoothstep(progress: f32) -> f32 {
    let t = progress.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lift(ms: u64, duration_ms: u64, width_em: f32, glyph_progress: f32) -> f32 {
        lift_em(
            Duration::from_millis(ms),
            Duration::ZERO,
            Duration::from_millis(duration_ms),
            width_em,
            glyph_progress,
        )
    }

    #[test]
    fn quick_syllable_keeps_rising_after_release_then_settles() {
        let at_release = lift(65, 65, 0.8, 0.5);
        let peak = (66..400)
            .map(|ms| lift(ms, 65, 0.8, 0.5))
            .fold(0.0, f32::max);
        assert!(lift(8, 65, 0.8, 0.5) < 0.002);
        assert!(lift(66, 65, 0.8, 0.5) > at_release);
        assert!(peak > REST_LIFT_EM * 1.04);
        assert_eq!(lift(800, 65, 0.8, 0.5), REST_LIFT_EM);
    }

    #[test]
    fn sustained_short_syllable_climbs_higher_and_wide_syllables_ripple() {
        let held = lift(350, 750, 0.8, 0.5);
        assert!(held > lift(350, 750, 5.0, 0.5));
        assert!(held > REST_LIFT_EM * 1.7);
        assert!(lift(110, 750, 5.0, 0.0) > lift(110, 750, 5.0, 1.0));
        assert_eq!(lift(1400, 750, 5.0, 1.0), REST_LIFT_EM);
    }
}
