use cortland_core::{CoreError, CoreResult};
use std::ops::Range;

const MAX_DESCRIPTIONS: usize = 16;
const MAX_SAMPLES: usize = 32_768;
const MAX_RANGES: usize = 262_144;
const MAX_REUSABLE_TABLE_ENTRIES: usize = 4096;
const PIFF_SENC: [u8; 16] = [
    0xa2, 0x39, 0x4f, 0x52, 0x5a, 0x9b, 0x4f, 0x14, 0xa2, 0x44, 0x6c, 0x42, 0x7c, 0x64, 0x8d, 0xf4,
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Codec {
    Alac,
    Aac,
    Eac3,
}

pub(super) struct Init {
    track_id: u32,
    sound_check_gain: f32,
    timescale: u32,
    codec: Codec,
    config: Vec<u8>,
    #[cfg(target_os = "macos")]
    eac3_description: Option<Vec<u8>>,
    descriptions: usize,
    defaults: Defaults,
}

pub(super) struct Sample {
    pub(super) range: Range<usize>,
    pub(super) duration: u32,
    pub(super) protected: Range<usize>,
}

#[derive(Default)]
pub(super) struct FragmentSamples {
    pub(super) samples: Vec<Sample>,
    // Sample ranges index this shared table to avoid a heap allocation per packet.
    pub(super) protected: Vec<Range<usize>>,
}

#[derive(Clone, Copy)]
struct Defaults {
    description: u32,
    duration: u32,
    size: u32,
}

impl Init {
    pub(super) fn parse(data: &[u8]) -> CoreResult<Self> {
        let movie = Atom::find(data, b"moov")?;
        let track = movie.child(b"trak")?;
        let mut header = track.child(b"tkhd")?.body();
        let version = header.full_box(1)?.0;
        header.take(if version == 0 { 8 } else { 16 })?;
        let track_id = header.u32()?;
        let media = track.child(b"mdia")?;
        let handler = media.child(b"hdlr")?;
        if handler.data.get(8..12) != Some(b"soun") {
            return Err(invalid("audio track required"));
        }

        let mut header = media.child(b"mdhd")?.body();
        let version = header.full_box(1)?.0;
        header.take(if version == 0 { 8 } else { 16 })?;
        let timescale = header.u32()?;
        if track_id == 0 || timescale == 0 {
            return Err(invalid("invalid track identity or timescale"));
        }

        let table = media.child(b"minf")?.child(b"stbl")?;
        let mut entries = table.child(b"stsd")?.body();
        entries.full_box(0)?;
        let descriptions = entries.u32()? as usize;
        if descriptions == 0 || descriptions > MAX_DESCRIPTIONS {
            return Err(invalid("invalid audio sample description count"));
        }
        let first_entry = entries.atom()?;
        let (codec, cookie) = sample_entry(first_entry)?;
        for _ in 1..descriptions {
            if sample_entry(entries.atom()?)? != (codec, cookie) {
                return Err(invalid("changing audio sample description"));
            }
        }
        entries.finish()?;

        let mut defaults = Defaults {
            description: 1,
            duration: match codec {
                Codec::Alac => 4096,
                Codec::Aac => 1024,
                Codec::Eac3 => 1536,
            },
            size: 0,
        };
        if let Some(extensions) = Atom::optional(movie.data, b"mvex")? {
            let mut boxes = Bytes(extensions.data);
            while !boxes.0.is_empty() {
                let atom = boxes.atom()?;
                if &atom.kind == b"trex" {
                    let mut values = atom.body();
                    values.full_box(0)?;
                    if values.u32()? == track_id {
                        defaults = Defaults {
                            description: values.u32()?,
                            duration: values.u32()?,
                            size: values.u32()?,
                        };
                        break;
                    }
                }
            }
        }
        Ok(Self {
            track_id,
            sound_check_gain: track_sound_check(track).unwrap_or(1.0),
            timescale,
            codec,
            config: cookie.to_vec(),
            #[cfg(target_os = "macos")]
            eac3_description: (codec == Codec::Eac3).then(|| {
                // Preserve the MP4 audio entry and dec3 metadata. The samples
                // handed to AVFoundation are clear, so omit the protection entry.
                let size = 44 + cookie.len() as u32;
                let mut description = Vec::with_capacity(size as usize);
                description.extend_from_slice(&size.to_be_bytes());
                description.extend_from_slice(b"ec-3");
                description.extend_from_slice(&first_entry.data[..28]);
                description.extend_from_slice(&(8 + cookie.len() as u32).to_be_bytes());
                description.extend_from_slice(b"dec3");
                description.extend_from_slice(cookie);
                description
            }),
            descriptions,
            defaults,
        })
    }

    pub(super) fn sound_check_gain(&self) -> f32 {
        self.sound_check_gain
    }

    pub(super) fn codec(&self) -> Codec {
        self.codec
    }

    pub(super) fn config(&self) -> &[u8] {
        &self.config
    }

    pub(super) fn timescale(&self) -> u32 {
        self.timescale
    }

    #[cfg(target_os = "macos")]
    pub(super) fn eac3_description(&self) -> Option<&[u8]> {
        self.eac3_description.as_deref()
    }

    pub(super) fn read_samples(
        &self,
        segment: &[u8],
        segment_offset: u64,
        output: &mut FragmentSamples,
    ) -> CoreResult<()> {
        self.read_prefix(segment, segment.len(), segment_offset, output)
            .map(|_| ())
    }

    /// Index a segment of `size` bytes from the part that has arrived. Returns
    /// false until the last fragment header is complete. Media can still be missing.
    pub(super) fn read_prefix(
        &self,
        prefix: &[u8],
        size: usize,
        segment_offset: u64,
        output: &mut FragmentSamples,
    ) -> CoreResult<bool> {
        let FragmentSamples { samples, protected } = output;
        // Reuse normal tables without retaining unusually large fragment allocations.
        if samples.capacity() > MAX_REUSABLE_TABLE_ENTRIES {
            *samples = Vec::new();
        }
        if protected.capacity() > MAX_REUSABLE_TABLE_ENTRIES {
            *protected = Vec::new();
        }
        samples.clear();
        protected.clear();
        let partial = prefix.len() < size;
        let mut fragment = None;
        let mut range_budget = MAX_RANGES;
        let mut offset = 0;
        while offset < size {
            let mut input = Bytes(prefix.get(offset..).unwrap_or_default());
            if partial && input.0.len() < 16 {
                return Ok(false);
            }
            let (kind, header, end) = input.box_header(offset, size)?;
            match &kind {
                b"moof" if fragment.is_none() => {
                    let Some(data) = prefix.get(header..end) else {
                        return Ok(false);
                    };
                    fragment = Some((offset, Atom { kind, data }.child(b"traf")?));
                }
                b"moof" => return Err(invalid("fragment missing media data")),
                b"mdat" => {
                    let (moof_offset, track) = fragment
                        .take()
                        .ok_or_else(|| invalid("audio data without fragment header"))?;
                    let first = samples.len();
                    self.read_runs(track, moof_offset, segment_offset, header..end, samples)?;
                    protection(track, &mut samples[first..], protected, &mut range_budget)?;
                }
                _ => {}
            }
            offset = end;
        }
        if fragment.is_some() || samples.is_empty() {
            return Err(invalid("incomplete audio fragment"));
        }
        Ok(true)
    }

    fn read_runs(
        &self,
        track: Atom<'_>,
        moof_offset: usize,
        segment_offset: u64,
        data: Range<usize>,
        samples: &mut Vec<Sample>,
    ) -> CoreResult<()> {
        let mut header = track.child(b"tfhd")?.body();
        let flags = header.full_box(0)?.1;
        if header.u32()? != self.track_id || flags & 0x010000 != 0 {
            return Err(invalid("unexpected track or empty audio fragment"));
        }
        let explicit_base = header.has(flags & 0x000001, Bytes::u64)?;
        // A byte range can begin after the base offset of a fragment's data.
        let base = explicit_base.map_or(moof_offset as i128, |absolute| {
            i128::from(absolute) - i128::from(segment_offset)
        });
        let description = header
            .has(flags & 0x000002, Bytes::u32)?
            .unwrap_or(self.defaults.description);
        if description == 0 || description as usize > self.descriptions {
            return Err(invalid("invalid fragment sample description"));
        }
        let duration = header
            .has(flags & 0x000008, Bytes::u32)?
            .unwrap_or(self.defaults.duration);
        let size = header
            .has(flags & 0x000010, Bytes::u32)?
            .unwrap_or(self.defaults.size);
        header.has(flags & 0x000020, Bytes::u32)?;
        header.finish()?;

        let mut next_offset = explicit_base.map_or(data.start as i128, |_| base);
        let mut atoms = track.body();
        let mut reordered = false;
        let first = samples.len();
        while !atoms.0.is_empty() {
            let atom = atoms.atom()?;
            if &atom.kind != b"trun" {
                continue;
            }
            let mut run = atom.body();
            let flags = run.full_box(1)?.1;
            let count = run.u32()? as usize;
            if count > MAX_SAMPLES - samples.len() {
                return Err(invalid("too many audio samples"));
            }
            let offset = run
                .has(flags & 0x000001, Bytes::i32)?
                .map_or(next_offset, |offset| base + i128::from(offset));
            let mut cursor =
                usize::try_from(offset).map_err(|_| invalid("invalid sample data offset"))?;
            run.has(flags & 0x000004, Bytes::u32)?;
            // Samples advance contiguously within each run. Only a nonempty
            // run starting before the previous end can break this ordering.
            if count > 0 && samples.len() > first && cursor < samples[samples.len() - 1].range.end {
                reordered = true;
            }
            samples.reserve(count.min(MAX_REUSABLE_TABLE_ENTRIES));
            for _ in 0..count {
                let duration = run.has(flags & 0x000100, Bytes::u32)?.unwrap_or(duration);
                let size = run.has(flags & 0x000200, Bytes::u32)?.unwrap_or(size);
                run.has(flags & 0x000400, Bytes::u32)?;
                run.has(flags & 0x000800, Bytes::u32)?;
                let end = cursor
                    .checked_add(size as usize)
                    .filter(|&end| end <= data.end && cursor >= data.start)
                    .ok_or_else(|| invalid("sample outside media data"))?;
                if size == 0 || duration == 0 {
                    return Err(invalid("zero size or duration audio sample"));
                }
                let range = cursor..end;
                cursor = end;
                samples.push(Sample {
                    range,
                    duration,
                    protected: 0..0,
                });
            }
            run.finish()?;
            next_offset = cursor as i128;
        }
        if samples.len() == first {
            return Err(invalid("fragment contains no audio samples"));
        }
        let added = &samples[first..];
        if reordered {
            // Explicit offsets can reorder runs, but decryption must never touch bytes twice.
            let mut by_offset: Vec<_> = added.iter().map(|sample| &sample.range).collect();
            by_offset.sort_unstable_by_key(|range| range.start);
            if by_offset.windows(2).any(|pair| pair[0].end > pair[1].start) {
                return Err(invalid("overlapping audio samples"));
            }
        }
        Ok(())
    }
}

fn sample_entry(atom: Atom<'_>) -> CoreResult<(Codec, &[u8])> {
    if &atom.kind != b"enca" {
        return Err(invalid("encrypted audio sample entry required"));
    }
    let children = atom
        .data
        .get(28..)
        .ok_or_else(|| invalid("short audio sample entry"))?;
    let info = Atom::find(children, b"sinf")?;
    if info.child(b"schm")?.data.get(4..8) != Some(b"cbcs") {
        return Err(invalid("only CBCS encrypted audio is supported"));
    }

    let mut encryption = info.child(b"schi")?.child(b"tenc")?.body();
    encryption.full_box(1)?;
    encryption.take(1)?;
    let pattern = encryption.byte()?;
    let protected = encryption.byte()?;
    let per_sample_iv = encryption.byte()?;
    if pattern & 0x0f != 0 || protected != 1 || per_sample_iv != 0 {
        return Err(invalid("unsupported audio encryption pattern or IV"));
    }
    encryption.take(16)?;
    let iv_size = encryption.byte()?;
    if iv_size != 16 {
        return Err(invalid("invalid CBCS constant IV size"));
    }
    encryption.take(usize::from(iv_size))?;
    encryption.finish()?;

    match info.child(b"frma")?.data {
        b"alac" => {
            let config = Atom::find(children, b"alac")?;
            let mut data = config.body();
            data.full_box(0)?;
            let cookie = data.take(24)?;
            data.finish()?;
            Ok((Codec::Alac, cookie))
        }
        b"mp4a" => Ok((Codec::Aac, aac_config(Atom::find(children, b"esds")?)?)),
        b"ec-3" => {
            let config = Atom::find(children, b"dec3")?.data;
            if !(5..=64).contains(&config.len()) {
                return Err(invalid("invalid E-AC-3 decoder configuration"));
            }
            Ok((Codec::Eac3, config))
        }
        _ => Err(invalid("unsupported original audio format")),
    }
}

fn aac_config(atom: Atom<'_>) -> CoreResult<&[u8]> {
    let mut data = atom.body();
    data.full_box(0)?;
    let mut es = data.descriptor(0x03)?;
    es.take(2)?;
    let flags = es.byte()?;
    es.has(flags & 0x80, |r| r.take(2))?;
    if flags & 0x40 != 0 {
        let length = usize::from(es.byte()?);
        es.take(length)?;
    }
    es.has(flags & 0x20, |r| r.take(2))?;
    let mut decoder = es.descriptor(0x04)?;
    if decoder.byte()? != 0x40 {
        return Err(invalid("unsupported MPEG-4 audio object type"));
    }
    decoder.take(12)?;
    let config = decoder.descriptor(0x05)?.0;
    if !(2..=64).contains(&config.len()) {
        return Err(invalid("invalid AAC decoder configuration"));
    }
    Ok(config)
}

fn protection(
    track: Atom<'_>,
    samples: &mut [Sample],
    protected: &mut Vec<Range<usize>>,
    range_budget: &mut usize,
) -> CoreResult<()> {
    let mut children = track.body();
    let mut box_data = None;
    let mut external_auxiliary_info = false;
    while !children.0.is_empty() {
        let atom = children.atom()?;
        let value = match &atom.kind {
            b"senc" => Some(atom.data),
            b"uuid" => atom.data.strip_prefix(&PIFF_SENC),
            b"saiz" | b"saio" => {
                external_auxiliary_info = true;
                None
            }
            b"sbgp" | b"sgpd" if atom.data.get(4..8) == Some(b"seig") => {
                return Err(invalid("encryption sample groups are unsupported"));
            }
            _ => None,
        };
        if let Some(value) = value
            && box_data.replace(value).is_some()
        {
            return Err(invalid("duplicate sample encryption box"));
        }
    }

    let mut encryption = Bytes(box_data.unwrap_or_default());
    let has_subsamples = match box_data {
        Some(_) => {
            let flags = encryption.full_box(0)?.1;
            if flags & !2 != 0 || encryption.u32()? as usize != samples.len() {
                return Err(invalid("invalid sample encryption table"));
            }
            flags & 2 != 0
        }
        None if external_auxiliary_info => return Err(invalid("missing sample encryption box")),
        // A CBCS fragment may omit a sample table when every packet uses the constant IV.
        None => false,
    };

    if !has_subsamples {
        encryption.finish()?;
        *range_budget = range_budget
            .checked_sub(samples.len())
            .ok_or_else(|| invalid("too many audio encryption ranges"))?;
        let first = protected.len();
        protected.extend(samples.iter_mut().enumerate().map(|(index, sample)| {
            let slot = first + index;
            sample.protected = slot..slot + 1;
            0..sample.range.len()
        }));
        return Ok(());
    }

    for sample in samples {
        let parts = encryption.u16()?;
        let range_count = usize::from(parts.max(1));
        *range_budget = range_budget
            .checked_sub(range_count)
            .ok_or_else(|| invalid("too many audio encryption ranges"))?;
        let first = protected.len();
        if parts == 0 {
            protected.push(0..sample.range.len());
        } else {
            let mut offset = 0;
            for _ in 0..parts {
                let start = offset + usize::from(encryption.u16()?);
                let length = encryption.u32()? as usize;
                let end = start
                    .checked_add(length)
                    .filter(|&end| end <= sample.range.len())
                    .ok_or_else(|| invalid("encryption range outside audio sample"))?;
                if length != 0 {
                    protected.push(start..end);
                }
                offset = end;
            }
        }
        sample.protected = first..protected.len();
    }
    encryption.finish()
}

fn track_sound_check(track: Atom<'_>) -> Option<f32> {
    let loudness = track.child(b"udta").ok()?.child(b"ludt").ok()?;
    sound_check_gain(loudness.child(b"tlou").ok()?.data)
}

fn sound_check_gain(data: &[u8]) -> Option<f32> {
    const TARGET_LKFS: f32 = -16.0;

    let mut input = Bytes(data);
    let version = input.full_box(1).ok()?.0;
    let sets = if version == 1 {
        input.take(1).ok()?[0] & 0x3f
    } else {
        1
    };
    for _ in 0..sets {
        let eq = if version == 1 {
            input.take(1).ok()?[0] & 0x3f
        } else {
            0
        };
        let ids = input.u16().ok()? & 0x1fff;
        let fields = input.take(5).ok()?;
        let measurements = input.take(usize::from(fields[4]) * 3).ok()?;
        if eq != 0 || ids != 0 {
            continue;
        }
        let Some(program) = measurements
            .as_chunks::<3>()
            .0
            .iter()
            .find(|measurement| measurement[0] == 1)
        else {
            continue;
        };
        let lkfs = -57.75 + 0.25 * f32::from(program[1]);
        let sample_peak = (u16::from(fields[0]) << 4) | (u16::from(fields[1]) >> 4);
        let true_peak = (u16::from(fields[1] & 0x0f) << 8) | u16::from(fields[2]);
        let peak = if true_peak == 0 {
            sample_peak
        } else {
            true_peak
        };
        let gain_db = TARGET_LKFS - lkfs;
        // Require peak headroom before boosting a track.
        let headroom_db = if peak == 0 {
            0.0
        } else {
            f32::from(peak) / 32.0 - 20.0
        };
        return Some(10.0_f32.powf(gain_db.min(headroom_db) / 20.0));
    }
    None
}

#[derive(Clone, Copy)]
struct Atom<'a> {
    kind: [u8; 4],
    data: &'a [u8],
}

impl<'a> Atom<'a> {
    fn child(self, kind: &[u8; 4]) -> CoreResult<Self> {
        Self::find(self.data, kind)
    }

    fn find(data: &'a [u8], kind: &[u8; 4]) -> CoreResult<Self> {
        Self::optional(data, kind)?.ok_or_else(|| invalid("required audio box missing"))
    }

    fn optional(data: &'a [u8], kind: &[u8; 4]) -> CoreResult<Option<Self>> {
        let mut input = Bytes(data);
        let mut found = None;
        while !input.0.is_empty() {
            let atom = input.atom()?;
            if &atom.kind == kind && found.replace(atom).is_some() {
                return Err(invalid("duplicate audio box"));
            }
        }
        Ok(found)
    }

    fn body(self) -> Bytes<'a> {
        Bytes(self.data)
    }
}

struct Bytes<'a>(&'a [u8]);

impl<'a> Bytes<'a> {
    fn take(&mut self, len: usize) -> CoreResult<&'a [u8]> {
        let (value, rest) = self
            .0
            .split_at_checked(len)
            .ok_or_else(|| invalid("truncated audio metadata"))?;
        self.0 = rest;
        Ok(value)
    }

    fn array<const N: usize>(&mut self) -> CoreResult<[u8; N]> {
        Ok(self.take(N)?.try_into().expect("exact slice length"))
    }

    fn byte(&mut self) -> CoreResult<u8> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> CoreResult<u16> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    fn u32(&mut self) -> CoreResult<u32> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    fn u64(&mut self) -> CoreResult<u64> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    fn i32(&mut self) -> CoreResult<i32> {
        Ok(i32::from_be_bytes(self.array()?))
    }

    fn has<T>(
        &mut self,
        flag: impl Into<u32>,
        read: impl FnOnce(&mut Self) -> CoreResult<T>,
    ) -> CoreResult<Option<T>> {
        (flag.into() != 0).then(|| read(self)).transpose()
    }

    fn full_box(&mut self, latest: u8) -> CoreResult<(u8, u32)> {
        let [version, high, middle, low] = self.array()?;
        if version > latest {
            return Err(invalid("unsupported audio box version"));
        }
        Ok((version, u32::from_be_bytes([0, high, middle, low])))
    }

    /// Read a box header at `offset`. Returns the bounds of the box's contents,
    /// which must end within `size`.
    fn box_header(&mut self, offset: usize, size: usize) -> CoreResult<([u8; 4], usize, usize)> {
        let length = self.u32()?;
        let kind = self.array()?;
        let (total, header) = match length {
            0 => ((size - offset) as u64, 8),
            1 => (self.u64()?, 16),
            other => (u64::from(other), 8),
        };
        if total < header {
            return Err(invalid("invalid audio box size"));
        }
        let end = usize::try_from(total)
            .ok()
            .and_then(|total| offset.checked_add(total))
            .filter(|&end| end <= size)
            .ok_or_else(|| invalid("truncated audio metadata"))?;
        Ok((kind, offset + header as usize, end))
    }

    fn atom(&mut self) -> CoreResult<Atom<'a>> {
        let data = self.0;
        let (kind, header, end) = self.box_header(0, data.len())?;
        self.0 = &data[end..];
        Ok(Atom {
            kind,
            data: &data[header..end],
        })
    }

    fn descriptor(&mut self, tag: u8) -> CoreResult<Self> {
        if self.byte()? != tag {
            return Err(invalid("missing MPEG-4 audio descriptor"));
        }
        let mut length = 0;
        for _ in 0..4 {
            let byte = self.byte()?;
            length = (length << 7) | usize::from(byte & 0x7f);
            if byte & 0x80 == 0 {
                return Ok(Self(self.take(length)?));
            }
        }
        Err(invalid("invalid MPEG-4 audio descriptor size"))
    }

    fn finish(&self) -> CoreResult<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(invalid("unexpected trailing audio box data"))
        }
    }
}

fn invalid(reason: &str) -> CoreError {
    CoreError::Playback(format!("Invalid fragmented audio: {reason}"))
}

#[cfg(test)]
mod tests {
    #[test]
    fn normalizes_program_loudness_with_peak_headroom() {
        // Version 0, baseline IDs, true peak at -2 dBFS, and program loudness.
        let mut data = [0, 0, 0, 0, 0, 0, 0, 2, 192, 0, 1, 1, 183, 0];
        let gain = sound_check_gain(&data).unwrap();
        assert!((gain - 10.0_f32.powf(-4.0 / 20.0)).abs() < 0.001);
        data[12] = 135; // -24 LKFS needs a boost, capped by the true peak.
        let gain = sound_check_gain(&data).unwrap();
        assert!((gain - 10.0_f32.powf(2.0 / 20.0)).abs() < 0.001);
        assert_eq!(sound_check_gain(&data[..13]), None);
    }

    use super::*;

    fn atom(name: &[u8; 4], data: &[u8]) -> Vec<u8> {
        [(data.len() as u32 + 8).to_be_bytes().as_slice(), name, data].concat()
    }

    fn word(value: u32) -> [u8; 4] {
        value.to_be_bytes()
    }

    fn fixture_init(codec: &[u8; 4], config_type: &[u8; 4], config: &[u8]) -> Vec<u8> {
        let tkhd = atom(b"tkhd", &[&[0; 12], word(1).as_slice()].concat());
        let mdhd = atom(b"mdhd", &[&[0; 12], word(96_000).as_slice()].concat());
        let hdlr = atom(b"hdlr", &[&[0; 8], b"soun".as_slice()].concat());
        let frma = atom(b"frma", codec);
        let schm = atom(b"schm", &[&[0; 4], b"cbcs".as_slice()].concat());
        let tenc = atom(
            b"tenc",
            &[
                [1, 0, 0, 0, 0, 0x10, 1, 0].as_slice(),
                &[0; 16],
                &[16],
                &[0; 16],
            ]
            .concat(),
        );
        let schi = atom(b"schi", &tenc);
        let sinf = atom(b"sinf", &[frma, schm, schi].concat());
        let cookie = atom(config_type, config);
        let entry = atom(b"enca", &[&[0; 28], &cookie[..], &sinf[..]].concat());
        let table = [&[0, 0, 0, 0, 0, 0, 0, 1], &entry[..]].concat();
        let minf = atom(b"minf", &atom(b"stbl", &atom(b"stsd", &table)));
        let mdia = atom(b"mdia", &[mdhd, hdlr, minf].concat());
        atom(b"moov", &atom(b"trak", &[tkhd, mdia].concat()))
    }

    fn fixture_fragment(encryption: &[u8], sizes: &[u32]) -> Vec<u8> {
        // Exercise both an explicit offset and an implicit continuation.
        let tfhd = atom(b"tfhd", &[[0, 2, 0, 0], word(1)].concat());
        let mut offset = 0;
        let with_offset = |offset| {
            let header = [[0, 0, 2, 1], word(1), word(offset)].concat();
            atom(b"trun", &[header, word(sizes[0]).to_vec()].concat())
        };
        let following_sizes = sizes[1..]
            .iter()
            .flat_map(|&size| word(size))
            .collect::<Vec<_>>();
        let continuation = atom(
            b"trun",
            &[
                &[0, 0, 2, 0],
                &word(sizes.len() as u32 - 1)[..],
                &following_sizes[..],
            ]
            .concat(),
        );
        let make_moof = |offset| {
            let fields = [
                &tfhd[..],
                &with_offset(offset),
                &continuation[..],
                encryption,
            ];
            atom(b"moof", &atom(b"traf", &fields.concat()))
        };
        offset += make_moof(offset).len() as u32 + 8;
        let mdat = atom(b"mdat", &vec![0xee; sizes.iter().sum::<u32>() as usize]);
        [atom(b"styp", b"iso6"), make_moof(offset), mdat].concat()
    }

    fn parse_samples(init: &Init, bytes: &[u8], offset: u64) -> CoreResult<FragmentSamples> {
        let mut tables = FragmentSamples::default();
        init.read_samples(bytes, offset, &mut tables)?;
        Ok(tables)
    }

    #[test]
    fn fragment_tables_can_be_reused_after_a_truncated_read() {
        let init = Init::parse(&fixture_init(b"alac", b"alac", &[0; 28])).unwrap();
        let pair = fixture_fragment(&atom(b"senc", &[word(0), word(2)].concat()), &[31, 34]);
        let one = fixture_fragment(&atom(b"senc", &[word(0), word(1)].concat()), &[17]);
        let mut tables = FragmentSamples::default();
        init.read_samples(&pair, 0, &mut tables).unwrap();
        let capacities = (tables.samples.capacity(), tables.protected.capacity());
        assert!(
            init.read_samples(&pair[..pair.len() - 1], 0, &mut tables)
                .is_err()
        );
        init.read_samples(&one, 0, &mut tables).unwrap();
        assert_eq!(tables.samples.len(), 1);
        assert_eq!(tables.protected.len(), 1);
        assert_eq!(tables.protected[0], 0..17);
        assert_eq!(
            (tables.samples.capacity(), tables.protected.capacity()),
            capacities
        );
    }

    #[test]
    fn an_arriving_segment_is_indexed_once_its_headers_are_complete() {
        let init = Init::parse(&fixture_init(b"alac", b"alac", &[0; 28])).unwrap();
        let one = fixture_fragment(&[], &[31, 34]);
        let media = one.len() - 65;
        let both = [one.clone(), one.clone()].concat();
        for (segment, ready) in [(&one, media.max(16)), (&both, one.len() + media)] {
            let whole = parse_samples(&init, segment, 0).unwrap();
            let mut tables = FragmentSamples::default();
            for len in 0..=segment.len() {
                let indexed = init
                    .read_prefix(&segment[..len], segment.len(), 0, &mut tables)
                    .unwrap();
                // The 16-byte minimum covers either size of box header.
                assert!(indexed || len < ready + 8, "{len}");
                assert!(!indexed || len >= ready - 8, "{len}");
                if indexed {
                    let ranges = |tables: &FragmentSamples| {
                        let samples = tables.samples.iter();
                        samples.map(|s| s.range.clone()).collect::<Vec<_>>()
                    };
                    assert_eq!(ranges(&tables), ranges(&whole));
                    assert_eq!(tables.protected, whole.protected);
                }
            }
        }
    }

    #[test]
    fn parses_audio_codec_configurations() {
        let alac = [0xa1; 24];
        let alac_data = [&[0; 4], &alac[..]].concat();
        let aac = [0x12, 0x10];
        let aac_data = [
            [0, 0, 0, 0, 0x03, 0x16, 0, 1, 0, 0x04, 0x11, 0x40].as_slice(),
            &[0; 12],
            &[0x05, 2],
            &aac,
        ]
        .concat();
        let ec3 = [0x20, 0x00, 0x10, 0x0f, 0x05, 0x01];
        for (kind, format, name, data, expected) in [
            (Codec::Alac, b"alac", b"alac", &alac_data[..], &alac[..]),
            (Codec::Aac, b"mp4a", b"esds", &aac_data[..], &aac[..]),
            (Codec::Eac3, b"ec-3", b"dec3", &ec3[..], &ec3[..]),
        ] {
            let bytes = fixture_init(format, name, data);
            let init = Init::parse(&bytes).unwrap();
            assert_eq!(init.codec(), kind);
            assert_eq!(init.config(), expected);
            assert_eq!(init.timescale(), 96_000);
            for len in 0..bytes.len() {
                assert!(Init::parse(&bytes[..len]).is_err(), "accepted length {len}");
            }
        }
    }

    #[test]
    fn parses_full_samples_across_runs() {
        let init = Init::parse(&fixture_init(b"alac", b"alac", &[0; 28])).unwrap();
        let senc = atom(b"senc", &[word(0), word(2)].concat());
        let segment = fixture_fragment(&senc, &[31, 34]);
        let FragmentSamples { samples, protected } =
            parse_samples(&init, &segment, 17_000).unwrap();
        assert_eq!(samples.len(), 2);
        assert_eq!(samples[0].duration, 4096);
        assert_eq!(samples[0].protected.len(), 1);
        assert_eq!(protected[samples[0].protected.start], 0..31);
        assert_eq!(samples[1].protected.len(), 1);
        assert_eq!(protected[samples[1].protected.start], 0..34);
        assert_eq!(samples[0].range.end, samples[1].range.start);
        assert_eq!(&segment[samples[0].range.clone()], &[0xee; 31]);
        assert_eq!(&segment[samples[1].range.clone()], &[0xee; 34]);
    }

    #[test]
    fn explicit_runs_may_reverse_order_but_must_not_overlap() {
        let init = Init::parse(&fixture_init(b"alac", b"alac", &[0; 28])).unwrap();
        let tfhd = atom(b"tfhd", &[[0, 2, 0, 0], word(1)].concat());
        let trun = |offset| {
            atom(
                b"trun",
                &[[0, 0, 2, 1], word(1), word(offset), word(32)].concat(),
            )
        };
        let fragment = |first, second| {
            atom(
                b"moof",
                &atom(b"traf", &[&tfhd[..], &trun(first), &trun(second)].concat()),
            )
        };
        let start = fragment(0, 0).len() as u32 + 8;
        let mdat = atom(b"mdat", &[0; 64]);
        let reversed = [fragment(start + 32, start), mdat.clone()].concat();
        let overlap = [fragment(start, start + 16), mdat].concat();
        assert!(parse_samples(&init, &reversed, 0).is_ok());
        assert!(parse_samples(&init, &overlap, 0).is_err());

        // A zero-length run can redirect the next implicit run into a
        // previous sample without adding a range of its own.
        let redirect = |offset| {
            let empty = atom(b"trun", &[[0, 0, 0, 1], word(0), word(offset)].concat());
            let following = atom(b"trun", &[[0, 0, 2, 0], word(1), word(32)].concat());
            atom(
                b"moof",
                &atom(
                    b"traf",
                    &[&tfhd[..], &trun(offset), &empty, &following].concat(),
                ),
            )
        };
        let start = redirect(0).len() as u32 + 8;
        assert!(
            parse_samples(
                &init,
                &[redirect(start), atom(b"mdat", &[0; 64])].concat(),
                0
            )
            .is_err()
        );
    }

    #[test]
    fn reads_piff_subsample_ranges() {
        let init = Init::parse(&fixture_init(b"ec-3", b"dec3", &[0; 5])).unwrap();
        let table = [
            PIFF_SENC.as_slice(),
            &word(2),
            &word(2),
            &[0, 2, 0, 2],
            &word(16),
            &[0, 1],
            &word(16),
            &[0, 1, 0, 5],
            &word(21),
        ]
        .concat();
        let segment = fixture_fragment(&atom(b"uuid", &table), &[35, 26]);
        let FragmentSamples { samples, protected } = parse_samples(&init, &segment, 0).unwrap();
        assert_eq!(samples[0].duration, 1536);
        assert_eq!(protected[samples[0].protected.clone()], [2..18, 19..35]);
        assert_eq!(samples[1].protected.len(), 1);
        assert_eq!(protected[samples[1].protected.start], 5..26);
        assert!(parse_samples(&init, &segment[..segment.len() - 1], 0).is_err());
    }

    #[test]
    fn indexes_protection_across_fragments_with_clear_subsamples() {
        let init = Init::parse(&fixture_init(b"ec-3", b"dec3", &[0; 5])).unwrap();
        let clear = atom(
            b"senc",
            &[
                word(2).as_slice(),
                &word(2),
                &[0, 1, 0, 32],
                &word(0),
                &[0, 0],
            ]
            .concat(),
        );
        let segment = [
            fixture_fragment(&clear, &[32, 64]),
            fixture_fragment(&[], &[128, 256]),
        ]
        .concat();
        let FragmentSamples { samples, protected } = parse_samples(&init, &segment, 0).unwrap();
        assert_eq!(samples.len(), 4);
        assert!(protected[samples[0].protected.clone()].is_empty());
        for (sample, end) in samples[1..].iter().zip([64, 128, 256]) {
            assert_eq!(sample.protected.len(), 1);
            assert_eq!(protected[sample.protected.start], 0..end);
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn avfoundation_description_retains_the_ec3_decoder_configuration() {
        let config = [0xa0, 0xb1, 0xc2, 0xd3, 0xe4, 0xf5];
        let init = Init::parse(&fixture_init(b"ec-3", b"dec3", &config)).unwrap();
        let bytes = init.eac3_description().unwrap();
        assert_eq!(
            u32::from_be_bytes(bytes[..4].try_into().unwrap()) as usize,
            bytes.len()
        );
        assert_eq!(&bytes[4..8], b"ec-3");
        assert_eq!(Atom::find(&bytes[36..], b"dec3").unwrap().data, config);
        assert!(Atom::find(&bytes[36..], b"sinf").is_err());
    }

    #[test]
    fn rejects_unbounded_samples_or_mismatched_encryption_metadata() {
        let init = Init::parse(&fixture_init(b"alac", b"alac", &[0; 28])).unwrap();
        let senc = atom(b"senc", &[word(0), word(3)].concat());
        let segment = fixture_fragment(&senc, &[16, 32]);
        assert!(parse_samples(&init, &segment, 0).is_err());
        let senc = atom(
            b"senc",
            &[&word(2)[..], &word(1), &[0, 1, 0, 1], &word(32)].concat(),
        );
        let segment = fixture_fragment(&senc, &[32]);
        assert!(parse_samples(&init, &segment, 0).is_err());
    }
}
