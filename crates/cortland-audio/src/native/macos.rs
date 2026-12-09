//! AVFoundation output, confined to the same worker thread as Core Audio output.

use std::ptr::NonNull;

use cortland_core::{CoreError, CoreResult};

unsafe extern "C" {
    fn cortland_spatial_open(description: *const u8, size: usize, gain: f32) -> *mut libc::c_void;
    fn cortland_spatial_enqueue(
        handle: *mut libc::c_void,
        bytes: *const u8,
        size: u32,
        frames: u32,
        rate: i32,
        pts: i64,
        trim_start: u32,
        trim_end: u32,
    ) -> i32;
    fn cortland_spatial_position(handle: *mut libc::c_void, rate: i32) -> i64;
    fn cortland_spatial_rate(handle: *mut libc::c_void, rate: f32, position: i64, timescale: i32);
    fn cortland_spatial_route() -> bool;
    fn cortland_spatial_volume(handle: *mut libc::c_void, gain: f32);
    fn cortland_spatial_reset(handle: *mut libc::c_void, gain: f32);
    fn cortland_spatial_error(handle: *mut libc::c_void) -> i64;
    fn cortland_spatial_close(handle: *mut libc::c_void);
}

pub(crate) struct SpatialPacket {
    pub(crate) bytes: Vec<u8>,
    pub(crate) frames: u32,
    pub(crate) trim_start: u32,
    pub(crate) trim_end: u32,
}

pub(super) struct SpatialOutput {
    handle: NonNull<libc::c_void>,
    description: Vec<u8>,
    rate: i32,
    enqueued: i64,
    track_origin: i64,
    playing: bool,
}

impl SpatialOutput {
    pub(super) fn sample_rate(&self) -> u32 {
        self.rate as u32
    }

    pub(super) fn refill_target(&self) -> usize {
        // AVFoundation needs about 500 ms of EC-3 preroll on the tested AirPods route.
        (self.sample_rate() as usize / 2).max(1)
    }

    pub(super) fn open(description: &[u8], sample_rate: u32, volume: u8) -> CoreResult<Self> {
        let rate = i32::try_from(sample_rate).map_err(|_| error("invalid sample rate"))?;
        // SAFETY: The bridge copies the description during this call and returns
        // an owned handle, or null on failure.
        let handle =
            unsafe { cortland_spatial_open(description.as_ptr(), description.len(), gain(volume)) };
        Ok(Self {
            handle: NonNull::new(handle).ok_or_else(|| error("unsupported EC-3 format"))?,
            description: description.to_vec(),
            rate,
            enqueued: 0,
            track_origin: 0,
            playing: false,
        })
    }

    pub(super) fn matches(&self, description: &[u8], sample_rate: u32) -> bool {
        self.check_error().is_ok()
            && self.rate as u32 == sample_rate
            && self.description == description
    }

    pub(super) fn reset(&mut self, volume: u8) {
        if !self.playing && self.queued_frames() == 0 {
            // Continue the renderer clock across a drained track without flushing its decoder.
            self.track_origin = self.enqueued;
            self.set_gain(gain(volume));
            return;
        }
        self.playing = false;
        self.enqueued = 0;
        self.track_origin = 0;
        // SAFETY: The handle is exclusively owned until Drop on this worker.
        unsafe { cortland_spatial_reset(self.handle.as_ptr(), gain(volume)) };
    }

    pub(super) fn push(&mut self, packet: SpatialPacket) -> CoreResult<()> {
        let size = u32::try_from(packet.bytes.len()).map_err(|_| error("oversize EC-3 packet"))?;
        let frames = packet
            .frames
            .checked_sub(packet.trim_start)
            .and_then(|frames| frames.checked_sub(packet.trim_end))
            .filter(|&frames| frames > 0)
            .ok_or_else(|| error("invalid EC-3 packet trim"))?;
        let underrun = self.playing && self.queued_frames() == 0;
        if underrun {
            self.set_rate(0., self.enqueued);
        }
        // SAFETY: The handle is exclusively owned and the packet bytes are copied
        // synchronously. The call borrows both for its duration.
        let status = unsafe {
            cortland_spatial_enqueue(
                self.handle.as_ptr(),
                packet.bytes.as_ptr(),
                size,
                packet.frames,
                self.rate,
                self.enqueued - i64::from(packet.trim_start),
                packet.trim_start,
                packet.trim_end,
            )
        };
        if status != 0 {
            return Err(error(&format!("could not submit EC-3 packet ({status})")));
        }
        self.enqueued += i64::from(frames);
        if underrun {
            self.set_rate(1., -1);
        }
        self.check_error()
    }

    fn clock_frames(&self) -> i64 {
        // SAFETY: The handle is valid until Drop on this worker.
        let played = unsafe { cortland_spatial_position(self.handle.as_ptr(), self.rate) };
        played.clamp(self.track_origin, self.enqueued)
    }

    pub(super) fn played_frames(&self) -> u64 {
        (self.clock_frames() - self.track_origin) as u64
    }

    pub(super) fn queued_frames(&self) -> usize {
        (self.enqueued - self.clock_frames()) as usize
    }

    pub(super) fn pause(&mut self) -> CoreResult<()> {
        let position = if self.playing && self.queued_frames() == 0 {
            // Keep the next packet on the clock after an underrun.
            self.enqueued
        } else {
            -1
        };
        self.playing = false;
        self.set_rate(0., position);
        self.check_error()
    }

    pub(super) fn resume(&mut self) -> CoreResult<()> {
        self.check_error()?;
        self.playing = true;
        let rate = if self.queued_frames() == 0 { 0. } else { 1. };
        self.set_rate(rate, -1);
        Ok(())
    }

    fn set_rate(&self, speed: f32, position: i64) {
        // SAFETY: The handle is valid and the bridge does not take ownership.
        unsafe { cortland_spatial_rate(self.handle.as_ptr(), speed, position, self.rate) };
    }

    pub(super) fn set_gain(&self, gain: f32) {
        // SAFETY: The handle is valid and the bridge does not take ownership.
        unsafe { cortland_spatial_volume(self.handle.as_ptr(), gain) };
    }

    pub(super) fn check_error(&self) -> CoreResult<()> {
        // SAFETY: The handle is valid and the call returns only a numeric status.
        let status = unsafe { cortland_spatial_error(self.handle.as_ptr()) };
        if status != 0 {
            return Err(error(&format!("Apple audio renderer failed ({status})")));
        }
        Ok(())
    }
}

impl Drop for SpatialOutput {
    fn drop(&mut self) {
        // SAFETY: The bridge gave us one retained handle and this releases it once.
        unsafe { cortland_spatial_close(self.handle.as_ptr()) };
    }
}

fn gain(volume: u8) -> f32 {
    f32::from(volume.min(100)) / 100.
}

fn error(message: &str) -> CoreError {
    CoreError::Playback(format!("System Spatial Audio: {message}"))
}

pub(super) fn spatial_route() -> bool {
    // SAFETY: The bridge queries the current output without retaining Rust data.
    unsafe { cortland_spatial_route() }
}
