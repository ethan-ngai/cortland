use std::{
    fmt::Display,
    fs::File,
    io::{BufReader, Read, Seek, SeekFrom},
    path::Path,
    time::Duration,
};

use cortland_core::{AudioQuality, CoreError, CoreResult};
use openjoc_api::{
    BinauralConfig, BinauralLfePolicy, OpenJocConfig, OpenJocPacket, OpenJocSession, RenderMode,
};
use openjoc_eac3::{
    GENERAL_MAX_ACCESS_UNIT_BYTES, SyncframeIndexEntry, group_access_units, parse_syncframe_header,
};

use super::StreamFormat;

const SYNCFRAME_PREFIX_BYTES: usize = 6;
const SEEK_PREROLL_MS: u64 = 256;
pub(crate) const OUTPUT_CHANNELS: u16 = 2;
pub(crate) const SPATIAL_BED_CHANNELS: [&str; 12] = [
    "FL", "FR", "FC", "LFE", "Lb", "Rb", "Ls", "Rs", "TFL", "TFR", "TBL", "TBR",
];

#[derive(Clone, Copy)]
struct AccessUnit {
    offset: u64,
    size: usize,
    frame_start: u64,
}

/// Renders clear E-AC-3 JOC to binaural headphone PCM. AVR bitstream transport
/// would require a separate output path.
pub(super) struct AtmosDecoder {
    source: BufReader<File>,
    units: Vec<AccessUnit>,
    packet: Vec<u8>,
    session: OpenJocSession,
    next_unit: usize,
    pending_pcm: Option<Vec<f32>>,
    sample_rate: u32,
    total_frames: u64,
    position: u64,
}

impl AtmosDecoder {
    pub(super) fn open(path: &Path) -> CoreResult<Self> {
        let mut source = BufReader::new(File::open(path).map_err(atmos_error)?);
        let length = usize::try_from(source.get_ref().metadata().map_err(atmos_error)?.len())
            .map_err(atmos_error)?;
        let headers = index_syncframes(&mut source, length)?;
        let access_units = group_access_units(&headers).map_err(atmos_error)?;
        let sample_rate = access_units
            .first()
            .ok_or_else(|| atmos_error("empty E-AC-3 stream"))?
            .sample_rate;
        let mut units = Vec::with_capacity(access_units.len());
        let mut total_frames = 0;
        for unit in access_units {
            if unit.sample_rate != sample_rate {
                return Err(atmos_error("E-AC-3 sample rate changed"));
            }
            let start = headers[unit.first_frame].offset;
            let end = headers
                .get(unit.first_frame + unit.frame_count)
                .map_or(length, |next| next.offset);
            if end - start > GENERAL_MAX_ACCESS_UNIT_BYTES {
                return Err(atmos_error("E-AC-3 access unit exceeds the decoder limit"));
            }
            units.push(AccessUnit {
                offset: start as u64,
                size: end - start,
                frame_start: total_frames,
            });
            total_frames += u64::from(unit.samples);
        }

        let session = binaural_session()?;
        source.rewind().map_err(atmos_error)?;
        let mut decoder = Self {
            source,
            units,
            packet: Vec::new(),
            session,
            next_unit: 0,
            pending_pcm: None,
            sample_rate,
            total_frames,
            position: 0,
        };

        // Successful JOC reconstruction validates more than the codec name or addbsi marker.
        decoder.push_next_unit()?;
        if decoder.session.diagnostics().profile.is_none() {
            return Err(atmos_error("stream has no supported JOC metadata"));
        }
        Ok(decoder)
    }

    pub(super) fn read(&mut self) -> CoreResult<Option<Vec<f32>>> {
        if self.position == self.total_frames {
            return Ok(None);
        }
        let mut pcm = if let Some(pcm) = self.pending_pcm.take() {
            pcm
        } else {
            self.decode_frame()?
        };
        let channels = usize::from(OUTPUT_CHANNELS);
        let frames = (pcm.len() / channels) as u64;
        let frames_to_play = frames.min(self.total_frames - self.position);
        // Keep the device's media timeline aligned with the source, excluding the FIR tail.
        pcm.truncate(frames_to_play as usize * channels);
        self.position += frames_to_play;
        Ok(Some(pcm))
    }

    pub(super) fn seek(&mut self, position: Duration) -> CoreResult<()> {
        let target = (position.as_nanos() * u128::from(self.sample_rate) / 1_000_000_000)
            .min(u128::from(self.total_frames)) as u64;
        let target = if position >= self.format().duration {
            self.total_frames
        } else {
            target
        };
        let preroll = u64::from(self.sample_rate) * SEEK_PREROLL_MS / 1_000;
        if target == self.total_frames {
            self.position = target;
            self.pending_pcm = None;
            return Ok(());
        }
        // Jump directly to a nearby preroll unit for backward seeks or large forward jumps
        // instead of decoding every access unit from the start of the file.
        if target < self.position || target.saturating_sub(self.position) > preroll * 2 {
            let decode_from = target.saturating_sub(preroll);
            let unit_index = self
                .units
                .partition_point(|unit| unit.frame_start <= decode_from)
                .saturating_sub(1);
            let unit = self.units[unit_index];
            self.session.try_reset().map_err(atmos_error)?;
            self.source
                .seek(SeekFrom::Start(unit.offset))
                .map_err(atmos_error)?;
            self.next_unit = unit_index;
            self.pending_pcm = None;
            self.position = unit.frame_start;
        }
        while self.position < target {
            let start = self.position;
            let mut pcm = self
                .read()?
                .ok_or_else(|| atmos_error("unexpected end of rendered PCM"))?;
            if self.position > target {
                let skip = (target - start) as usize * usize::from(OUTPUT_CHANNELS);
                self.pending_pcm = Some(pcm.split_off(skip));
                self.position = target;
            }
        }
        Ok(())
    }

    pub(super) fn format(&self) -> StreamFormat {
        StreamFormat {
            sample_rate: self.sample_rate,
            channels: OUTPUT_CHANNELS,
            duration: Duration::from_secs_f64(
                self.total_frames as f64 / f64::from(self.sample_rate),
            ),
            quality: Some(AudioQuality::DolbyAtmos),
        }
    }

    fn decode_frame(&mut self) -> CoreResult<Vec<f32>> {
        loop {
            if let Some(frame) = self.session.receive_frame() {
                return Ok(frame.interleaved_f32);
            }
            if self.next_unit < self.units.len() {
                self.push_next_unit()?;
            } else if self.session.is_drained() {
                return Err(atmos_error("unexpected end of rendered PCM"));
            } else {
                self.session.drain().map_err(atmos_error)?;
            }
        }
    }

    fn push_next_unit(&mut self) -> CoreResult<()> {
        self.packet.resize(self.units[self.next_unit].size, 0);
        self.source
            .read_exact(&mut self.packet)
            .map_err(atmos_error)?;
        self.session
            .push_packet(OpenJocPacket {
                data: &self.packet,
                pts_samples: None,
                discontinuity: false,
                preroll: false,
            })
            .map_err(atmos_error)?;
        self.next_unit += 1;
        Ok(())
    }
}

fn index_syncframes(
    source: &mut BufReader<File>,
    length: usize,
) -> CoreResult<Vec<SyncframeIndexEntry>> {
    let mut index = Vec::new();
    let mut offset = 0;
    while offset < length {
        let mut prefix = [0; SYNCFRAME_PREFIX_BYTES];
        source.read_exact(&mut prefix).map_err(atmos_error)?;
        let header = parse_syncframe_header(&prefix).map_err(atmos_error)?;
        if header.frame_size < prefix.len() || header.frame_size > length - offset {
            return Err(atmos_error("invalid E-AC-3 syncframe size"));
        }
        index.push(SyncframeIndexEntry { offset, header });
        offset += header.frame_size;
        source
            .seek_relative((header.frame_size - prefix.len()) as i64)
            .map_err(atmos_error)?;
    }
    Ok(index)
}

pub(crate) fn binaural_session() -> CoreResult<OpenJocSession> {
    let mut binaural = BinauralConfig::builtin_generic("7.1.4");
    binaural.lfe_policy = BinauralLfePolicy::EqualPowerDualMono;
    OpenJocSession::new(OpenJocConfig {
        render_mode: RenderMode::Binaural,
        binaural: Some(binaural),
        ..OpenJocConfig::default()
    })
    .map_err(atmos_error)
}

pub(crate) fn speaker_bed_session() -> CoreResult<OpenJocSession> {
    OpenJocSession::new(OpenJocConfig {
        render_mode: RenderMode::Speaker,
        speaker_layout: "7.1.4".into(),
        ..OpenJocConfig::default()
    })
    .map_err(atmos_error)
}

pub(crate) fn atmos_error(error: impl Display) -> CoreError {
    CoreError::Playback(format!("E-AC-3 JOC: {error}"))
}
