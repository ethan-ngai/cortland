#[path = "videotoolbox.rs"]
mod videotoolbox;

use super::{DecodeFailed, SampleTime, StreamConfig};
use std::collections::{BTreeMap, btree_map::Entry};
use videotoolbox::{Frame, Session};

pub(super) fn prepare() {
    // Parameter sets of a 128 × 128 baseline H.264 stream. Nothing is decoded.
    const SEQUENCE: &[u8] = &[
        0x67, 0x42, 0xc0, 0x0b, 0xd9, 0x02, 0x04, 0x6c, 0x04, 0x40, 0x00, 0x00, 0x03, 0x00, 0x40,
        0x00, 0x00, 0x0c, 0x83, 0xc5, 0x0a, 0x92,
    ];
    const PICTURE: &[u8] = &[0x68, 0xcb, 0x83, 0xcb, 0x20];
    let _ = Session::open(StreamConfig {
        codec: super::Codec::Avc,
        parameter_sets: &[SEQUENCE, PICTURE],
        nal_length: 4,
        max_dimensions: (128, 128),
        timescale: 25,
    });
}

pub(super) struct Decoder {
    session: Session,
    next_pts: Option<i64>,
    reordered: BTreeMap<i64, Frame>,
    finished: bool,
}

impl Decoder {
    pub(super) fn new(config: StreamConfig<'_>) -> Option<Self> {
        Some(Self {
            session: Session::open(config)?,
            next_pts: None,
            reordered: BTreeMap::new(),
            finished: false,
        })
    }
}

impl super::Decoder for Decoder {
    fn submit(&mut self, sample: &[u8], time: SampleTime) -> Result<(), DecodeFailed> {
        // A discontinuity or missing display frame must not retain buffers indefinitely.
        if self.finished || sample.is_empty() || self.reordered.len() >= 32 {
            return Err(DecodeFailed);
        }
        let frame = self.session.decode(sample, time).ok_or(DecodeFailed)?;
        let expected = *self.next_pts.get_or_insert(time.presentation);
        if frame.pts < expected {
            return Err(DecodeFailed);
        }
        let Entry::Vacant(slot) = self.reordered.entry(frame.pts) else {
            return Err(DecodeFailed);
        };
        slot.insert(frame);
        Ok(())
    }

    fn next_frame(&mut self) -> Result<Option<Box<dyn super::Frame>>, DecodeFailed> {
        // Synchronous decoding can still deliver B-frames out of presentation order.
        if let Some(pts) = self.next_pts
            && let Some(frame) = self.reordered.remove(&pts)
        {
            self.next_pts = Some(pts.checked_add(frame.ticks).ok_or(DecodeFailed)?);
            return Ok(Some(Box::new(frame)));
        }
        if self.finished && !self.reordered.is_empty() {
            return Err(DecodeFailed);
        }
        Ok(None)
    }

    fn finish(&mut self) -> Result<(), DecodeFailed> {
        self.finished = true;
        Ok(())
    }
}
