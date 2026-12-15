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
    // Keep left and right adjacent in each delay for paired arithmetic.
    z1: [f64; 2],
    z2: [f64; 2],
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
            z1: [0.; 2],
            z2: [0.; 2],
        }
    }

    fn filter(&mut self, channel: usize, input: f64) -> f64 {
        let output = self.b0 * input + self.z1[channel];
        self.z1[channel] = self.b1 * (input - output) + self.z2[channel];
        self.z2[channel] = self.b2 * input - self.a2 * output;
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
            stage.z1 = [0.; 2];
            stage.z2 = [0.; 2];
        }
    }

    pub(super) fn process(&mut self, samples: &mut [f32]) {
        let Some(config) = &self.config else { return };
        if !config.mono_audio && self.gain == [1., 1.] && self.filters.is_empty() {
            return;
        }
        // Dispatch once per block so each active band count has a fixed loop
        // bound and the two channels can share coefficient loads.
        match self.filters.len() {
            0 => self.process_block::<0>(samples, config.mono_audio),
            1 => self.process_block::<1>(samples, config.mono_audio),
            2 => self.process_block::<2>(samples, config.mono_audio),
            3 => self.process_block::<3>(samples, config.mono_audio),
            4 => self.process_block::<4>(samples, config.mono_audio),
            5 => self.process_block::<5>(samples, config.mono_audio),
            6 => self.process_block::<6>(samples, config.mono_audio),
            7 => self.process_block::<7>(samples, config.mono_audio),
            8 => self.process_block::<8>(samples, config.mono_audio),
            9 => self.process_block::<9>(samples, config.mono_audio),
            10 => self.process_block::<10>(samples, config.mono_audio),
            _ => unreachable!("the equalizer has at most ten bands"),
        }
    }

    fn process_block<const N: usize>(&mut self, samples: &mut [f32], mono: bool) {
        let filters = &mut self.filters[..N];
        for frame in samples.as_chunks_mut::<2>().0 {
            if mono {
                *frame = [(frame[0] + frame[1]) * 0.5; 2];
            }
            let mut left = f64::from(frame[0]) * self.gain[0];
            let mut right = f64::from(frame[1]) * self.gain[1];
            for filter in filters.iter_mut() {
                left = filter.filter(0, left);
                right = filter.filter(1, right);
            }
            *frame = [left as f32, right as f32];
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
    fn every_band_count_matches_scalar_processing_across_blocks() {
        let input: Vec<_> = (0..519)
            .map(|i| (i * 73 % 197 - 98) as f32 / 100.)
            .collect();
        for count in 0..=10 {
            for mono_audio in [false, true] {
                let mut bands = [4, -1, 2, -4, 1, 7, -9, 2, 3, -1];
                bands[count..].fill(0);
                let settings = OutputDspSettings {
                    mono_audio,
                    balance: -23,
                    eq_enabled: true,
                    eq_preset: EqPreset::Custom,
                    eq_bands_db: bands,
                    ..Default::default()
                };
                let mut dsp = StereoDsp::default();
                dsp.configure(48000, &settings);
                assert_eq!(dsp.filters.len(), count);

                let mut expected = input.clone();
                for frame in expected.as_chunks_mut::<2>().0 {
                    if mono_audio {
                        *frame = [(frame[0] + frame[1]) * 0.5; 2];
                    }
                    for (channel, sample) in frame.iter_mut().enumerate() {
                        let mut value = f64::from(*sample) * dsp.gain[channel];
                        for filter in &mut dsp.filters {
                            value = filter.filter(channel, value);
                        }
                        *sample = value as f32;
                    }
                }
                dsp.reset();
                let mut actual = input.clone();
                for chunk in actual.chunks_mut(34) {
                    dsp.process(chunk);
                }
                for (a, b) in actual.iter().zip(expected) {
                    assert_eq!(a.to_bits(), b.to_bits(), "{count} bands, mono={mono_audio}");
                }
            }
        }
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
