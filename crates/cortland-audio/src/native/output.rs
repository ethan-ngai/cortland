mod exclusive;
use super::{AudioRenderer, REFILL_INTERVAL, StreamFormat, Wake, WorkerWake};
use crate::streaming::StreamOutput;
use cortland_core::OutputDspSettings;
use cortland_core::{AudioQuality, CoreError, CoreResult};
use cpal::{
    Device, FromSample, I24, SampleFormat, SampleRate, SizedSample, Stream, StreamConfig,
    SupportedStreamConfig,
    traits::{DeviceTrait, HostTrait, StreamTrait},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

const PCM_REFILL_RESERVE: Duration = Duration::from_millis(500);
// A quick resume reuses the running device. Longer pauses stop it, so the
// callback, the audio server and the system's idle-sleep block all end.
const PARK_DELAY: Duration = Duration::from_secs(5);
const MAX_ADAPTIVE_CALLBACK: Duration = Duration::from_millis(20);
// Resume short polling before two callback bursts can empty the tail.
const PCM_DRAIN_RESERVE: Duration = MAX_ADAPTIVE_CALLBACK
    .saturating_mul(2)
    .saturating_add(REFILL_INTERVAL);

fn pcm_start_frames(sample_rate: u32) -> usize {
    (sample_rate as usize / 20).max(1)
}

fn pcm_refill_frames(sample_rate: u32) -> usize {
    (sample_rate as usize).max(1)
}

pub(super) enum Output {
    Pcm(PcmOutput),
    #[cfg(target_os = "macos")]
    System(super::macos::SpatialOutput),
}

impl Output {
    pub(super) fn stats(&self) -> Option<super::OutputStats> {
        match self {
            Self::Pcm(out) => Some(super::OutputStats {
                queued_frames: out.queued_frames(),
                capacity_frames: out.queue.slots - 1,
                underruns: out.queue.underruns.load(Ordering::Relaxed),
            }),
            #[cfg(target_os = "macos")]
            Self::System(_) => None,
        }
    }

    pub(super) fn set_draining(&self, draining: bool) {
        match self {
            Self::Pcm(out) => out.queue.draining.store(draining, Ordering::Release),
            #[cfg(target_os = "macos")]
            Self::System(_) => {}
        }
    }

    pub(super) fn open_stream(
        format: StreamFormat,
        output: StreamOutput,
        volume: u8,
        wake: &WorkerWake,
        settings: &OutputDspSettings,
    ) -> CoreResult<Self> {
        match output {
            StreamOutput::Pcm => PcmOutput::open(format, volume, wake, settings).map(Self::Pcm),
            #[cfg(target_os = "macos")]
            StreamOutput::Apple(description) => {
                super::macos::SpatialOutput::open(&description, format.sample_rate, volume)
                    .map(Self::System)
            }
            #[cfg(target_os = "windows")]
            StreamOutput::Windows => PcmOutput::open_windows(format, volume, wake).map(Self::Pcm),
        }
    }

    pub(super) fn configure_dsp(&mut self, settings: &cortland_core::OutputDspSettings) {
        match self {
            Self::Pcm(output) if output.queue.channels == 2 => {
                output.dsp.configure(output.rate, settings)
            }
            _ => {}
        }
    }

    pub(super) fn push(&mut self, samples: &mut [f32]) -> CoreResult<()> {
        match self {
            Self::Pcm(output) => {
                output.dsp.process(samples);
                output.push(samples)
            }
            #[cfg(target_os = "macos")]
            Self::System(_) => Err(CoreError::Playback("PCM sent to the EC-3 renderer".into())),
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn push_spatial(&mut self, packet: super::macos::SpatialPacket) -> CoreResult<bool> {
        match self {
            Self::System(output) => output.push(packet),
            Self::Pcm(_) => Err(CoreError::Playback("EC-3 sent to the PCM renderer".into())),
        }
    }

    pub(super) fn queued_frames(&self) -> usize {
        match self {
            Self::Pcm(output) => output.queued_frames(),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.queued_frames(),
        }
    }

    pub(super) fn matches_route(&self, format: StreamFormat, settings: &OutputDspSettings) -> bool {
        match self {
            Self::Pcm(pcm) => pcm.matches_route(format, settings),
            #[cfg(target_os = "macos")]
            Self::System(_) => false,
        }
    }

    pub(super) fn supports_adaptive_refill(&self) -> bool {
        match self {
            Self::Pcm(output) => match output._stream {
                PcmStream::Cpal { .. } | PcmStream::Exclusive { .. } => true,
                #[cfg(test)]
                PcmStream::Test => true,
                #[cfg(target_os = "windows")]
                PcmStream::Windows { .. } => false,
            },
            #[cfg(target_os = "macos")]
            Self::System(_) => false,
        }
    }

    pub(super) fn refill_interval(&self, draining: bool) -> Duration {
        match self {
            Self::Pcm(output) if self.supports_adaptive_refill() => pcm_refill_interval(
                output.rate,
                output.queued_frames(),
                output.queue.max_callback_frames.load(Ordering::Relaxed),
                draining,
            ),
            #[cfg(target_os = "macos")]
            Self::System(output) => {
                pcm_refill_interval(output.sample_rate(), output.queued_frames(), 1024, draining)
            }
            _ => REFILL_INTERVAL,
        }
    }

    pub(super) fn sample_rate(&self) -> u32 {
        match self {
            Self::Pcm(output) => output.rate,
            #[cfg(target_os = "macos")]
            Self::System(output) => output.sample_rate(),
        }
    }

    pub(super) fn start_reserve(&self) -> usize {
        match self {
            Self::Pcm(output) => pcm_start_frames(output.rate),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.start_reserve(),
        }
    }

    pub(super) fn refill_target(&self) -> usize {
        match self {
            Self::Pcm(output) => pcm_refill_frames(output.rate),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.refill_target(),
        }
    }

    pub(super) fn ready_for_more(&self) -> bool {
        match self {
            Self::Pcm(_) => true,
            #[cfg(target_os = "macos")]
            Self::System(output) => output.ready_for_more(),
        }
    }

    pub(super) fn into_reusable_pcm(self) -> Option<PcmOutput> {
        match self {
            Self::Pcm(mut output) if output.is_reusable() => {
                let _ = output.pause();
                Some(output)
            }
            _ => None,
        }
    }

    #[cfg(target_os = "macos")]
    pub(super) fn into_reusable_spatial(self) -> Option<super::macos::SpatialOutput> {
        match self {
            Self::System(mut output) if output.check_progress().is_ok() => {
                let _ = output.pause();
                Some(output)
            }
            _ => None,
        }
    }

    pub(super) fn played_frames(&self) -> u64 {
        match self {
            Self::Pcm(output) => output.played_frames(),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.played_frames(),
        }
    }

    // Subtract only already rendered frames. A callback racing this atomic
    // update can advance the counter without losing any newly rendered frames.
    pub(super) fn rebase_pcm(&self, frames: u64) {
        match self {
            Self::Pcm(output) => {
                output.queue.played.fetch_sub(frames, Ordering::AcqRel);
            }
            #[cfg(target_os = "macos")]
            Self::System(_) => unreachable!("only PCM can join tracks"),
        }
    }

    pub(super) fn pause(&mut self) -> CoreResult<()> {
        match self {
            Self::Pcm(output) => output.pause(),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.pause(),
        }
    }

    pub(super) fn resume(&mut self) -> CoreResult<()> {
        match self {
            Self::Pcm(output) => output.resume(),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.resume(),
        }
    }

    /// Stops a device that has been paused for a while. Returns the time left
    /// until it can stop, or `None` when there is nothing to stop.
    pub(super) fn park(&mut self) -> Option<Duration> {
        match self {
            Self::Pcm(output) => output.park(),
            #[cfg(target_os = "macos")]
            Self::System(_) => None,
        }
    }

    /// Restarts a parked device. Playback state changes first, because the
    /// device can take a while to start.
    pub(super) fn unpark(&mut self) -> CoreResult<()> {
        match self {
            Self::Pcm(output) => output.unpark(),
            #[cfg(target_os = "macos")]
            Self::System(_) => Ok(()),
        }
    }

    pub(super) fn set_gain(&self, gain: f32) {
        match self {
            Self::Pcm(output) => output.set_gain(gain),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.set_gain(gain),
        }
    }

    pub(super) fn polls_for_errors(&self) -> bool {
        match self {
            Self::Pcm(_) => false,
            #[cfg(target_os = "macos")]
            Self::System(_) => true,
        }
    }

    pub(super) fn check_error(&self) -> CoreResult<()> {
        match self {
            Self::Pcm(output) => output.check_error(),
            #[cfg(target_os = "macos")]
            Self::System(output) => output.check_progress(),
        }
    }

    fn backend(&self) -> AudioRenderer {
        match self {
            #[cfg(target_os = "macos")]
            Self::System(_) => AudioRenderer::AvFoundation,
            Self::Pcm(output) => match output._stream {
                #[cfg(target_os = "windows")]
                PcmStream::Windows { .. } => AudioRenderer::WindowsSpatial,
                PcmStream::Exclusive { .. } => AudioRenderer::ExclusivePcm,
                PcmStream::Cpal { .. } => AudioRenderer::SharedPcm,
                #[cfg(test)]
                PcmStream::Test => AudioRenderer::SharedPcm,
            },
        }
    }

    pub(super) fn renderer(&self, format: StreamFormat) -> AudioRenderer {
        match (self.backend(), format.quality) {
            (AudioRenderer::SharedPcm, Some(AudioQuality::DolbyAtmos)) => {
                AudioRenderer::OpenJocBinaural
            }
            (backend, _) => backend,
        }
    }

    #[cfg(any(target_os = "macos", target_os = "windows"))]
    pub(super) fn is_spatial(&self) -> bool {
        matches!(
            self.backend(),
            AudioRenderer::AvFoundation | AudioRenderer::WindowsSpatial
        )
    }

    #[cfg(test)]
    pub(super) fn render_pcm(&self, samples: &mut [f32]) {
        let output = match self {
            Self::Pcm(output) => output,
            #[cfg(target_os = "macos")]
            Self::System(_) => panic!("PCM fixture requires PCM output"),
        };
        output.queue.render(samples, output.queue.channels);
    }
}

pub(super) struct PcmOutput {
    _stream: PcmStream,
    queue: Arc<PcmQueue>,
    rate: u32,
    source_rate: u32,
    dsp: super::dsp::StereoDsp,
    idle: Idle,
}

/// Whether a paused device still runs its callback.
enum Idle {
    Playing,
    PausedAt(Instant),
    Parked,
}

impl Idle {
    fn pause(&mut self, now: Instant) {
        if matches!(self, Self::Playing) {
            *self = Self::PausedAt(now);
        }
    }

    fn remaining(&self, now: Instant) -> Option<Duration> {
        match self {
            Self::PausedAt(since) => Some(PARK_DELAY.saturating_sub(now.duration_since(*since))),
            Self::Playing | Self::Parked => None,
        }
    }
}

enum PcmStream {
    Exclusive {
        route: String,
        device: Option<Box<exclusive::Device>>,
    },
    #[cfg(test)]
    Test,
    Cpal {
        _handle: Stream,
        route: Option<String>,
    },
    #[cfg(target_os = "windows")]
    Windows {
        _handle: super::windows::SpatialStream,
    },
}

// CPAL on this toolchain exposes display names. Never pick an arbitrary
// endpoint when two connected devices have the same name.
fn distinct_routes<T>(
    entries: impl Iterator<Item = (String, T)>,
) -> std::collections::BTreeMap<String, T> {
    let mut routes = std::collections::BTreeMap::new();
    for (name, device) in entries {
        if !name.trim().is_empty() {
            routes
                .entry(name)
                .and_modify(|slot| *slot = None)
                .or_insert(Some(device));
        }
    }
    routes
        .into_iter()
        .filter_map(|(name, device)| Some((name, device?)))
        .collect()
}

fn named_outputs() -> std::collections::BTreeMap<String, Device> {
    distinct_routes(
        cpal::default_host()
            .output_devices()
            .into_iter()
            .flatten()
            .filter_map(|device| Some((device.name().ok()?, device))),
    )
}

pub(super) fn output_device_names() -> Vec<String> {
    named_outputs().into_keys().collect()
}

impl PcmOutput {
    fn open(
        format: StreamFormat,
        volume: u8,
        wake: &WorkerWake,
        settings: &OutputDspSettings,
    ) -> CoreResult<Self> {
        let route = settings.output_device.as_deref();
        if exclusive::requested(settings, format.channels.into(), format.quality) {
            let route = route
                .filter(|name| !name.trim().is_empty())
                .ok_or_else(|| {
                    CoreError::Playback("Choose an output device for exclusive playback.".into())
                })?;
            return Ok(Self {
                _stream: PcmStream::Exclusive {
                    route: route.to_owned(),
                    device: None,
                },
                queue: Arc::new(PcmQueue::new(format, volume, wake.clone())?),
                rate: format.sample_rate,
                source_rate: format.sample_rate,
                dsp: Default::default(),
                idle: Idle::PausedAt(Instant::now()),
            });
        }
        let device = match route {
            None => cpal::default_host()
                .default_output_device()
                .ok_or(CoreError::Unavailable("An audio output device"))?,
            Some(name) => named_outputs().remove(name).ok_or(CoreError::Playback(
                "Selected device unavailable. Choose another output in Settings.".into(),
            ))?,
        };
        let rate = SampleRate(format.sample_rate);
        let default = device.default_output_config().ok();
        let default_rate = default
            .as_ref()
            .map_or(rate, SupportedStreamConfig::sample_rate);
        let mut candidates: Vec<_> = device
            .supported_output_configs()
            .into_iter()
            .flatten()
            .flat_map(|config| {
                let fallback = SampleRate(
                    default_rate
                        .0
                        .clamp(config.min_sample_rate().0, config.max_sample_rate().0),
                );
                [
                    config.try_with_sample_rate(rate),
                    config.try_with_sample_rate(fallback),
                ]
            })
            .flatten()
            .chain(default)
            .filter(|config| {
                channel_rank(format.channels, config.channels()).is_some()
                    && (format.quality != Some(AudioQuality::DolbyAtmos) || config.channels() >= 2)
            })
            .collect();
        candidates.sort_by_key(|config| output_rank(format, default_rate, config));
        candidates.dedup();
        let mut error = CoreError::Playback(format!(
            "The selected audio device has no compatible output for {} source channels",
            format.channels,
        ));
        for selected in candidates {
            match Self::open_config(&device, selected, route, format, volume, wake) {
                Ok(output) => return Ok(output),
                Err(failure) => error = failure,
            }
        }
        Err(error)
    }

    fn open_config(
        device: &Device,
        selected: SupportedStreamConfig,
        route: Option<&str>,
        format: StreamFormat,
        volume: u8,
        wake: &WorkerWake,
    ) -> CoreResult<Self> {
        let rate = selected.sample_rate().0;
        let queue = Arc::new(PcmQueue::new(
            StreamFormat {
                sample_rate: rate,
                ..format
            },
            volume,
            wake.clone(),
        )?);
        let stream = start_stream(device, selected, &queue)?;
        Ok(Self {
            _stream: PcmStream::Cpal {
                _handle: stream,
                route: route.map(str::to_owned),
            },
            queue,
            rate,
            source_rate: format.sample_rate,
            dsp: Default::default(),
            idle: Idle::PausedAt(Instant::now()),
        })
    }

    #[cfg(target_os = "windows")]
    fn open_windows(format: StreamFormat, volume: u8, wake: &WorkerWake) -> CoreResult<Self> {
        if usize::from(format.channels) != super::atmos::SPATIAL_BED_CHANNELS.len() {
            return Err(CoreError::Playback(
                "Windows Spatial Sound requires a 7.1.4 mix".into(),
            ));
        }
        let queue = Arc::new(PcmQueue::new(format, volume, wake.clone())?);
        let stream = super::windows::SpatialStream::open(format.sample_rate, queue.clone())?;
        Ok(Self {
            _stream: PcmStream::Windows { _handle: stream },
            queue,
            rate: format.sample_rate,
            source_rate: format.sample_rate,
            dsp: Default::default(),
            idle: Idle::PausedAt(Instant::now()),
        })
    }

    pub(super) fn is_reusable(&self) -> bool {
        matches!(self._stream, PcmStream::Cpal { .. }) && self.check_error().is_ok()
    }

    fn matches_route(&self, format: StreamFormat, settings: &OutputDspSettings) -> bool {
        let requested = settings.output_device.as_deref();
        let exclusive = exclusive::requested(settings, format.channels.into(), format.quality);
        match &self._stream {
            PcmStream::Exclusive { route, .. } => exclusive && Some(route.as_str()) == requested,
            PcmStream::Cpal { route, .. } => !exclusive && route.as_deref() == requested,
            #[cfg(test)]
            PcmStream::Test => requested.is_none(),
            #[cfg(target_os = "windows")]
            PcmStream::Windows { .. } => false,
        }
    }

    pub(super) fn matches_format(
        &self,
        format: StreamFormat,
        settings: &OutputDspSettings,
    ) -> bool {
        self.matches_route(format, settings)
            && self.is_reusable()
            && self.source_rate == format.sample_rate
            && self.queue.channels == usize::from(format.channels)
    }

    pub(super) fn reset(&mut self, volume: u8) {
        self.dsp.reset();
        self.queue.reset(volume);
        self.idle.pause(Instant::now());
    }

    pub(super) fn queued_frames(&self) -> usize {
        let read = self.queue.read.load(Ordering::Acquire);
        let write = self.queue.write.load(Ordering::Relaxed);
        self.queue.distance(read, write)
    }

    pub(super) fn played_frames(&self) -> u64 {
        self.queue.played.load(Ordering::Acquire)
    }

    pub(super) fn push(&mut self, interleaved: &[f32]) -> CoreResult<()> {
        self.queue.push(interleaved)
    }

    pub(super) fn pause(&mut self) -> CoreResult<()> {
        self.queue.paused.store(true, Ordering::Release);
        self.idle.pause(Instant::now());
        if let PcmStream::Exclusive { device, .. } = &mut self._stream {
            *device = None;
        }
        self.check_error()
    }

    pub(super) fn resume(&mut self) -> CoreResult<()> {
        self.check_error()?;
        if let PcmStream::Exclusive { route, device } = &mut self._stream
            && device.is_none()
        {
            *device = Some(Box::new(exclusive::Device::open(
                route,
                self.rate,
                &self.queue,
            )?));
        }
        // A parked device keeps its state until the worker restarts it.
        if !matches!(self.idle, Idle::Parked) {
            self.idle = Idle::Playing;
        }
        self.queue.paused.store(false, Ordering::Release);
        Ok(())
    }

    pub(super) fn park(&mut self) -> Option<Duration> {
        // Other backends either cannot stop reliably or release on pause.
        let PcmStream::Cpal {
            _handle: stream, ..
        } = &self._stream
        else {
            return None;
        };
        if !cfg!(target_os = "macos") {
            return None;
        }
        let remaining = self.idle.remaining(Instant::now())?;
        if !remaining.is_zero() {
            return Some(remaining);
        }
        // The callback is already silent, so a device that refuses to stop
        // can keep running without being asked again.
        self.idle = Idle::Parked;
        let _ = stream.pause();
        None
    }

    pub(super) fn unpark(&mut self) -> CoreResult<()> {
        if matches!(self.idle, Idle::Parked) {
            if let PcmStream::Cpal {
                _handle: stream, ..
            } = &self._stream
            {
                stream.play().map_err(|error| {
                    CoreError::Playback(format!("Couldn't restart audio output: {error}"))
                })?;
            }
            self.idle = Idle::Playing;
        }
        Ok(())
    }

    pub(super) fn set_gain(&self, gain: f32) {
        self.queue.gain.store(gain.to_bits(), Ordering::Relaxed);
    }

    pub(super) fn check_error(&self) -> CoreResult<()> {
        if self.queue.failed.load(Ordering::Acquire) {
            return Err(CoreError::Playback("The audio output stream failed".into()));
        }
        Ok(())
    }
}

#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct OutputRank {
    downmixes: bool,
    resamples: bool,
    channels: Option<(u8, u16)>,
    nondefault_rate: bool,
    rate_delta: u32,
    non_float32: bool,
    narrow_samples: bool,
}

fn output_rank(
    source: StreamFormat,
    default_rate: SampleRate,
    config: &SupportedStreamConfig,
) -> OutputRank {
    OutputRank {
        // Resampling preserves the stereo image when only mono supports the source rate.
        downmixes: config.channels() < source.channels,
        resamples: config.sample_rate().0 != source.sample_rate,
        channels: channel_rank(source.channels, config.channels()),
        nondefault_rate: config.sample_rate() != default_rate,
        rate_delta: config.sample_rate().0.abs_diff(source.sample_rate),
        non_float32: config.sample_format() != SampleFormat::F32,
        narrow_samples: config.sample_format().sample_size() < 3,
    }
}

fn pcm_refill_interval(
    sample_rate: u32,
    queued_frames: usize,
    max_callback_frames: usize,
    draining: bool,
) -> Duration {
    let rate = f64::from(sample_rate);
    // Stay on the short interval for unknown callback sizes and large device bursts.
    if max_callback_frames == 0
        || max_callback_frames as f64 > rate * MAX_ADAPTIVE_CALLBACK.as_secs_f64()
    {
        return REFILL_INTERVAL;
    }
    let reserve = if draining {
        PCM_DRAIN_RESERVE
    } else {
        PCM_REFILL_RESERVE
    };
    Duration::from_secs_f64(queued_frames as f64 / rate)
        .saturating_sub(reserve)
        .max(REFILL_INTERVAL)
}

fn channel_rank(source: u16, output: u16) -> Option<(u8, u16)> {
    match (source, output) {
        (0, _) | (_, 0) => None,
        (source, output) if source == output => Some((0, output)),
        (1 | 2, 2..) => Some((1, output)),
        (2, 1) => Some((2, output)),
        _ => None,
    }
}

pub(super) struct PcmQueue {
    samples: Box<[AtomicU32]>,
    channels: usize,
    slots: usize,
    read: AtomicUsize,
    write: AtomicUsize,
    played: AtomicU64,
    underruns: AtomicU64,
    draining: AtomicBool,
    max_callback_frames: AtomicUsize,
    gain: AtomicU32,
    paused: AtomicBool,
    in_render: AtomicBool,
    failed: AtomicBool,
    wake: WorkerWake,
}

impl PcmQueue {
    fn new(format: StreamFormat, volume: u8, wake: WorkerWake) -> CoreResult<Self> {
        let channels = usize::from(format.channels);
        let slots = pcm_refill_frames(format.sample_rate) + 1;
        let samples = slots.checked_mul(channels).ok_or_else(|| {
            CoreError::Playback("The PCM format exceeds audio buffer limits".into())
        })?;
        Ok(Self {
            samples: (0..samples).map(|_| AtomicU32::new(0)).collect(),
            channels,
            slots,
            read: AtomicUsize::new(0),
            write: AtomicUsize::new(0),
            played: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            draining: AtomicBool::new(false),
            max_callback_frames: AtomicUsize::new(0),
            gain: AtomicU32::new((f32::from(volume.min(100)) / 100.0).to_bits()),
            paused: AtomicBool::new(true),
            in_render: AtomicBool::new(false),
            failed: AtomicBool::new(false),
            wake,
        })
    }

    fn reset(&self, volume: u8) {
        self.paused.store(true, Ordering::SeqCst);
        while self.in_render.load(Ordering::SeqCst) {
            std::hint::spin_loop();
        }
        self.read.store(0, Ordering::Relaxed);
        self.write.store(0, Ordering::Relaxed);
        self.played.store(0, Ordering::Release);
        self.underruns.store(0, Ordering::Relaxed);
        self.draining.store(false, Ordering::Release);
        self.gain.store(
            (f32::from(volume.min(100)) / 100.0).to_bits(),
            Ordering::Relaxed,
        );
    }

    fn frame(&self, index: usize) -> &[AtomicU32] {
        let start = index * self.channels;
        &self.samples[start..start + self.channels]
    }

    fn push(&self, interleaved: &[f32]) -> CoreResult<()> {
        if !interleaved.len().is_multiple_of(self.channels) {
            return Err(CoreError::Playback("Incomplete PCM frame".into()));
        }
        let read = self.read.load(Ordering::Acquire);
        let write = self.write.load(Ordering::Relaxed);
        let free = self.slots - 1 - self.distance(read, write);
        let frames = interleaved.len() / self.channels;
        if frames > free {
            return Err(CoreError::Playback(
                "The audio output buffer is full".into(),
            ));
        }
        let (first, second) = self.sample_spans(write, interleaved.len());
        let (first_input, second_input) = interleaved.split_at(first.len());
        for (slots, input) in [(first, first_input), (second, second_input)] {
            for (slot, sample) in slots.iter().zip(input) {
                slot.store(sample.to_bits(), Ordering::Relaxed);
            }
        }
        self.write
            .store((write + frames) % self.slots, Ordering::Release);
        Ok(())
    }

    // Keep wrap handling outside the per-sample loops.
    fn sample_spans(&self, frame: usize, len: usize) -> (&[AtomicU32], &[AtomicU32]) {
        let start = frame * self.channels;
        let first = len.min(self.samples.len() - start);
        (
            &self.samples[start..start + first],
            &self.samples[..len - first],
        )
    }

    fn distance(&self, read: usize, write: usize) -> usize {
        if write >= read {
            write - read
        } else {
            self.slots - read + write
        }
    }

    pub(super) fn report_failure(&self) {
        if !self.failed.swap(true, Ordering::AcqRel) {
            self.wake.send(Wake::OutputFailed);
        }
    }

    pub(super) fn render<T: SizedSample + FromSample<f32>>(
        &self,
        output: &mut [T],
        channels: usize,
    ) {
        let silence = T::from_sample(0.0);
        self.in_render.store(true, Ordering::SeqCst);
        // Gate consumption in the callback because some devices cannot pause their stream.
        if self.paused.load(Ordering::SeqCst) {
            self.in_render.store(false, Ordering::Release);
            output.fill(silence);
            return;
        }

        // Each side publishes its index only after finishing with the corresponding samples.
        let read = self.read.load(Ordering::Relaxed);
        let write = self.write.load(Ordering::Acquire);
        let gain = f32::from_bits(self.gain.load(Ordering::Relaxed));
        let requested = output.len() / channels;
        if requested > self.max_callback_frames.load(Ordering::Relaxed) {
            self.max_callback_frames
                .fetch_max(requested, Ordering::Relaxed);
        }
        let frames = self.distance(read, write).min(requested);
        let (audible, underrun) = output.split_at_mut(frames * channels);
        if gain == 0.0 {
            // A muted output still consumes frames and advances the playhead.
            audible.fill(silence);
        } else if channels == self.channels {
            let (first, second) = self.sample_spans(read, audible.len());
            let (first_output, second_output) = audible.split_at_mut(first.len());
            for (input, output) in [(first, first_output), (second, second_output)] {
                for (source, destination) in input.iter().zip(output) {
                    let sample = f32::from_bits(source.load(Ordering::Relaxed));
                    *destination = device_sample(sample * gain);
                }
            }
        } else {
            let mut index = read;
            for destination in audible.chunks_exact_mut(channels) {
                let source = self.frame(index);
                let sample = |index: usize| f32::from_bits(source[index].load(Ordering::Relaxed));
                if channels == 1 && self.channels == 2 {
                    destination[0] = device_sample((sample(0) + sample(1)) * 0.5 * gain);
                } else {
                    for (index, channel) in destination.iter_mut().enumerate() {
                        *channel = if self.channels == 1 && index < 2 {
                            device_sample(sample(0) * gain)
                        } else if index < self.channels {
                            device_sample(sample(index) * gain)
                        } else {
                            silence
                        };
                    }
                }
                index += 1;
                if index == self.slots {
                    index = 0;
                }
            }
        }
        if frames == 0 && requested > 0 && !self.draining.load(Ordering::Acquire) {
            self.underruns.fetch_add(1, Ordering::Relaxed);
        }
        underrun.fill(silence);
        self.played.fetch_add(frames as u64, Ordering::Release);
        self.read
            .store((read + frames) % self.slots, Ordering::Release);
        self.in_render.store(false, Ordering::Release);
    }
}

fn device_sample<T: SizedSample + FromSample<f32>>(sample: f32) -> T {
    // Integer PCM has one fewer positive code than negative codes.
    let max = if T::FORMAT.is_float() {
        1.0
    } else {
        1.0 - f32::EPSILON / 2.0
    };
    T::from_sample(if sample.is_nan() {
        0.0
    } else {
        sample.clamp(-1.0, max)
    })
}

fn start_stream(
    device: &Device,
    selected: SupportedStreamConfig,
    queue: &Arc<PcmQueue>,
) -> CoreResult<Stream> {
    let config = selected.config();
    let stream = match selected.sample_format() {
        SampleFormat::F32 => build_stream::<f32>(device, &config, queue),
        SampleFormat::F64 => build_stream::<f64>(device, &config, queue),
        SampleFormat::I8 => build_stream::<i8>(device, &config, queue),
        SampleFormat::I16 => build_stream::<i16>(device, &config, queue),
        SampleFormat::I24 => build_stream::<I24>(device, &config, queue),
        SampleFormat::I32 => build_stream::<i32>(device, &config, queue),
        SampleFormat::I64 => build_stream::<i64>(device, &config, queue),
        SampleFormat::U8 => build_stream::<u8>(device, &config, queue),
        SampleFormat::U16 => build_stream::<u16>(device, &config, queue),
        SampleFormat::U32 => build_stream::<u32>(device, &config, queue),
        SampleFormat::U64 => build_stream::<u64>(device, &config, queue),
        other => {
            return Err(CoreError::Playback(format!(
                "Unsupported audio output format: {other}"
            )));
        }
    }?;
    stream
        .play()
        .map_err(|error| CoreError::Playback(format!("Couldn't start audio output: {error}")))?;
    Ok(stream)
}

fn build_stream<T: SizedSample + FromSample<f32>>(
    device: &Device,
    config: &StreamConfig,
    queue: &Arc<PcmQueue>,
) -> CoreResult<Stream> {
    let channels = usize::from(config.channels);
    let render = queue.clone();
    let report = queue.clone();
    device
        .build_output_stream(
            config,
            move |output: &mut [T], _| render.render(output, channels),
            move |_| report.report_failure(),
            None,
        )
        .map_err(|error| CoreError::Playback(format!("Couldn't open audio output: {error}")))
}

#[cfg(test)]
pub(super) fn output_with_played_frames(format: StreamFormat, played_frames: u64) -> Output {
    let queue = PcmQueue::new(format, 0, WorkerWake::default()).unwrap();
    queue.played.store(played_frames, Ordering::Relaxed);
    Output::Pcm(PcmOutput {
        _stream: PcmStream::Test,
        queue: Arc::new(queue),
        rate: format.sample_rate,
        source_rate: format.sample_rate,
        dsp: Default::default(),
        idle: Idle::PausedAt(Instant::now()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn named_audio_routes_exclude_ambiguous_and_blank_endpoints() {
        let routes = distinct_routes(
            ["DAC", "", "DAC", "DAC", "Headphones", " "]
                .into_iter()
                .enumerate()
                .map(|(index, name)| (name.to_owned(), index)),
        );
        assert_eq!(
            routes.into_iter().collect::<Vec<_>>(),
            [("Headphones".to_owned(), 4)]
        );
    }

    #[test]
    fn floating_output_preserves_positive_full_scale() {
        assert_eq!(device_sample::<f32>(1.0), 1.0);
        assert_eq!(device_sample::<f64>(1.5), 1.0);
        assert_eq!(device_sample::<i16>(1.0), i16::MAX);
    }

    #[test]
    fn stereo_resampling_is_preferred_over_exact_rate_mono() {
        let source = StreamFormat {
            channels: 2,
            sample_rate: 44_100,
            duration: Duration::ZERO,
            quality: None,
        };
        let default = SampleRate(48_000);
        let config = |channels, rate| {
            SupportedStreamConfig::new(
                channels,
                SampleRate(rate),
                cpal::SupportedBufferSize::Unknown,
                SampleFormat::F32,
            )
        };
        let rank = |config| output_rank(source, default, &config);
        assert!(rank(config(2, 44_100)) < rank(config(2, 48_000)));
        assert!(rank(config(2, 48_000)) < rank(config(1, 44_100)));
    }

    #[test]
    fn a_paused_device_parks_once_after_the_delay() {
        let start = Instant::now();
        let mut idle = Idle::Playing;
        assert_eq!(idle.remaining(start), None);
        idle.pause(start);
        // Pausing again must not postpone the stop.
        idle.pause(start + Duration::from_secs(4));
        assert_eq!(
            idle.remaining(start + Duration::from_secs(4)),
            Some(Duration::from_secs(1))
        );
        assert_eq!(idle.remaining(start + PARK_DELAY), Some(Duration::ZERO));
        idle = Idle::Parked;
        idle.pause(start + PARK_DELAY);
        assert_eq!(idle.remaining(start + PARK_DELAY * 2), None);
    }

    #[test]
    fn pcm_drain_wait_polls_at_the_tail() {
        assert_eq!(
            pcm_refill_interval(48_000, 12_000, 512, true),
            Duration::from_millis(200)
        );
        assert_eq!(
            pcm_refill_interval(48_000, 2_400, 512, true),
            REFILL_INTERVAL
        );
        assert_eq!(
            pcm_refill_interval(48_000, 12_000, 961, true),
            REFILL_INTERVAL
        );
    }

    #[test]
    fn pcm_refill_wait_keeps_reserve_and_respects_callback_size() {
        assert_eq!(
            pcm_refill_interval(48_000, 12_000, 0, false),
            REFILL_INTERVAL
        );
        assert_eq!(
            pcm_refill_interval(48_000, 12_000, 961, false),
            REFILL_INTERVAL
        );
        assert_eq!(pcm_refill_interval(48_000, 0, 512, false), REFILL_INTERVAL);
        assert_eq!(
            pcm_refill_interval(48_000, 24_960, 512, false),
            Duration::from_millis(20)
        );
        assert_eq!(
            pcm_refill_interval(48_000, 48_000, 512, false),
            Duration::from_millis(500)
        );
        assert_eq!(
            pcm_refill_interval(96_000, 49_920, 1_024, false),
            Duration::from_millis(20)
        );
    }

    #[test]
    fn unity_gain_same_channel_output_preserves_signed_24_bit_samples() {
        let format = StreamFormat {
            channels: 2,
            sample_rate: 48_000,
            duration: std::time::Duration::ZERO,
            quality: None,
        };
        let queue = PcmQueue::new(format, 100, WorkerWake::default()).unwrap();
        let input = [-8_388_608, 8_388_607, -1, 1, 5_321_793, -2_114_011];
        for (slot, sample) in queue.samples.iter().zip(input) {
            slot.store((sample as f32 / 8_388_608.0).to_bits(), Ordering::Relaxed);
        }
        queue.write.store(input.len() / 2, Ordering::Release);
        queue.paused.store(false, Ordering::Release);
        let mut output = [I24::new_unchecked(0); 6];
        queue.render(&mut output, 2);
        assert_eq!(output.map(I24::inner), input);
    }

    #[test]
    fn muted_output_advances_playhead_and_unmutes_at_the_next_frame() {
        let format = StreamFormat {
            channels: 2,
            sample_rate: 48_000,
            duration: Duration::ZERO,
            quality: None,
        };
        let queue = PcmQueue::new(format, 0, WorkerWake::default()).unwrap();
        queue.paused.store(false, Ordering::Release);
        queue.push(&[-0.5, 0.5, -0.25, 0.25]).unwrap();

        let mut output = [1.; 2];
        queue.render(&mut output, 2);
        assert_eq!(output, [0.; 2]);
        assert_eq!(queue.played.load(Ordering::Acquire), 1);

        queue.gain.store(1.0_f32.to_bits(), Ordering::Relaxed);
        queue.render(&mut output, 2);
        assert_eq!(output, [-0.25, 0.25]);
        assert_eq!(queue.played.load(Ordering::Acquire), 2);
    }

    #[test]
    fn output_failure_wakes_worker_once_without_holding_the_channel_open() {
        let (send, receive) = std::sync::mpsc::channel();
        let send = Arc::new(send);
        let queue = PcmQueue::new(
            StreamFormat {
                channels: 2,
                sample_rate: 48_000,
                duration: std::time::Duration::ZERO,
                quality: None,
            },
            100,
            WorkerWake(Arc::downgrade(&send)),
        )
        .unwrap();

        queue.report_failure();
        queue.report_failure();
        assert!(queue.failed.load(Ordering::Acquire));
        assert!(matches!(receive.try_recv(), Ok(Wake::OutputFailed)));
        assert!(matches!(
            receive.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Empty)
        ));
        drop(send);
        assert!(matches!(
            receive.try_recv(),
            Err(std::sync::mpsc::TryRecvError::Disconnected)
        ));
    }

    #[test]
    fn wrapped_pcm_frames_keep_order_and_silence_the_underrun() {
        let queue = PcmQueue::new(
            StreamFormat {
                channels: 2,
                sample_rate: 4,
                duration: std::time::Duration::ZERO,
                quality: None,
            },
            100,
            WorkerWake::default(),
        )
        .unwrap();
        queue.paused.store(false, Ordering::Release);
        queue.push(&[0.5; 8]).unwrap();
        let mut initial = [0.0; 8];
        queue.render(&mut initial, 2);
        assert_eq!(initial, [0.5; 8]);

        queue.push(&[-0.5, 0.25, 0.125, -0.25]).unwrap();
        let mut output = [1.0; 6];
        queue.render(&mut output, 2);
        assert_eq!(output, [-0.5, 0.25, 0.125, -0.25, 0.0, 0.0]);
        assert_eq!(queue.played.load(Ordering::Acquire), 6);
        assert_eq!(queue.max_callback_frames.load(Ordering::Relaxed), 4);
        assert_eq!(queue.underruns.load(Ordering::Relaxed), 0);
        queue.render(&mut output, 2);
        assert_eq!(queue.underruns.load(Ordering::Relaxed), 1);
        queue.draining.store(true, Ordering::Release);
        queue.render(&mut output, 2);
        assert_eq!(queue.underruns.load(Ordering::Relaxed), 1);
        queue.reset(100);
        queue.render(&mut output, 2);
        assert_eq!(queue.underruns.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn pcm_queue_reset_clears_buffered_and_played_frames() {
        let queue = PcmQueue::new(
            StreamFormat {
                channels: 2,
                sample_rate: 4,
                duration: std::time::Duration::ZERO,
                quality: None,
            },
            100,
            WorkerWake::default(),
        )
        .unwrap();
        queue.paused.store(false, Ordering::Release);
        queue.push(&[0.5; 6]).unwrap();
        let mut out = [0.0; 4];
        queue.render(&mut out, 2);
        assert_eq!(queue.played.load(Ordering::Acquire), 2);

        queue.reset(50);
        assert!(queue.paused.load(Ordering::Acquire));
        assert_eq!(queue.played.load(Ordering::Acquire), 0);
        assert_eq!(queue.read.load(Ordering::Acquire), 0);
        assert_eq!(queue.write.load(Ordering::Acquire), 0);

        queue.push(&[0.8, -0.8]).unwrap();
        queue.paused.store(false, Ordering::Release);
        let mut reused = [0.0_f32; 2];
        queue.render(&mut reused, 2);
        assert!((reused[0] - 0.4).abs() < 1e-5);
        assert!((reused[1] + 0.4).abs() < 1e-5);
        assert_eq!(queue.played.load(Ordering::Acquire), 1);
    }
}
