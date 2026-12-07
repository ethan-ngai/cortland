use cortland_core::{CoreError, CoreResult};
use rubato::{
    Resampler, SincFixedIn, SincInterpolationParameters, SincInterpolationType, WindowFunction,
};

const BLOCK: usize = 256;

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
        let engine = SincFixedIn::new(
            f64::from(device_rate) / f64::from(source_rate),
            1.0,
            SincInterpolationParameters {
                sinc_len: 128,
                f_cutoff: 0.95,
                interpolation: SincInterpolationType::Linear,
                oversampling_factor: 128,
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

    pub(super) fn convert(&mut self, samples: &[f32], converted: &mut Vec<f32>) -> CoreResult<()> {
        converted.clear();
        for frame in samples.chunks_exact(self.input.len()) {
            for (input, sample) in self.input.iter_mut().zip(frame) {
                input[self.filled] = *sample;
            }
            self.filled += 1;
            self.input_frames += 1;
            if self.filled == BLOCK {
                self.process(converted, None)?;
                self.filled = 0;
            }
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
        for index in 0..frames as usize {
            output.extend(self.output.iter().map(|channel| channel[index]));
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
}
