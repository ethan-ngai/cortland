//! Stereo PCM processing lives on the producer thread, outside the device callback.
use cortland_core::{EqPreset, OutputDspSettings};
use std::f64::consts::TAU;

#[derive(Default)]
pub(super) struct StereoDsp {
    config: Option<OutputDspSettings>,
    rate: u32,
    gain: [f64; 2],
    filters: Vec<Peak>,
}

struct Peak {
    b0: f64,
    b1: f64,
    b2: f64,
    a2: f64,
    state: [[f64; 2]; 2],
}

impl Peak {
    // Constant-Q peaking biquad, normalized by a0. The a1 and b1 terms match.
    fn new(rate: u32, frequency: f64, db: i8) -> Self {
        let a = 10_f64.powf(f64::from(db.clamp(-12, 12)) / 40.);
        let omega = TAU * frequency / f64::from(rate);
        let alpha = omega.sin() / (2. * 1.4);
        let a0 = 1. + alpha / a;
        Self {
            b0: (1. + alpha * a) / a0,
            b1: -2. * omega.cos() / a0,
            b2: (1. - alpha * a) / a0,
            a2: (1. - alpha / a) / a0,
            state: [[0.; 2]; 2],
        }
    }

    fn filter(&mut self, channel: usize, input: f64) -> f64 {
        let state = &mut self.state[channel];
        let output = self.b0 * input + state[0];
        state[0] = self.b1 * (input - output) + state[1];
        state[1] = self.b2 * input - self.a2 * output;
        output
    }
}

impl StereoDsp {
    pub(super) fn configure(&mut self, rate: u32, settings: &OutputDspSettings) {
        if self.rate == rate && self.config.as_ref() == Some(settings) {
            return;
        }
        self.rate = rate;
        self.config = Some(settings.clone());
        self.filters.clear();
        let balance = f64::from(settings.balance.clamp(-100, 100)) / 100.;
        let mut preamp = 1.;
        if settings.eq_enabled {
            let bands = match settings.eq_preset {
                EqPreset::Flat => [0; 10],
                EqPreset::Acoustic => [3, 2, 1, 0, -1, 1, 2, 3, 2, 1],
                EqPreset::BassBooster => [6, 5, 4, 2, 1, 0, 0, 0, 0, 0],
                EqPreset::Classical => [3, 2, 1, 0, -1, -1, 0, 1, 2, 3],
                EqPreset::Electronic => [4, 3, 1, -1, -2, 0, 2, 3, 3, 4],
                EqPreset::LateNight => [-4, -3, -1, 0, 1, 2, 1, 0, -2, -3],
                EqPreset::Vocal => [-3, -2, -1, 0, 2, 3, 4, 2, 0, -1],
                EqPreset::Custom => settings.eq_bands_db,
            };
            let headroom = bands.into_iter().max().unwrap_or(0).clamp(0, 12);
            preamp = 10_f64.powf(f64::from(settings.eq_preamp_db.clamp(-12, 12) - headroom) / 20.);
            for (index, db) in bands.into_iter().enumerate() {
                let frequency = 31.25 * f64::from(1 << index);
                if db != 0 && frequency * 2. < f64::from(rate) {
                    self.filters.push(Peak::new(rate, frequency, db));
                }
            }
        }
        self.gain = [
            preamp * (1. - balance.max(0.)),
            preamp * (1. + balance.min(0.)),
        ];
    }

    pub(super) fn reset(&mut self) {
        for stage in &mut self.filters {
            stage.state = [[0.; 2]; 2];
        }
    }

    pub(super) fn process(&mut self, samples: &mut [f32]) {
        let Some(config) = &self.config else { return };
        if !config.mono_audio && self.gain == [1., 1.] && self.filters.is_empty() {
            return;
        }
        for frame in samples.as_chunks_mut::<2>().0 {
            if config.mono_audio {
                *frame = [(frame[0] + frame[1]) * 0.5; 2];
            }
            for (channel, sample) in frame.iter_mut().enumerate() {
                let mut value = f64::from(*sample) * self.gain[channel];
                for filter in &mut self.filters {
                    value = filter.filter(channel, value);
                }
                *sample = value as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_bypass_mono_and_balance() {
        let mut dsp = StereoDsp::default();
        let mut data = [0.75, -0.25, 0.5, 0.5];
        dsp.configure(48000, &OutputDspSettings::default());
        dsp.process(&mut data);
        assert_eq!(data, [0.75, -0.25, 0.5, 0.5]);
        dsp.configure(
            48000,
            &OutputDspSettings {
                mono_audio: true,
                balance: -100,
                ..Default::default()
            },
        );
        dsp.process(&mut data);
        assert_eq!(data, [0.25, 0., 0.5, 0.]);
    }

    #[test]
    fn sample_rate_changes_rebuild_the_filter_bank() {
        let mut dsp = StereoDsp::default();
        let settings = OutputDspSettings {
            eq_enabled: true,
            eq_preset: EqPreset::Custom,
            eq_bands_db: [2; 10],
            ..Default::default()
        };
        dsp.configure(48000, &settings);
        assert_eq!(dsp.filters.len(), 10);
        dsp.configure(32000, &settings);
        assert_eq!(dsp.filters.len(), 9);
    }

    #[test]
    fn equalizer_preserves_channel_isolation_and_block_continuity() {
        let settings = OutputDspSettings {
            eq_enabled: true,
            eq_preset: EqPreset::BassBooster,
            ..Default::default()
        };
        let mut dsp = StereoDsp::default();
        dsp.configure(44100, &settings);
        let mut input = vec![0.; 4096];
        input[0] = 1.;
        let mut reference = input.clone();
        dsp.process(&mut reference);
        assert!(reference[0] < 0.6);
        assert!(reference[2].abs() > 0.);
        assert!(
            reference
                .as_chunks::<2>()
                .0
                .iter()
                .all(|pair| pair[0].is_finite() && pair[1] == 0.)
        );
        dsp.reset();
        for chunk in input.chunks_mut(34) {
            dsp.process(chunk);
        }
        assert_eq!(reference, input);
    }
}
