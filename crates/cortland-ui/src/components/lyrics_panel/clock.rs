use cortland_core::{AudioQuality, LyricLine};
use std::time::Duration;

/// A positive offset puts the same syllable later in the spatial recording.
/// Keep the cached TTML timeline unchanged when playback switches mixes.
#[derive(Clone, Copy)]
pub(super) struct LyricClock(i32);

impl LyricClock {
    pub(super) fn new(lines: &[LyricLine], active_quality: Option<AudioQuality>) -> Self {
        let offset = match active_quality {
            Some(AudioQuality::DolbyAtmos) => lines.first().and_then(|line| line.spatial_offset_ms),
            _ => None,
        };
        Self(offset.unwrap_or_default())
    }

    pub(super) fn lyric_time(self, audio: Duration) -> Duration {
        self.shift(audio, self.0 < 0)
    }

    pub(super) fn audio_time(self, lyric: Duration) -> Duration {
        self.shift(lyric, self.0 > 0)
    }

    fn shift(self, time: Duration, forward: bool) -> Duration {
        let amount = Duration::from_millis(self.0.unsigned_abs().into());
        if forward {
            time.saturating_add(amount)
        } else {
            time.saturating_sub(amount)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::components::lyrics_panel::tests::sample_line;

    #[test]
    fn displayed_time_and_seek_are_inverse_only_for_the_active_spatial_mix() {
        let ms = Duration::from_millis;
        let mut lines = [sample_line(1000, 2000, "One")];
        for (offset, expected) in [(58, 1058), (-88, 912)] {
            lines[0].spatial_offset_ms = Some(offset);
            let clock = LyricClock::new(&lines, Some(AudioQuality::DolbyAtmos));
            assert_eq!(clock.audio_time(ms(1000)), ms(expected));
            assert_eq!(clock.lyric_time(ms(expected)), ms(1000));
            for quality in [
                None,
                Some(AudioQuality::Aac256),
                Some(AudioQuality::LossyStereo),
            ] {
                let clock = LyricClock::new(&lines, quality);
                assert_eq!(clock.audio_time(ms(1000)), ms(1000));
                assert_eq!(clock.lyric_time(ms(1000)), ms(1000));
            }
        }
        assert_eq!(LyricClock(58).lyric_time(ms(10)), Duration::ZERO);
        assert_eq!(LyricClock(-88).audio_time(ms(10)), Duration::ZERO);
    }
}
