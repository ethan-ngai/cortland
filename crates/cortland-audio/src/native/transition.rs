//! Stage a short prefix from the effective next queue entry on the PCM worker.
//! The UI still owns queue order. Only its matching Play acknowledges the cut.
use super::resample::RateConverter;
use super::{
    AudioQuality, CoreError, CoreResult, Duration, PreparedNextTrack, Session, SessionDecoder,
    StreamEvent, StreamFormat, streaming,
};
use streaming::{Packet, Ready, StreamOutput};

#[derive(Default)]
pub(super) struct Transition {
    pub(super) ready: Option<Ready>,
    pub(super) hint_only: bool,
    seconds: u8,
    // Mixing, clock rebasing and queue accounting all use device frames.
    head: Vec<f32>,
    conversion: Option<ConvertedPrefix>,
    end: bool,
    overlap: usize,
    mixed: usize,
    appended: usize,
}

struct ConvertedPrefix {
    converter: RateConverter,
    // A manual skip can open another device, so replay the original samples.
    source: Vec<f32>,
    scratch: Vec<f32>,
    device_rate: u32,
}

fn eligible(format: StreamFormat) -> bool {
    format.channels == 2
        && (8_000..=192_000).contains(&format.sample_rate)
        && !format.duration.is_zero()
        && format.quality != Some(AudioQuality::DolbyAtmos)
}

impl PreparedNextTrack {
    pub(super) fn poll_ready(&mut self) -> CoreResult<()> {
        if self.transition.ready.is_none()
            && let Some(StreamEvent::Ready(ready)) = self.reader.event()?
        {
            self.transition.ready = Some(ready);
        }
        Ok(())
    }

    pub(super) fn stage(
        &mut self,
        current: &Session,
        normalize: bool,
    ) -> CoreResult<Option<usize>> {
        let format = current.format;
        if self.transition.hint_only
            || !eligible(format)
            || current.reader().is_none()
            || current.converter.is_some() != (current.output.sample_rate() != format.sample_rate)
        {
            return Ok(None);
        }
        let device_rate = current.output.sample_rate();
        let rate = device_rate as usize;
        let window = Duration::from_secs(u64::from(self.transition.seconds) + 2);
        if !current.eof && format.duration.saturating_sub(current.buffered_end()) > window {
            return Ok(None);
        }
        self.poll_ready()?;
        let t = &mut self.transition;
        let Some(next) = &t.ready else {
            return Ok(None);
        };
        if !eligible(next.format)
            || !matches!(next.output, StreamOutput::Pcm)
            || !next.start.is_zero()
            || next.format.sample_rate != format.sample_rate
            || (normalize && next.sound_check_gain != current.sound_check_gain)
        {
            return Ok(None);
        }
        if let Some(prefix) = &t.conversion {
            if prefix.device_rate != device_rate {
                return Ok(None);
            }
        } else if device_rate != format.sample_rate {
            if !t.head.is_empty() {
                return Ok(None);
            }
            t.conversion =
                RateConverter::new(format.sample_rate, device_rate, 2)?.map(|converter| {
                    ConvertedPrefix {
                        converter,
                        source: Vec::new(),
                        scratch: Vec::new(),
                        device_rate,
                    }
                });
        }
        // Cap overlap at half either recording. Wait for real EOF rather than
        // estimating a sample boundary from rounded catalog milliseconds.
        let max = (usize::from(t.seconds) * rate).min(
            (format.duration.min(next.format.duration).as_secs_f64() * rate as f64 / 2.) as usize,
        );
        let wanted = (max + rate / 4) * 2;
        for _ in 0..64 {
            if t.end || t.head.len() >= wanted {
                break;
            }
            match self.reader.read()? {
                Packet::Audio(block) if !block.is_empty() && block.len().is_multiple_of(2) => {
                    if let Some(prefix) = &mut t.conversion {
                        prefix.converter.convert(&block, &mut prefix.scratch)?;
                        t.head.extend_from_slice(&prefix.scratch);
                        prefix.source.extend(block);
                    } else {
                        t.head.extend(block);
                    }
                }
                Packet::Pending => break,
                Packet::End => {
                    if let Some(prefix) = &mut t.conversion {
                        prefix.converter.finish(&mut prefix.scratch)?;
                        t.head.extend_from_slice(&prefix.scratch);
                    }
                    t.end = true;
                }
                _ => return Err(CoreError::Unavailable("Next stereo stream")),
            }
        }
        Ok(Some(max))
    }

    pub(super) fn restore_prefix(&mut self) {
        let t = &mut self.transition;
        let source = match t.conversion.take() {
            Some(prefix) => prefix.source,
            None => std::mem::take(&mut t.head),
        };
        self.reader.restore_prefix(source, t.end);
    }

    pub(super) fn continue_on(mut self, mut session: Session) -> Session {
        let t = &mut self.transition;
        let ready = t.ready.take().expect("a joined track was prepared");
        session
            .output
            .rebase_pcm(session.submitted_frames - t.mixed as u64);
        session.start = Duration::ZERO;
        session.format = ready.format;
        session.converter = t.conversion.take().map(|prefix| prefix.converter);
        session.sound_check_gain = ready.sound_check_gain;
        session.submitted_frames = (t.mixed + t.appended) as u64;
        session.pending = std::mem::take(&mut t.head);
        session.offset = session.submitted_frames as usize * 2;
        session.eof = t.end;
        session.waiting_for_audio = false;
        session.decoder = SessionDecoder::Streaming(self.reader);
        session
    }
}

impl Session {
    fn collect_tail(&mut self, frames: usize) -> CoreResult<()> {
        let SessionDecoder::Streaming(reader) = &mut self.decoder else {
            return Ok(());
        };
        let mut converted = Vec::new();
        for _ in 0..64 {
            if self.pending.len() - self.offset > frames * 2 {
                break;
            }
            match reader.read()? {
                Packet::Audio(block) if !block.is_empty() && block.len().is_multiple_of(2) => {
                    if self.offset >= self.pending.len() / 2 {
                        self.pending.drain(..self.offset);
                        self.offset = 0;
                    }
                    if let Some(converter) = &mut self.converter {
                        converter.convert(&block, &mut converted)?;
                        self.pending.extend_from_slice(&converted);
                    } else {
                        self.pending.extend(block);
                    }
                }
                Packet::Pending => break,
                Packet::End => {
                    if let Some(converter) = &mut self.converter {
                        converter.finish(&mut converted)?;
                        self.pending.extend_from_slice(&converted);
                    }
                    self.eof = true;
                    break;
                }
                _ => return Err(CoreError::Playback("Invalid stereo packet".into())),
            }
        }
        Ok(())
    }
}

impl Transition {
    pub(super) fn plan(&mut self, current: &mut Session, max: usize) -> CoreResult<()> {
        let rate = current.output.sample_rate() as usize;
        if max > 0 && !current.eof {
            current.collect_tail(max + rate)?;
        }
        if current.eof && self.overlap == 0 && self.appended == 0 {
            let left = (current.pending.len() - current.offset) / 2;
            let frames = max
                .min(left)
                .min(self.head.len().saturating_div(2).saturating_sub(rate / 20));
            if frames >= rate / 20 {
                self.overlap = frames;
            }
        }
        Ok(())
    }

    pub(super) fn engaged(&self) -> bool {
        self.mixed + self.appended != 0
    }

    pub(super) fn mix(&mut self, samples: &mut [f32], remaining: usize) {
        if self.overlap == 0 {
            return;
        }
        let skip = remaining.saturating_sub(self.overlap) * 2;
        let Some(tail) = samples.get_mut(skip..) else {
            return;
        };
        for frame in tail.as_chunks_mut::<2>().0 {
            let i = self.mixed;
            let weight = i as f32 / (self.overlap - 1) as f32;
            for (channel, value) in frame.iter_mut().enumerate() {
                *value += (self.head[2 * i + channel] - *value) * weight;
            }
            self.mixed += 1;
        }
    }

    pub(super) fn bridge(&mut self, session: &mut Session) -> CoreResult<()> {
        if !session.eof || session.offset != session.pending.len() {
            return Ok(());
        }
        let room = session
            .output
            .refill_target()
            .saturating_sub(session.output.queued_frames());
        let start = self.mixed + self.appended;
        let count = room
            .min(self.head.len() / 2 - start)
            .min((session.output.sample_rate() as usize / 4).saturating_sub(self.appended));
        if count > 0 {
            // DSP mutates the input. Keep the speculative prefix intact for a manual skip.
            let mut block = self.head[start * 2..(start + count) * 2].to_vec();
            session.output.push(&mut block)?;
            self.appended += count;
        }
        Ok(())
    }
}

impl Transition {
    pub(super) fn new(seconds: u8) -> Self {
        Self {
            seconds,
            ..Self::default()
        }
    }
    pub(super) fn reset_progress(&mut self) {
        self.overlap = 0;
        self.mixed = 0;
        self.appended = 0;
    }
    pub(super) fn with_hint_only(mut self, value: bool) -> Self {
        self.hint_only = value;
        self
    }

    pub(super) fn set_duration(&mut self, seconds: u8) {
        if self.seconds != seconds && !self.engaged() {
            self.seconds = seconds;
            self.reset_progress();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::native::{StreamReader, output};
    const RATE: usize = 8_000;

    fn setup(seconds: u8, outgoing: Vec<f32>, incoming: Vec<f32>) -> (Session, PreparedNextTrack) {
        let format = StreamFormat {
            channels: 2,
            sample_rate: RATE as u32,
            duration: Duration::from_secs(3),
            quality: None,
        };
        let (reader, send) = StreamReader::test_packets();
        send.send(Ok(Packet::Audio(outgoing))).unwrap();
        send.send(Ok(Packet::End)).unwrap();
        let mut output = output::output_with_played_frames(format, 0);
        output.set_gain(1.);
        output.resume().unwrap();
        let session = Session {
            decoder: SessionDecoder::Streaming(reader),
            format,
            output,
            sound_check_gain: 1.,
            start: Duration::ZERO,
            submitted_frames: 0,
            eof: false,
            waiting_for_audio: false,
            pending: Vec::new(),
            offset: 0,
            converter: None,
        };
        let (reader, send) = StreamReader::test_packets();
        send.send(Ok(Packet::Audio(incoming))).unwrap();
        send.send(Ok(Packet::End)).unwrap();
        let mut transition = Transition::new(seconds);
        transition.ready = Some(Ready {
            format,
            start: Duration::ZERO,
            output: StreamOutput::Pcm,
            sound_check_gain: 1.,
        });
        (
            session,
            PreparedNextTrack {
                id: "2".into(),
                selection: streaming::Selection::test_stereo(),
                reader,
                transition,
            },
        )
    }

    fn pump(session: &mut Session, next: &mut PreparedNextTrack) {
        let frames = next.stage(session, true).unwrap().unwrap();
        next.transition.plan(session, frames).unwrap();
        session
            .refill_transition(Some(&mut next.transition))
            .unwrap();
        next.transition.bridge(session).unwrap();
    }

    fn resampled(
        seconds: u8,
        outgoing: Vec<f32>,
        incoming: Vec<f32>,
    ) -> (Session, PreparedNextTrack) {
        let (mut session, mut next) = setup(seconds, outgoing, incoming);
        session.format.sample_rate = 44_100;
        session.format.duration = Duration::from_secs(2);
        next.transition.ready.as_mut().unwrap().format = session.format;
        session.converter = RateConverter::new(44_100, 48_000, 2).unwrap();
        session.output = output::output_with_played_frames(
            StreamFormat {
                sample_rate: 48_000,
                ..session.format
            },
            0,
        );
        session.output.set_gain(1.);
        session.output.resume().unwrap();
        (session, next)
    }

    #[test]
    fn converted_join_preserves_every_device_frame_and_filter_history() {
        let source: Vec<_> = (0..44_100 * 4)
            .map(|i| 0.25 * (i as f32 * 0.01).sin())
            .collect();
        let mut converter = RateConverter::new(44_100, 48_000, 2).unwrap().unwrap();
        let mut expected = Vec::new();
        converter.convert(&source, &mut expected).unwrap();
        let mut tail = Vec::new();
        converter.finish(&mut tail).unwrap();
        expected.extend(tail);
        let (mut session, mut next) = resampled(0, source.clone(), vec![]);
        // The staged packet ends between converter blocks. The remaining input
        // must continue through the same filter after the queue advances.
        let (reader, tx) = StreamReader::test_packets();
        next.reader = reader;
        for part in source.chunks(56_122) {
            tx.send(Ok(Packet::Audio(part.to_vec()))).unwrap();
        }
        tx.send(Ok(Packet::End)).unwrap();
        let mut block = [0.; 960];
        for reference in expected.chunks(block.len()) {
            pump(&mut session, &mut next);
            session.output.render_pcm(&mut block);
            assert!(block == reference);
        }
        assert!(next.transition.engaged());
        let mut joined = next.continue_on(session);
        for reference in expected.chunks(block.len()) {
            joined.fill().unwrap();
            joined.output.render_pcm(&mut block);
            assert!(block == reference);
        }
        assert_eq!(joined.position(), Duration::from_secs(2));
        assert_eq!(joined.output.queued_frames(), 0);
    }

    #[test]
    fn converted_fade_uses_device_clock_and_manual_skip_restores_source_pcm() {
        let input = vec![0.125; 44_100 * 4];
        let (mut session, mut next) = resampled(1, vec![0.625; input.len()], input.clone());
        let mut block = [0.; 960];
        for i in 0..200 {
            pump(&mut session, &mut next);
            session.output.render_pcm(&mut block);
            if i == 150 {
                assert!((block[0] - 0.375).abs() < 0.001);
            }
        }
        assert_eq!(next.transition.mixed, 48_000);
        let joined = next.continue_on(session);
        assert_eq!(joined.position(), Duration::from_secs(1));

        let (session, mut next) = resampled(1, vec![0.; 1024], input.clone());
        next.stage(&session, false).unwrap().unwrap();
        next.restore_prefix();
        assert!(matches!(next.reader.read().unwrap(), Packet::Audio(samples) if samples == input));
        assert!(matches!(next.reader.read().unwrap(), Packet::End));
    }

    #[test]
    fn gapless_callback_has_no_missing_or_repeated_sample() {
        let frames = RATE * 2 + 71;
        let reference: Vec<_> = (0..(frames + RATE) * 2)
            .map(|i| (i + 1) as f32 / 65536.)
            .collect();
        let (mut session, mut next) = setup(
            0,
            reference[..frames * 2].to_vec(),
            reference[frames * 2..].to_vec(),
        );
        // Catalog duration intentionally differs from the actual end.
        session.format.duration = Duration::from_secs(2);
        let mut actual = Vec::new();
        while actual.len() < frames * 2 {
            pump(&mut session, &mut next);
            let mut block = [0.; 160];
            session.output.render_pcm(&mut block);
            actual.extend(block);
        }
        let mut joined = next.continue_on(session);
        assert_eq!(
            joined.output.played_frames() as usize,
            actual.len() / 2 - frames
        );
        let first = actual.len();
        actual.resize(reference.len(), 0.);
        for block in actual[first..].chunks_mut(160) {
            joined.fill().unwrap();
            joined.output.render_pcm(block);
        }
        for (index, (sample, expected)) in actual.iter().zip(reference).enumerate() {
            assert_eq!(*sample, expected, "sample {index}");
        }
    }

    #[test]
    fn crossfade_tracks_the_real_eof_and_keeps_the_incoming_playhead() {
        let (mut session, mut next) = setup(
            1,
            [0.75, -0.25].repeat(RATE * 2),
            [-0.25, 0.75].repeat(RATE * 2),
        );
        let mut block = [0.; 160];
        for _ in 0..100 {
            pump(&mut session, &mut next);
            session.output.render_pcm(&mut block);
            assert!(
                block
                    .as_chunks::<2>()
                    .0
                    .iter()
                    .all(|pair| *pair == [0.75, -0.25])
            );
        }
        for part in 0..100 {
            pump(&mut session, &mut next);
            session.output.render_pcm(&mut block);
            for (i, pair) in block.as_chunks::<2>().0.iter().enumerate() {
                let phase = (part * 80 + i) as f32 / (RATE - 1) as f32;
                assert_eq!(*pair, [0.75 - phase, -0.25 + phase]);
            }
        }
        let joined = next.continue_on(session);
        assert_eq!(joined.position(), Duration::from_secs(1));
        assert!(joined.output.queued_frames() >= RATE / 4 - 80);
    }

    #[test]
    fn manual_skip_restores_prepared_samples_and_rejects_incompatible_joins() {
        let input = vec![0.375; 512];
        let (mut session, mut next) = setup(2, vec![0.25; 512], input.clone());
        let original = session.format;
        for format in [
            StreamFormat {
                quality: Some(AudioQuality::DolbyAtmos),
                ..original
            },
            StreamFormat {
                duration: Duration::ZERO,
                ..original
            },
            StreamFormat {
                channels: 1,
                ..original
            },
            StreamFormat {
                sample_rate: 44100,
                ..original
            },
        ] {
            session.format = format;
            assert!(next.stage(&session, true).unwrap().is_none());
        }
        session.format = original;
        session.sound_check_gain = 0.75;
        assert!(next.stage(&session, true).unwrap().is_none());
        assert!(next.stage(&session, false).unwrap().is_some());
        next.restore_prefix();
        assert!(matches!(next.reader.read().unwrap(),Packet::Audio(samples) if samples==input));
        assert!(matches!(next.reader.read().unwrap(), Packet::End));
    }
}
