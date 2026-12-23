//! Compatibility path for the existing spatial audio bundle.
use std::ptr::NonNull;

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
    fn cortland_spatial_ready(handle: *mut libc::c_void) -> bool;
    fn cortland_set_thread_qos(interactive: bool);
    fn cortland_spatial_position(handle: *mut libc::c_void, rate: i32) -> i64;
    fn cortland_spatial_rate(handle: *mut libc::c_void, rate: f32, position: i64, timescale: i32);
    fn cortland_spatial_route() -> bool;
    fn cortland_spatial_volume(handle: *mut libc::c_void, gain: f32);
    fn cortland_spatial_reset(handle: *mut libc::c_void, gain: f32);
    fn cortland_spatial_error(handle: *mut libc::c_void) -> i64;
    fn cortland_spatial_close(handle: *mut libc::c_void);
}

pub(super) struct Renderer {
    handle: NonNull<libc::c_void>,
    rate: i32,
}

impl Renderer {
    pub(super) fn open(description: &[u8], rate: i32, gain: f32) -> Option<Self> {
        // SAFETY: The bridge copies the description and returns one owned handle.
        let raw = unsafe { cortland_spatial_open(description.as_ptr(), description.len(), gain) };
        Some(Self {
            handle: NonNull::new(raw)?,
            rate,
        })
    }

    pub(super) fn enqueue(
        &self,
        bytes: &[u8],
        frames: u32,
        pts: i64,
        start: u32,
        end: u32,
    ) -> Result<(), i32> {
        let size = bytes.len().try_into().map_err(|_| -1)?;
        // SAFETY: The bridge synchronously copies the packet from the live slice.
        let status = unsafe {
            cortland_spatial_enqueue(
                self.handle.as_ptr(),
                bytes.as_ptr(),
                size,
                frames,
                self.rate,
                pts,
                start,
                end,
            )
        };
        if status == 0 { Ok(()) } else { Err(status) }
    }

    pub(super) fn reset(&self, gain: f32) {
        // SAFETY: This worker owns the renderer until Drop.
        unsafe { cortland_spatial_reset(self.handle.as_ptr(), gain) };
    }

    pub(super) fn position(&self) -> i64 {
        // SAFETY: The clock belongs to the live renderer.
        unsafe { cortland_spatial_position(self.handle.as_ptr(), self.rate) }
    }

    pub(super) fn set_rate(&self, speed: f32, position: Option<i64>) {
        // SAFETY: The handle is live. A negative location preserves clock position.
        unsafe {
            cortland_spatial_rate(
                self.handle.as_ptr(),
                speed,
                position.unwrap_or(-1),
                self.rate,
            )
        };
    }

    pub(super) fn set_gain(&self, gain: f32) {
        // SAFETY: The handle is live on this worker.
        unsafe { cortland_spatial_volume(self.handle.as_ptr(), gain) };
    }

    pub(super) fn failure(&self) -> Option<i64> {
        // SAFETY: The handle is live and the call returns a numeric status.
        let status = unsafe { cortland_spatial_error(self.handle.as_ptr()) };
        (status != 0).then_some(status)
    }
    pub(super) fn ready(&self) -> bool {
        // SAFETY: The handle is live on this worker.
        unsafe { cortland_spatial_ready(self.handle.as_ptr()) }
    }
}

impl Drop for Renderer {
    fn drop(&mut self) {
        // SAFETY: The handle transfers a single owned reference at creation.
        unsafe { cortland_spatial_close(self.handle.as_ptr()) };
    }
}

pub(super) fn spatial_route() -> bool {
    // SAFETY: The bridge queries the current output without retaining Rust data.
    unsafe { cortland_spatial_route() }
}
pub(super) fn set_thread_qos(interactive: bool) {
    // SAFETY: The call only affects the current worker.
    unsafe { cortland_set_thread_qos(interactive) }
}
