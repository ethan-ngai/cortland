use std::time::Duration;

use cortland_core::{AudioQuality, CoreResult};
use openjoc_api::{OpenJocPacket, OpenJocPcmFrame, OpenJocSession};
use openjoc_eac3::parse_syncframe_header;
use symphonia::core::{
    codecs::{CODEC_TYPE_AAC, CODEC_TYPE_ALAC, CodecParameters, Decoder, DecoderOptions},
    formats::Packet,
};

use crate::native::{StreamFormat, atmos, decode};

use super::{
    failure,
    fragment::{Codec, Init},
};

pub(super) struct PacketDecoder {
    decoder: Backend,
    duration: Duration,
    timescale: u32,
}

enum Backend {
    Standard {
        params: CodecParameters,
        codec: Box<dyn Decoder>,
        samples: decode::Interleaved,
    },
    Atmos {
        session: Box<OpenJocSession>,
        format: Option<StreamFormat>,
        speaker_bed: bool,
    },
}

impl PacketDecoder {
    pub(super) fn new(
        init: &Init,
        duration: Duration,
        speaker_bed: bool,
        binaural: impl FnOnce() -> CoreResult<OpenJocSession>,
    ) -> CoreResult<Self> {
        let decoder = match init.codec() {
            Codec::Alac | Codec::Aac => {
                let mut params = CodecParameters::new();
                let codec = if init.codec() == Codec::Alac {
                    CODEC_TYPE_ALAC
                } else {
                    CODEC_TYPE_AAC
                };
                params.codec = codec;
                params.with_extra_data(init.config().into());
                if decode::oversized_alac_config(&params) {
                    return Err(failure("ALAC packet exceeds decoder limits"));
                }
                let codec = symphonia::default::get_codecs()
                    .make(&params, &DecoderOptions::default())
                    .map_err(|_| failure("Invalid Apple Music audio codec configuration"))?;
                Backend::Standard {
                    params,
                    codec,
                    samples: decode::Interleaved::default(),
                }
            }
            Codec::Eac3 => Backend::Atmos {
                session: Box::new(if speaker_bed {
                    atmos::speaker_bed_session()?
                } else {
                    binaural()?
                }),
                format: None,
                speaker_bed,
            },
        };
        Ok(Self {
            decoder,
            duration,
            timescale: init.timescale(),
        })
    }

    pub(super) fn reset(&mut self) -> CoreResult<()> {
        match &mut self.decoder {
            Backend::Standard { codec, .. } => codec.reset(),
            Backend::Atmos {
                session, format, ..
            } => {
                session.try_reset().map_err(atmos::atmos_error)?;
                *format = None;
            }
        }
        Ok(())
    }

    pub(super) fn decode(
        &mut self,
        bytes: &[u8],
        duration: u32,
        mut emit: impl FnMut(StreamFormat, Vec<f32>) -> CoreResult<()>,
    ) -> CoreResult<()> {
        match &mut self.decoder {
            Backend::Standard {
                params,
                codec,
                samples,
            } => {
                let audio = codec
                    .decode(&Packet::new_from_slice(0, 0, u64::from(duration), bytes))
                    .map_err(|_| failure("Apple Music packet decoding failed"))?;
                let spec = *audio.spec();
                let channels = spec.channels.count();
                if channels == 0
                    || spec.rate == 0
                    || audio.capacity() > decode::MAX_PACKET_SAMPLES / channels
                {
                    return Err(failure("Invalid decoded audio packet"));
                }
                let frames = if duration == 0 {
                    audio.frames()
                } else {
                    let expected =
                        u64::from(duration) * u64::from(spec.rate) / u64::from(self.timescale);
                    let expected = usize::try_from(expected)
                        .map_err(|_| failure("Invalid media sample duration"))?;
                    if expected > audio.frames()
                        || params.codec == CODEC_TYPE_ALAC && expected != audio.frames()
                    {
                        return Err(failure("Decoded frames differ from media sample duration"));
                    }
                    expected
                };
                if frames == 0 {
                    return Ok(());
                }
                let pcm = decode::interleave_owned(samples, audio, frames);
                let format = StreamFormat {
                    sample_rate: spec.rate,
                    channels: channels as u16,
                    duration: self.duration,
                    quality: decode::quality(codec.codec_params(), params, spec.rate),
                };
                emit(format, pcm)
            }
            Backend::Atmos {
                session,
                format,
                speaker_bed,
            } => {
                let header = parse_syncframe_header(bytes).map_err(atmos::atmos_error)?;
                session
                    .push_packet(OpenJocPacket {
                        data: bytes,
                        pts_samples: None,
                        discontinuity: false,
                        preroll: false,
                    })
                    .map_err(atmos::atmos_error)?;
                if session.diagnostics().profile.is_none() {
                    return Err(failure("E-AC-3 stream lacks supported JOC metadata"));
                }
                if format.is_some_and(|format| format.sample_rate != header.sample_rate) {
                    return Err(failure("E-AC-3 sample rate changed"));
                }
                let format = *format.get_or_insert(StreamFormat {
                    sample_rate: header.sample_rate,
                    channels: if *speaker_bed {
                        atmos::SPATIAL_BED_CHANNELS.len() as u16
                    } else {
                        atmos::OUTPUT_CHANNELS
                    },
                    duration: self.duration,
                    quality: Some(AudioQuality::DolbyAtmos),
                });
                emit_atmos(session, format, *speaker_bed, &mut emit)
            }
        }
    }

    pub(super) fn finish(
        &mut self,
        mut emit: impl FnMut(StreamFormat, Vec<f32>) -> CoreResult<()>,
    ) -> CoreResult<()> {
        if let Backend::Atmos {
            session,
            format: Some(format),
            speaker_bed,
        } = &mut self.decoder
        {
            session.drain().map_err(atmos::atmos_error)?;
            emit_atmos(session, *format, *speaker_bed, &mut emit)?;
        }
        Ok(())
    }

    pub(super) fn into_atmos_session(self) -> Option<(bool, OpenJocSession)> {
        match self.decoder {
            Backend::Atmos {
                session,
                speaker_bed,
                ..
            } => Some((speaker_bed, *session)),
            Backend::Standard { .. } => None,
        }
    }
}

fn emit_atmos(
    session: &mut OpenJocSession,
    format: StreamFormat,
    speaker_bed: bool,
    emit: &mut impl FnMut(StreamFormat, Vec<f32>) -> CoreResult<()>,
) -> CoreResult<()> {
    while let Some(OpenJocPcmFrame {
        channel_labels,
        channel_count,
        interleaved_f32,
        ..
    }) = session.receive_frame()
    {
        if channel_count != usize::from(format.channels)
            || speaker_bed && channel_labels != atmos::SPATIAL_BED_CHANNELS
        {
            return Err(failure("Unexpected Atmos speaker layout"));
        }
        emit(format, interleaved_f32)?;
    }
    Ok(())
}
