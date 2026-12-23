//! AVFoundation output, confined to the same worker thread as Core Audio output.

use std::{
    sync::{Mutex, OnceLock},
    time::{Duration, Instant},
};

use cortland_core::{CoreError, CoreResult};

const SPATIAL_ROUTE_CACHE_TTL: Duration = Duration::from_secs(1);

use cortland_platform::spatial as backend;

pub(crate) struct SpatialPacket {
    pub(crate) bytes: Vec<u8>,
    pub(crate) frames: u32,
    pub(crate) trim_start: u32,
    pub(crate) trim_end: u32,
}

pub(super) struct SpatialOutput {
    renderer: backend::Renderer,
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

    pub(super) fn start_reserve(&self) -> usize {
        // AVFoundation needs about 500 ms of EC-3 preroll on the tested AirPods route.
        crate::streaming::spatial_start_frames(self.sample_rate())
    }

    pub(super) fn refill_target(&self) -> usize {
        // Keep ~2.5 s buffered ahead of the clock so Bluetooth/Spatial Audio pipelines
        // and transient network jitter never starve the internal AudioQueue.
        (self.sample_rate() as usize * 5 / 2).max(1)
    }

    pub(super) fn ready_for_more(&self) -> bool {
        self.renderer.ready()
    }

    pub(super) fn open(description: &[u8], sample_rate: u32, volume: u8) -> CoreResult<Self> {
        let rate = i32::try_from(sample_rate).map_err(|_| error("invalid sample rate"))?;
        let renderer = backend::Renderer::open(description, rate, gain(volume))
            .ok_or_else(|| error("unsupported EC-3 format"))?;
        if !renderer.decodes_joc() {
            return Err(error("JOC unavailable for this sample description"));
        }
        Ok(Self {
            renderer,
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
        self.renderer.reset(gain(volume));
    }

    pub(super) fn push(&mut self, packet: SpatialPacket) -> CoreResult<bool> {
        let frames = packet
            .frames
            .checked_sub(packet.trim_start)
            .and_then(|frames| frames.checked_sub(packet.trim_end))
            .filter(|&frames| frames > 0)
            .ok_or_else(|| error("invalid EC-3 packet trim"))?;
        let underrun = self.playing && self.queued_frames() == 0;
        if underrun {
            self.playing = false;
            self.renderer.set_rate(0., Some(self.enqueued));
        }
        self.renderer
            .enqueue(
                &packet.bytes,
                packet.frames,
                self.enqueued - i64::from(packet.trim_start),
                packet.trim_start,
                packet.trim_end,
            )
            .map_err(|status| error(&format!("could not submit EC-3 packet ({status})")))?;
        self.enqueued += i64::from(frames);
        self.check_error()?;
        Ok(underrun)
    }

    fn clock_frames(&self) -> i64 {
        self.renderer
            .position()
            .clamp(self.track_origin, self.enqueued)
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
            Some(self.enqueued)
        } else {
            None
        };
        self.playing = false;
        self.renderer.set_rate(0., position);
        self.check_error()
    }

    pub(super) fn resume(&mut self) -> CoreResult<()> {
        self.check_error()?;
        self.playing = true;
        let rate = if self.queued_frames() == 0 { 0. } else { 1. };
        self.renderer.set_rate(rate, None);
        Ok(())
    }

    pub(super) fn set_gain(&self, gain: f32) {
        self.renderer.set_gain(gain);
    }

    pub(super) fn check_progress(&self) -> CoreResult<()> {
        self.check_error()?;
        if self.renderer.queue_was_flushed() {
            return Err(error("renderer discarded queued audio"));
        }
        if self.playing && !self.renderer.advancing(self.enqueued) {
            return Err(error("renderer clock stopped with queued audio"));
        }
        Ok(())
    }

    pub(super) fn check_error(&self) -> CoreResult<()> {
        if let Some(status) = self.renderer.failure() {
            return Err(error(&format!("Apple audio renderer failed ({status})")));
        }
        Ok(())
    }
}

fn gain(volume: u8) -> f32 {
    f32::from(volume.min(100)) / 100.
}

fn error(message: &str) -> CoreError {
    CoreError::Playback(format!("System Spatial Audio: {message}"))
}

pub(super) fn spatial_route() -> bool {
    static CACHE: OnceLock<Mutex<Option<(Instant, bool)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(None));
    if let Ok(guard) = cache.lock()
        && let Some((sampled_at, spatial)) = *guard
        && sampled_at.elapsed() < SPATIAL_ROUTE_CACHE_TTL
    {
        return spatial;
    }
    let spatial = backend::spatial_route();
    if let Ok(mut guard) = cache.lock() {
        *guard = Some((Instant::now(), spatial));
    }
    spatial
}

pub(crate) fn set_thread_qos(interactive: bool) {
    backend::set_thread_qos(interactive);
}
