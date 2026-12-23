use cortland_core::{CoreError, CoreResult};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

const BLOCK: usize = 1024;
const OVERSAMPLING: usize = 128;

pub(super) struct RateConverter {
    engine: SincFixedIn<f32>,
    input: Vec<Vec<f32>>,
    output: Vec<Vec<f32>>,
    filled: usize,
    input_frames: u64,
    output_frames: u64,
    source_rate: u32,
    device_rate: u32,
}

impl RateConverter {
    pub(super) fn new(
        source_rate: u32,
        device_rate: u32,
        channels: u16,
    ) -> CoreResult<Option<Self>> {
        if source_rate == device_rate {
            return Ok(None);
        }
        let channels = usize::from(channels);
        let ratio = f64::from(device_rate) / f64::from(source_rate);
        // When every step lands on a stored filter phase, the interpolation
        // weight is always zero, so the second filter result is discarded.
        let interpolation = if (OVERSAMPLING as f64 / ratio).fract() == 0.0 {
            SincInterpolationType::Nearest
        } else {
            SincInterpolationType::Linear
        };
        let engine = SincFixedIn::new(
            ratio,
            1.0,
            SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: 0.95,
                interpolation,
                oversampling_factor: OVERSAMPLING,
                window: WindowFunction::BlackmanHarris2,
            },
            BLOCK,
            channels,
        )
        .map_err(|error| {
            CoreError::Playback(format!(
                "Couldn't configure sample-rate conversion: {error}"
            ))
        })?;
        Ok(Some(Self {
            output: engine.output_buffer_allocate(true),
            input: vec![vec![0.0; BLOCK]; channels],
            engine,
            filled: 0,
            input_frames: 0,
            output_frames: 0,
            source_rate,
            device_rate,
        }))
    }

    pub(super) fn matches(&self, source_rate: u32, device_rate: u32, channels: u16) -> bool {
        self.source_rate == source_rate
            && self.device_rate == device_rate
            && self.input.len() == usize::from(channels)
    }

    pub(super) fn reset(&mut self) {
        self.engine.reset();
        self.filled = 0;
        self.input_frames = 0;
        self.output_frames = 0;
    }

    pub(super) fn convert(&mut self, samples: &[f32], converted: &mut Vec<f32>) -> CoreResult<()> {
        converted.clear();
        let channels = self.input.len();
        let frames = samples.len() / channels;
        let mut samples = &samples[..frames * channels];
        while !samples.is_empty() {
            let frames = (samples.len() / channels).min(BLOCK - self.filled);
            let (block, remaining) = samples.split_at(frames * channels);
            let range = self.filled..self.filled + frames;
            match self.input.as_mut_slice() {
                [mono] => mono[range].copy_from_slice(block),
                [left, right] => {
                    let (stereo, _) = block.as_chunks::<2>();
                    for ((left, right), frame) in left[range.clone()]
                        .iter_mut()
                        .zip(&mut right[range])
                        .zip(stereo)
                    {
                        [*left, *right] = *frame;
                    }
                }
                input => {
                    for (index, frame) in block.chunks_exact(channels).enumerate() {
                        for (plane, sample) in input.iter_mut().zip(frame) {
                            plane[self.filled + index] = *sample;
                        }
                    }
                }
            }
            self.filled += frames;
            self.input_frames += frames as u64;
            if self.filled == BLOCK {
                self.process(converted, None)?;
                self.filled = 0;
            }
            samples = remaining;
        }
        Ok(())
    }

    pub(super) fn finish(&mut self, tail: &mut Vec<f32>) -> CoreResult<()> {
        // Drain the samples held for sinc lookahead without emitting the padded tail.
        let frames = (u128::from(self.input_frames) * u128::from(self.device_rate)
            + u128::from(self.source_rate / 2))
            / u128::from(self.source_rate);
        let frames = frames as u64;
        tail.clear();
        while self.output_frames < frames {
            for channel in &mut self.input {
                channel[self.filled..].fill(0.0);
            }
            self.process(tail, Some(frames))?;
            self.filled = 0;
        }
        Ok(())
    }

    fn process(&mut self, output: &mut Vec<f32>, limit: Option<u64>) -> CoreResult<()> {
        let (_, written) = self
            .engine
            .process_into_buffer(&self.input, &mut self.output, None)
            .map_err(|error| {
                CoreError::Playback(format!("Sample-rate conversion failed: {error}"))
            })?;
        let frames = written as u64;
        let frames = limit.map_or(frames, |limit| frames.min(limit - self.output_frames));
        self.output_frames += frames;
        let frames = frames as usize;
        match self.output.as_slice() {
            [mono] => output.extend_from_slice(&mono[..frames]),
            [left, right] => {
                let start = output.len();
                output.resize(start + frames * 2, 0.0);
                let (stereo, _) = output[start..].as_chunks_mut::<2>();
                for ((frame, left), right) in stereo.iter_mut().zip(left).zip(right) {
                    *frame = [*left, *right];
                }
            }
            channels => {
                for index in 0..frames {
                    output.extend(channels.iter().map(|channel| channel[index]));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resamples_across_packet_boundaries_and_flushes_to_the_exact_duration() {
        for (source, device, input_frames) in [
            (44_100, 48_000, 6615),
            (96_000, 48_000, 14_401),
            (44_100, 48_000, 19),
        ] {
            let mut converter = RateConverter::new(source, device, 2).unwrap().unwrap();
            let input = [0.25, 0.0].repeat(input_frames);
            let mut output = Vec::new();
            let mut packet_output = Vec::new();
            for packet in input.chunks(74) {
                converter.convert(packet, &mut packet_output).unwrap();
                output.extend_from_slice(&packet_output);
            }
            converter.finish(&mut packet_output).unwrap();
            output.extend_from_slice(&packet_output);
            let expected = (input_frames as f64 * f64::from(device) / f64::from(source)).round();
            assert_eq!(output.len(), expected as usize * 2);
            assert!(
                output
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|frame| frame[1] == 0.0)
            );
            let middle = output[(expected as usize / 2) * 2];
            if input_frames >= BLOCK {
                assert!((middle - 0.25).abs() < 0.01);
            } else {
                assert!(middle > 0.1);
            }
        }
        assert!(RateConverter::new(48_000, 48_000, 2).unwrap().is_none());
    }

    #[test]
    fn packet_boundaries_preserve_every_sample_in_mono_stereo_and_surround() {
        for channels in [1, 2, 6] {
            let mut whole = RateConverter::new(44_100, 48_000, channels)
                .unwrap()
                .unwrap();
            let mut split = RateConverter::new(44_100, 48_000, channels)
                .unwrap()
                .unwrap();
            let channels = usize::from(channels);
            let input: Vec<_> = (0..741 * channels)
                .map(|sample| (sample as f32 * 0.127).sin())
                .collect();
            let mut expected = Vec::new();
            let mut packet_output = Vec::new();
            whole.convert(&input, &mut expected).unwrap();
            whole.finish(&mut packet_output).unwrap();
            expected.extend_from_slice(&packet_output);

            let mut actual = Vec::new();
            for packet in input.chunks(137 * channels) {
                split.convert(packet, &mut packet_output).unwrap();
                actual.extend_from_slice(&packet_output);
            }
            split.finish(&mut packet_output).unwrap();
            actual.extend_from_slice(&packet_output);

            assert!(
                expected
                    .iter()
                    .map(|sample| sample.to_bits())
                    .eq(actual.iter().map(|sample| sample.to_bits()))
            );
        }
    }

    #[test]
    fn stored_phase_ratios_match_linear_interpolation() {
        for (source, device) in [(96_000, 48_000), (192_000, 48_000), (48_000, 96_000)] {
            let ratio = f64::from(device) / f64::from(source);
            let mut linear = SincFixedIn::<f32>::new(
                ratio,
                1.0,
                SincInterpolationParameters {
                    sinc_len: 128,
                    f_cutoff: 0.95,
                    interpolation: SincInterpolationType::Linear,
                    oversampling_factor: OVERSAMPLING,
                    window: WindowFunction::BlackmanHarris2,
                },
                BLOCK,
                1,
            )
            .unwrap();
            let mut converter = RateConverter::new(source, device, 1).unwrap().unwrap();
            let input: Vec<_> = (0..BLOCK * 4).map(|i| (i as f32 * 0.127).sin()).collect();
            let mut expected = Vec::new();
            for block in input.chunks(BLOCK) {
                expected.extend(linear.process(&[block], None).unwrap().remove(0));
            }
            let mut actual = Vec::new();
            converter.convert(&input, &mut actual).unwrap();
            assert!(!actual.is_empty());
            assert!(
                expected
                    .iter()
                    .map(|sample| sample.to_bits())
                    .eq(actual.iter().map(|sample| sample.to_bits()))
            );
        }
    }

    #[test]
    fn conversion_keeps_a_pcm_impulse_at_its_source_time() {
        for (source, device) in [(44_100, 48_000), (96_000, 48_000)] {
            let mut converter = RateConverter::new(source, device, 1).unwrap().unwrap();
            let mut input = vec![0.0; 1000];
            input[400] = 0.75;
            let mut output = Vec::new();
            converter.convert(&input, &mut output).unwrap();
            let mut tail = Vec::new();
            converter.finish(&mut tail).unwrap();
            output.extend(tail);
            let peak = output
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
                .unwrap()
                .0;
            let expected = (400.0 * f64::from(device) / f64::from(source)).round() as usize;
            assert!(
                peak.abs_diff(expected) <= 1,
                "source {source}, peak {peak}, expected {expected}"
            );
        }
    }

    #[test]
    fn rate_converter_reset_reuses_engine_with_identical_output() {
        let mut fresh = RateConverter::new(96_000, 48_000, 2).unwrap().unwrap();
        let mut reused = RateConverter::new(96_000, 48_000, 2).unwrap().unwrap();
        assert!(reused.matches(96_000, 48_000, 2));
        assert!(!reused.matches(44_100, 48_000, 2));
        let input: Vec<_> = (0..3000 * 2).map(|i| (i as f32 * 0.031).sin()).collect();
        let mut scratch = Vec::new();
        reused.convert(&input, &mut scratch).unwrap();
        reused.reset();

        let mut expected = Vec::new();
        let mut actual = Vec::new();
        let mut tail = Vec::new();
        fresh.convert(&input, &mut expected).unwrap();
        fresh.finish(&mut tail).unwrap();
        expected.extend_from_slice(&tail);

        reused.convert(&input, &mut actual).unwrap();
        reused.finish(&mut tail).unwrap();
        actual.extend_from_slice(&tail);
        assert!(
            expected
                .iter()
                .map(|s| s.to_bits())
                .eq(actual.iter().map(|s| s.to_bits()))
        );
    }
}
