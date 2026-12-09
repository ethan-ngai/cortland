#![allow(unsafe_code)]

use super::{DecodeFailed, SampleTime, StreamConfig};
use std::{collections::BTreeMap, ffi::c_void, mem::MaybeUninit, ptr::NonNull, time::Duration};

#[repr(C)]
struct Output {
    pixels: NonNull<c_void>,
    pts: i64,
    duration: i64,
}

unsafe extern "C" {
    fn cortland_hevc_open(
        parameters: *const *const u8,
        sizes: *const usize,
        count: usize,
        nal_length: u8,
        timescale: i32,
        max_long: u32,
        max_short: u32,
    ) -> *mut c_void;
    fn cortland_hevc_close(decoder: NonNull<c_void>);
    fn cortland_hevc_submit(
        decoder: NonNull<c_void>,
        bytes: *const u8,
        length: usize,
        dts: i64,
        pts: i64,
        duration: u32,
        output: *mut Output,
    ) -> bool;
    fn cortland_hevc_copy(pixels: NonNull<c_void>, target: *mut u8, length: usize) -> bool;
    fn CVPixelBufferGetWidth(pixels: NonNull<c_void>) -> usize;
    fn CVPixelBufferGetHeight(pixels: NonNull<c_void>) -> usize;
    fn CVPixelBufferRelease(pixels: NonNull<c_void>);
}

pub(super) struct Decoder {
    handle: NonNull<c_void>,
    timescale: u32,
    next_pts: Option<i64>,
    reordered: BTreeMap<i64, (Frame, i64)>,
    finished: bool,
}

// SAFETY: The sole Rust owner accesses the session via &mut and the callback finishes within submit.
unsafe impl Send for Decoder {}

impl Decoder {
    pub(super) fn new(config: StreamConfig<'_>) -> Option<Self> {
        if config.timescale <= 0
            || !matches!(config.nal_length, 1 | 2 | 4)
            || config.parameter_sets.len() < 3
        {
            return None;
        }
        let parameters: Vec<_> = config
            .parameter_sets
            .iter()
            .map(|set| set.as_ptr())
            .collect();
        let sizes: Vec<_> = config.parameter_sets.iter().map(|set| set.len()).collect();
        // SAFETY: Both arrays and parameter sets remain valid through format creation.
        let handle = unsafe {
            cortland_hevc_open(
                parameters.as_ptr(),
                sizes.as_ptr(),
                parameters.len(),
                config.nal_length,
                config.timescale,
                config.max_dimensions.0,
                config.max_dimensions.1,
            )
        };
        Some(Self {
            handle: NonNull::new(handle)?,
            timescale: config.timescale as u32,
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
        let mut output = MaybeUninit::uninit();
        // SAFETY: The live session copies the bytes and completes its callback before returning.
        if !unsafe {
            cortland_hevc_submit(
                self.handle,
                sample.as_ptr(),
                sample.len(),
                time.decode,
                time.presentation,
                time.duration,
                output.as_mut_ptr(),
            )
        } {
            return Err(DecodeFailed);
        }

        // SAFETY: A successful submit initializes the output with a retained pixel buffer.
        let output = unsafe { output.assume_init() };
        let frame = Frame {
            pixels: output.pixels,
            duration: Duration::from_secs_f64(
                output.duration.max(0) as f64 / f64::from(self.timescale),
            ),
        };
        let expected = *self.next_pts.get_or_insert(time.presentation);
        if output.duration <= 0
            || output.pts < expected
            || self
                .reordered
                .insert(output.pts, (frame, output.duration))
                .is_some()
        {
            return Err(DecodeFailed);
        }
        Ok(())
    }

    fn next_frame(&mut self) -> Result<Option<Box<dyn super::Frame>>, DecodeFailed> {
        // VideoToolbox can return B-frames in decode order. Wait for each presentation timestamp.
        if let Some(pts) = self.next_pts
            && let Some((frame, duration)) = self.reordered.remove(&pts)
        {
            self.next_pts = Some(pts.checked_add(duration).ok_or(DecodeFailed)?);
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

impl Drop for Decoder {
    fn drop(&mut self) {
        // SAFETY: This uniquely owned session is invalidated before releasing its callback context.
        unsafe { cortland_hevc_close(self.handle) }
    }
}

struct Frame {
    pixels: NonNull<c_void>,
    duration: Duration,
}

// SAFETY: The retained CVPixelBuffer is read-only here and can be accessed across threads.
unsafe impl Send for Frame {}

impl super::Frame for Frame {
    fn dimensions(&self) -> (u32, u32) {
        // SAFETY: The frame owns a retained CVPixelBuffer for the duration of the calls.
        unsafe {
            (
                CVPixelBufferGetWidth(self.pixels) as u32,
                CVPixelBufferGetHeight(self.pixels) as u32,
            )
        }
    }

    fn duration(&self) -> Duration {
        self.duration
    }

    fn write_bgra(&self, pixels: &mut [u8]) -> Result<(), DecodeFailed> {
        // SAFETY: The bridge locks the pixel buffer and checks its size against the target slice.
        unsafe { cortland_hevc_copy(self.pixels, pixels.as_mut_ptr(), pixels.len()) }
            .then_some(())
            .ok_or(DecodeFailed)
    }
}

impl Drop for Frame {
    fn drop(&mut self) {
        // SAFETY: A successful pop transferred exactly one reference to the pixel buffer.
        unsafe { CVPixelBufferRelease(self.pixels) }
    }
}
