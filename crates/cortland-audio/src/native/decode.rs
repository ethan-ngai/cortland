use std::fmt::Display;
use std::fs::File;
use std::io::ErrorKind;
use std::path::Path;
use std::time::Duration;

use cortland_core::{AudioQuality, CoreError, CoreResult};
use symphonia::core::audio::{AudioBufferRef, SampleBuffer, Signal};
use symphonia::core::codecs::{
    CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CODEC_TYPE_FLAC, CodecParameters, Decoder as CodecDecoder,
    DecoderOptions,
};
use symphonia::core::errors::Error as DecodeError;
use symphonia::core::formats::{FormatOptions, FormatReader, SeekMode, SeekTo};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::{Hint, ProbeResult};
use symphonia::core::units::TimeBase;

use super::StreamFormat;

const NANOS_PER_SECOND: u128 = 1_000_000_000;
pub(crate) const MAX_PACKET_SAMPLES: usize = 1 << 20;

pub(crate) struct Decoder {
    reader: Box<dyn FormatReader>,
    codec: Box<dyn CodecDecoder>,
    track_id: u32,
    format: StreamFormat,
    time_base: TimeBase,
    start_ts: u64,
    seek_target: Option<u128>,
    samples: Interleaved,
}

impl Decoder {
    pub(super) fn open(path: &Path) -> CoreResult<Self> {
        let file = File::open(path).map_err(|error| playback_error("open media", error))?;
        let source = MediaSourceStream::new(Box::new(file), MediaSourceStreamOptions::default());
        let mut hint = Hint::new();
        if let Some(extension) = path.extension().and_then(|value| value.to_str()) {
            hint.with_extension(extension);
        }
        Self::from_source(source, &hint)
    }

    pub(crate) fn from_source(source: MediaSourceStream, hint: &Hint) -> CoreResult<Self> {
        Self::from_probe(Self::probe(source, hint)?)
    }

    pub(crate) fn probe(source: MediaSourceStream, hint: &Hint) -> CoreResult<ProbeResult> {
        symphonia::default::get_probe()
            .format(
                hint,
                source,
                &FormatOptions::default(),
                &MetadataOptions::default(),
            )
            .map_err(|error| playback_error("probe media", error))
    }

    pub(crate) fn from_probe(probe: ProbeResult) -> CoreResult<Self> {
        let reader = probe.format;
        let (track, codec) = reader
            .default_track()
            .into_iter()
            .chain(reader.tracks())
            .find_map(|track| {
                if oversized_alac_config(&track.codec_params) {
                    return None;
                }
                let codec = symphonia::default::get_codecs()
                    .make(&track.codec_params, &DecoderOptions::default())
                    .ok()?;
                Some((track, codec))
            })
            .ok_or_else(|| playback_error("open media", "no supported audio track"))?;

        let params = codec.codec_params();
        // Container metadata can omit the channel layout. Symphonia's decoder
        // initializes its signal spec from the codec configuration.
        let spec = *codec.last_decoded().spec();
        let sample_rate = spec.rate;
        let channels = spec.channels.count() as u16;
        if sample_rate == 0 || channels == 0 {
            return Err(playback_error("open media", "invalid audio signal spec"));
        }
        let time_base = track
            .codec_params
            .time_base
            .unwrap_or_else(|| TimeBase::new(1, sample_rate));
        let duration =
            track
                .codec_params
                .n_frames
                .or(params.n_frames)
                .map_or(Duration::ZERO, |frames| {
                    let time = time_base.calc_time(frames);
                    Duration::new(time.seconds, (time.frac * 1e9) as u32)
                });

        Ok(Self {
            track_id: track.id,
            start_ts: track.codec_params.start_ts,
            format: StreamFormat {
                sample_rate,
                channels,
                duration,
                quality: quality(params, &track.codec_params, sample_rate),
            },
            reader,
            codec,
            time_base,
            seek_target: None,
            samples: Interleaved::default(),
        })
    }

    pub(crate) fn format(&self) -> StreamFormat {
        self.format
    }

    pub(crate) fn read(&mut self) -> CoreResult<Option<&[f32]>> {
        loop {
            let packet = match self.reader.next_packet() {
                Ok(packet) => packet,
                Err(DecodeError::IoError(error)) if error.kind() == ErrorKind::UnexpectedEof => {
                    return Ok(None);
                }
                Err(error) => return Err(playback_error("read media packet", error)),
            };
            if packet.track_id() != self.track_id {
                continue;
            }

            let audio = self
                .codec
                .decode(&packet)
                .map_err(|error| playback_error("decode media packet", error))?;
            let spec = *audio.spec();
            let channels = usize::from(self.format.channels);
            if spec.rate != self.format.sample_rate || spec.channels.count() != channels {
                return Err(playback_error(
                    "decode media packet",
                    "audio format changed",
                ));
            }

            // A demuxer can land before the requested time. Decode its preroll before trimming.
            let mut skip_frames = 0;
            if let Some(target) = self.seek_target {
                let packet_time =
                    u128::from(packet.ts()) * u128::from(self.time_base.numer) * NANOS_PER_SECOND;
                let frame_delta = target
                    .saturating_sub(packet_time)
                    .saturating_mul(u128::from(spec.rate));
                let frames =
                    frame_delta.div_ceil(u128::from(self.time_base.denom) * NANOS_PER_SECOND);
                if frames >= audio.frames() as u128 {
                    continue;
                }
                skip_frames = frames as usize;
            }
            if audio.frames() == 0 {
                continue;
            }
            if audio.capacity() > MAX_PACKET_SAMPLES / channels {
                return Err(playback_error(
                    "decode media packet",
                    "audio packet exceeds sample limit",
                ));
            }

            self.seek_target = None;
            let samples = interleave(&mut self.samples, audio);
            return Ok(Some(&samples[skip_frames * channels..]));
        }
    }

    pub(crate) fn seek(&mut self, position: Duration) -> CoreResult<()> {
        let tick_nanos = u128::from(self.time_base.numer) * NANOS_PER_SECOND;
        let target = u128::from(self.start_ts) * tick_nanos
            + position.as_nanos() * u128::from(self.time_base.denom);
        let ts = u64::try_from(target / tick_nanos)
            .map_err(|error| playback_error("seek media", error))?;
        let seeked = self
            .reader
            .seek(
                SeekMode::Accurate,
                SeekTo::TimeStamp {
                    ts,
                    track_id: self.track_id,
                },
            )
            .map_err(|error| playback_error("seek media", error))?;
        self.codec.reset();
        self.seek_target = Some(target);
        if seeked.actual_ts > ts {
            return Err(playback_error(
                "seek media",
                "demuxer skipped requested position",
            ));
        }
        Ok(())
    }
}

#[derive(Default)]
pub(crate) struct Interleaved {
    stereo: Vec<f32>,
    fallback: Option<SampleBuffer<f32>>,
}

pub(crate) fn interleave<'a>(samples: &'a mut Interleaved, audio: AudioBufferRef<'_>) -> &'a [f32] {
    let spec = *audio.spec();
    let capacity = audio.capacity();
    if spec.channels.count() == 2
        && let AudioBufferRef::S32(audio) = &audio
    {
        samples.stereo.resize(audio.frames() * 2, 0.0);
        for (pair, (&left, &right)) in samples
            .stereo
            .as_chunks_mut::<2>()
            .0
            .iter_mut()
            .zip(audio.chan(0).iter().zip(audio.chan(1)))
        {
            // Scaling by 2^-31 preserves the i32-to-f32 rounding.
            const SCALE: f32 = 1.0 / 2_147_483_648.0;
            pair[0] = left as f32 * SCALE;
            pair[1] = right as f32 * SCALE;
        }
        return &samples.stereo;
    }
    let buffer = samples
        .fallback
        .get_or_insert_with(|| SampleBuffer::new(capacity as u64, spec));
    if buffer.capacity() < capacity * spec.channels.count() {
        *buffer = SampleBuffer::new(capacity as u64, spec);
    }
    buffer.copy_interleaved_ref(audio);
    buffer.samples()
}

pub(crate) fn interleave_owned(
    samples: &mut Interleaved,
    audio: AudioBufferRef<'_>,
    frames: usize,
) -> Vec<f32> {
    let spec = *audio.spec();
    let channels = spec.channels.count();
    if channels == 2
        && let AudioBufferRef::S32(audio) = &audio
    {
        const SCALE: f32 = 1.0 / 2_147_483_648.0;
        let mut out = Vec::with_capacity(frames * 2);
        let left = &audio.chan(0)[..frames];
        let right = &audio.chan(1)[..frames];
        for (&l, &r) in left.iter().zip(right) {
            out.push(l as f32 * SCALE);
            out.push(r as f32 * SCALE);
        }
        return out;
    }
    let pcm = interleave(samples, audio);
    pcm[..frames * channels].to_vec()
}

pub(crate) fn oversized_alac_config(params: &CodecParameters) -> bool {
    if params.codec != CODEC_TYPE_ALAC {
        return false;
    }
    let Some(cookie) = params
        .extra_data
        .as_deref()
        .filter(|cookie| cookie.len() >= 10)
    else {
        return false;
    };
    // The ALAC decoder allocates its first buffer before decoding any packets.
    let frame_length = u32::from_be_bytes([cookie[0], cookie[1], cookie[2], cookie[3]]);
    u64::from(frame_length) * u64::from(cookie[9]) > MAX_PACKET_SAMPLES as u64
}

pub(crate) fn quality(
    params: &CodecParameters,
    track: &CodecParameters,
    sample_rate: u32,
) -> Option<AudioQuality> {
    match track.codec {
        CODEC_TYPE_AAC => Some(AudioQuality::LossyStereo),
        CODEC_TYPE_ALAC | CODEC_TYPE_FLAC => {
            let bit_depth = params
                .bits_per_sample
                .or(track.bits_per_sample)
                .and_then(|depth| u8::try_from(depth).ok())
                .or_else(|| {
                    // MP4 may expose ALAC bit depth only in the validated magic cookie.
                    if track.codec == CODEC_TYPE_ALAC {
                        track.extra_data.as_deref()?.get(5).copied()
                    } else {
                        None
                    }
                });
            let sample_rate_hz = Some(sample_rate);
            Some(if sample_rate > 48_000 {
                AudioQuality::HiResLossless {
                    sample_rate_hz,
                    bit_depth,
                }
            } else {
                AudioQuality::Lossless {
                    sample_rate_hz,
                    bit_depth,
                }
            })
        }
        _ => None,
    }
}

fn playback_error(action: &str, error: impl Display) -> CoreError {
    CoreError::Playback(format!("{action}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use symphonia::core::audio::{AsAudioBufferRef, AudioBuffer, Channels, SignalSpec};

    #[test]
    fn stereo_i32_interleave_matches_reference_rounding() {
        let values = [
            i32::MIN,
            -16_777_219,
            -1,
            0,
            1,
            16_777_217,
            16_777_219,
            i32::MAX,
        ];
        let spec = SignalSpec::new(96_000, Channels::FRONT_LEFT | Channels::FRONT_RIGHT);
        let mut input = AudioBuffer::<i32>::new(values.len() as u64, spec);
        input.render_silence(None);
        input.chan_mut(0).copy_from_slice(&values);
        for (sample, value) in input.chan_mut(1).iter_mut().zip(values.into_iter().rev()) {
            *sample = value;
        }
        let mut reference = SampleBuffer::<f32>::new(values.len() as u64, spec);
        reference.copy_interleaved_ref(input.as_audio_buffer_ref());
        let mut buffer = Interleaved::default();
        let actual = interleave(&mut buffer, input.as_audio_buffer_ref());
        assert_eq!(actual.len(), reference.samples().len());
        assert!(
            actual
                .iter()
                .zip(reference.samples())
                .all(|(actual, expected)| actual.to_bits() == expected.to_bits())
        );
    }
}
