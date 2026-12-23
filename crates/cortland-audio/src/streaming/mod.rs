mod broadcast;
mod decoder;
mod fragment;
mod lookahead;
mod source;

use std::{
    collections::{HashMap, VecDeque},
    sync::{
        Arc, Condvar, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, SyncSender, TryRecvError},
    },
    thread,
    time::Duration,
};

use cortland_core::{
    AtmosMode, AtmosRenderer, AudioQuality, CoreError, CoreResult, PlaybackPreference,
    PlaybackSettings, TokenProvider,
};
use openjoc_api::OpenJocSession;

use crate::native::{StreamFormat, WorkerWake, atmos::binaural_session};
pub(crate) use broadcast::open_broadcast;
#[cfg(profile_tokens)]
use cortland_native::ProfileTokens;
pub use cortland_native::cloud::CloudLibrary;
use cortland_native::cloud::refresh_signed_urls;
#[cfg(legacy_account)]
pub use cortland_native::{AuthStage, ProfileStatus, SignIn, check_profile, sign_in};
#[cfg(legacy_account)]
use cortland_native::{PlaybackRuntime, Runtime, StreamLicense};
use decoder::PacketDecoder;
use fragment::{Codec, FragmentSamples, Init, Sample};
use lookahead::SegmentLookahead;
use source::{
    MasterPlaylist, Rendition, RenditionChoice, StreamPlaylist, StreamSource, read_for_playback,
};
#[cfg(legacy_account)]
use std::path::PathBuf;

// Warm the software renderer's overlap and headphone filters before exposing PCM.
const ATMOS_PREROLL: Duration = Duration::from_millis(256);
const MAX_CACHED_SEGMENTS: usize = 48;
const MAX_CACHED_SEGMENT_BYTES: usize = 12 * 1024 * 1024;
const MAX_TRACK_SEGMENT_CACHE_BYTES: usize = 24 * 1024 * 1024;
const MAX_PREFETCHED_TRACKS: usize = 10;
const MAX_CONCURRENT_PREFETCHES: usize = 3;
const PACKET_CHANNEL_CAPACITY: usize = 72;

// A typical 48 kHz EC-3 packet carries 32 ms of audio. Keep the initial
// bursts small until at least 500 ms has been emitted, accounting for trims.
#[cfg(target_os = "macos")]
pub(crate) fn spatial_start_frames(rate: u32) -> usize {
    (rate as usize / 2).max(1)
}

#[derive(Clone)]
struct PrefetchedTrack {
    id: String,
    master: Arc<MasterPlaylist>,
    media: Arc<PreparedStream>,
}

type PrefetchFlight = Arc<(Mutex<Option<Option<PrefetchedTrack>>>, Condvar)>;

// A skip may reuse a nearly finished download, but cannot wait through
// multiple background HTTP timeouts. The foreground reuses any cached stages.
fn join_prefetch(flight: &PrefetchFlight, cancelled: &AtomicBool) -> Option<PrefetchedTrack> {
    let (slot, cvar) = &**flight;
    let (result, _) = cvar
        .wait_timeout_while(slot.lock().ok()?, Duration::from_millis(25), |slot| {
            slot.is_none() && !cancelled.load(Ordering::Relaxed)
        })
        .ok()?;
    result.clone().flatten()
}

#[derive(Default)]
struct PrefetchCache {
    entries: VecDeque<PrefetchedTrack>,
    in_flight: HashMap<String, PrefetchFlight>,
}
struct BinauralPreparation {
    result: Receiver<CoreResult<OpenJocSession>>,
    cancelled: Arc<AtomicBool>,
}

impl Drop for BinauralPreparation {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

struct BinauralWarmup {
    enabled: bool,
    pending: Option<BinauralPreparation>,
}

impl BinauralWarmup {
    fn set_enabled(&mut self, enabled: bool) {
        self.enabled = enabled;
        if !enabled {
            self.pending = None;
        }
    }
}

// Only profile startup installs a catalog backend. Uploads never construct
// or retain a helper, including when preparing the next track.
trait CatalogPlayback: Send + Sync {
    fn independent(&self) -> Arc<dyn CatalogPlayback>;
    fn prewarm(&self, on_auth_required: Box<dyn FnOnce(CoreError) + Send>);
    fn license(&self) -> &Mutex<dyn SampleLicense>;
}

// A track owns its license across segment boundaries. The provider owns
// authorization and the worker never receives a helper handle.
trait SampleLicense: Send {
    fn rebind(&mut self, cancelled: Arc<AtomicBool>);
    fn open_key(&mut self, cancelled: &Arc<AtomicBool>, id: &str, key: &str) -> CoreResult<()>;
    fn decrypt_batch(
        &mut self,
        bytes: &mut [u8],
        regions: &[std::ops::Range<usize>],
    ) -> CoreResult<()>;
}

struct CatalogRequest<'a> {
    config: &'a StreamConfig,
    id: &'a str,
    selection: Selection,
    position: Duration,
    handoff: bool,
    cached: Option<Arc<PreparedStream>>,
    track: &'a TrackMedia,
    prepared: &'a OnceLock<Arc<PreparedStream>>,
}

struct CatalogSession<'a> {
    config: &'a StreamConfig,
    license: &'a Mutex<dyn SampleLicense>,
}

#[cfg(legacy_account)]
struct LicensedRuntime {
    config: Runtime,
    worker: Arc<Mutex<PlaybackRuntime>>,
    license: Mutex<LegacyLicense>,
}

#[cfg(legacy_account)]
struct LegacyLicense {
    worker: Arc<Mutex<PlaybackRuntime>>,
    stream: StreamLicense,
}

#[cfg(legacy_account)]
impl SampleLicense for LegacyLicense {
    fn rebind(&mut self, cancelled: Arc<AtomicBool>) {
        self.stream.rebind(cancelled);
    }

    fn open_key(&mut self, cancelled: &Arc<AtomicBool>, id: &str, key: &str) -> CoreResult<()> {
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| failure("Apple Music runtime worker failed"))?;
        self.stream.open_key(&mut worker, cancelled, id, key)
    }

    fn decrypt_batch(
        &mut self,
        bytes: &mut [u8],
        regions: &[std::ops::Range<usize>],
    ) -> CoreResult<()> {
        self.stream.decrypt_batch(bytes, regions)
    }
}

#[cfg(legacy_account)]
impl LicensedRuntime {
    fn new(config: Runtime) -> Self {
        let worker = Arc::new(Mutex::new(PlaybackRuntime::new(config.clone())));
        Self::with_worker(config, worker)
    }

    fn with_worker(config: Runtime, worker: Arc<Mutex<PlaybackRuntime>>) -> Self {
        let license = Mutex::new(LegacyLicense {
            worker: worker.clone(),
            stream: StreamLicense::default(),
        });
        Self {
            config,
            worker,
            license,
        }
    }
}

#[cfg(legacy_account)]
impl CatalogPlayback for LicensedRuntime {
    fn independent(&self) -> Arc<dyn CatalogPlayback> {
        Arc::new(Self::new(self.config.clone()))
    }

    fn prewarm(&self, on_auth_required: Box<dyn FnOnce(CoreError) + Send>) {
        if let Ok(mut runtime) = self.worker.lock() {
            runtime.prewarm(on_auth_required);
        }
    }

    fn license(&self) -> &Mutex<dyn SampleLicense> {
        &self.license
    }
}

impl dyn CatalogPlayback + '_ {
    fn play(&self, producer: &mut Producer, request: CatalogRequest<'_>) -> CoreResult<()> {
        let CatalogRequest {
            config,
            id,
            selection,
            position,
            handoff,
            cached,
            track,
            prepared,
        } = request;
        let session = CatalogSession {
            config,
            license: self.license(),
        };
        let (media, start) =
            producer.prepare(&session, id, selection, position, handoff, cached, track)?;
        let _ = prepared.set(media.clone());
        let start = if handoff {
            producer.stage_custom_decoder(config, selection, &media)?;
            let position = producer.await_handoff()?;
            media.fetch_start(config, position, Some(start), &producer.cancelled)?
        } else {
            start
        };
        producer.run(&session, &media.song_id, selection, &media, start)
    }
}

#[derive(Clone)]
pub struct StreamConfig {
    source: Arc<StreamSource>,
    lookahead: Arc<SegmentLookahead>,
    licensed: Option<Arc<dyn CatalogPlayback>>,
    prefetch: Arc<Mutex<PrefetchCache>>,
    binaural_pool: Arc<Mutex<Option<OpenJocSession>>>,
    tokens: Arc<dyn TokenProvider>,
    system_spatial: bool,
    binaural: Arc<Mutex<BinauralWarmup>>,
    spare_binaural: bool,
}

#[cfg(legacy_account)]
impl StreamConfig {
    pub fn new(
        helper: PathBuf,
        runtime: PathBuf,
        profile: PathBuf,
        storefront: Option<String>,
    ) -> CoreResult<Self> {
        let system_spatial = match std::env::var("CORTLAND_ATMOS_OUTPUT").as_deref() {
            Err(std::env::VarError::NotPresent) | Ok("binaural") => false,
            Ok("system") if cfg!(any(target_os = "macos", target_os = "windows")) => true,
            Ok("system") => {
                return Err(CoreError::Unavailable(
                    "System spatial audio on this platform",
                ));
            }
            _ => return Err(failure("CORTLAND_ATMOS_OUTPUT must be binaural or system")),
        };
        Self::from_profile(helper, runtime, profile, storefront, system_spatial)
    }

    pub fn for_desktop(
        helper: PathBuf,
        runtime: PathBuf,
        profile: PathBuf,
        storefront: Option<String>,
    ) -> CoreResult<Self> {
        Self::from_profile(helper, runtime, profile, storefront, false)
    }

    fn from_profile(
        helper: PathBuf,
        runtime: PathBuf,
        profile: PathBuf,
        storefront: Option<String>,
        system_spatial: bool,
    ) -> CoreResult<Self> {
        let runtime = Runtime::new(helper, runtime, profile)?;
        let tokens: Arc<dyn TokenProvider> = Arc::new(ProfileTokens::load(runtime.profile())?);
        Ok(Self::with_tokens(
            tokens,
            storefront,
            system_spatial,
            Some(Arc::new(LicensedRuntime::new(runtime))),
        ))
    }
}

impl StreamConfig {
    /// Stream personal uploads from an existing subscriber session without
    /// installing or launching a licensed playback runtime.
    pub fn uploads(tokens: Arc<dyn TokenProvider>) -> Self {
        Self::with_tokens(tokens, None, false, None)
    }

    #[cfg(profile_tokens)]
    pub fn uploads_from_profile(profile: &std::path::Path) -> CoreResult<Self> {
        Ok(Self::uploads(Arc::new(ProfileTokens::load(profile)?)))
    }

    /// A configured provider can attempt playback. Subscription, quality
    /// and track availability are checked separately for each request.
    pub fn has_catalog_provider(&self) -> bool {
        self.licensed.is_some()
    }

    fn licensed(&self) -> CoreResult<&dyn CatalogPlayback> {
        self.licensed
            .as_deref()
            .ok_or(CoreError::Unavailable("Licensed catalog playback"))
    }

    fn with_tokens(
        tokens: Arc<dyn TokenProvider>,
        storefront: Option<String>,
        system_spatial: bool,
        runtime: Option<Arc<dyn CatalogPlayback>>,
    ) -> Self {
        let binaural_enabled = runtime.is_some() && !system_spatial;
        Self {
            source: Arc::new(StreamSource::new(tokens.clone(), storefront)),
            lookahead: Arc::default(),
            licensed: runtime,
            prefetch: Arc::default(),
            binaural_pool: Arc::default(),
            tokens,
            system_spatial,
            binaural: Arc::new(Mutex::new(BinauralWarmup {
                enabled: binaural_enabled,
                pending: None,
            })),
            spare_binaural: !matches!(
                std::env::var("CORTLAND_BINAURAL_SPARE").as_deref(),
                Ok("off")
            ),
        }
    }

    pub fn cloud_library(&self) -> Arc<CloudLibrary> {
        self.source.cloud.clone()
    }

    pub fn tokens(&self) -> Arc<dyn TokenProvider> {
        self.tokens.clone()
    }

    pub(crate) fn prewarm_runtime(&self, wake: WorkerWake) {
        let Some(licensed) = &self.licensed else {
            return;
        };
        self.source.prewarm_storefront();
        licensed.prewarm(Box::new(move |error| wake.startup_auth_required(error)));
    }

    pub(crate) fn prefetch(&self, id: &str, selection: Selection) {
        if self.licensed.is_none()
            || id.is_empty()
            || id.len() > 20
            || !id.bytes().all(|byte| byte.is_ascii_digit())
        {
            return;
        }
        let flight = {
            let Ok(mut cache) = self.prefetch.lock() else {
                return;
            };
            if let Some(pos) = cache.entries.iter().position(|entry| entry.id == id) {
                if let Some(entry) = cache.entries.remove(pos) {
                    cache.entries.push_back(entry);
                }
                return;
            }
            if cache.in_flight.contains_key(id)
                || cache.in_flight.len() >= MAX_CONCURRENT_PREFETCHES
            {
                return;
            }
            let flight: PrefetchFlight = Arc::new((Mutex::new(None), Condvar::new()));
            cache.in_flight.insert(id.to_owned(), flight.clone());
            flight
        };
        let mut config = self.clone();
        config.system_spatial = selection.system_spatial;
        let track_id = id.to_owned();
        let spawn = thread::Builder::new()
            .name("cortland-track-prefetch".into())
            .spawn(move || {
                let result = (|| -> CoreResult<PrefetchedTrack> {
                    let master = Arc::new(config.source.master(&track_id)?);
                    let rendition = master.select(selection.rendition)?;
                    let playlist = config.source.playlist(rendition)?;
                    if !playlist.protected {
                        return Err(CoreError::Unavailable(
                            "Protected Apple Music song rendition",
                        ));
                    }
                    let last = playlist
                        .segments
                        .last()
                        .ok_or_else(|| failure("Empty media playlist"))?;
                    let duration = secs(last.start_seconds + last.duration_seconds)?;
                    let (init, bytes) = thread::scope(|scope| -> CoreResult<_> {
                        let first_segment = thread::Builder::new()
                            .name("cortland-prefetch-segment".into())
                            .spawn_scoped(scope, || {
                                config.source.fetch(&playlist.segments[0].resource)
                            })
                            .map_err(|_| failure("Couldn't prefetch first segment"))?;
                        let init = config
                            .source
                            .fetch(&playlist.init)
                            .and_then(|bytes| Init::parse(&bytes));
                        let bytes = first_segment
                            .join()
                            .map_err(|_| failure("Prefetch segment fetch failed"))??;
                        Ok((init?, bytes))
                    })?;
                    let media = Arc::new(PreparedStream {
                        song_id: master.song_id.clone(),
                        rendition: rendition.clone(),
                        playlist,
                        init,
                        duration,
                        decoder: Mutex::default(),
                        recent_segments: RecentSegments::default(),
                        binaural_pool: config.binaural_pool.clone(),
                    });
                    media
                        .recent_segments
                        .insert(0, &bytes, &AtomicBool::new(false))?;
                    Ok(PrefetchedTrack {
                        id: track_id.clone(),
                        master,
                        media,
                    })
                })()
                .ok();
                if let Ok(mut cache) = config.prefetch.lock() {
                    cache.in_flight.remove(&track_id);
                    if let Some(entry) = result.clone() {
                        cache.entries.retain(|existing| existing.id != entry.id);
                        if cache.entries.len() >= MAX_PREFETCHED_TRACKS {
                            cache.entries.pop_front();
                        }
                        cache.entries.push_back(entry);
                    }
                }
                let (slot, cvar) = &*flight;
                if let Ok(mut done) = slot.lock() {
                    *done = Some(result);
                    cvar.notify_all();
                }
            });
        if spawn.is_err()
            && let Ok(mut cache) = self.prefetch.lock()
        {
            cache.in_flight.remove(id);
        }
    }

    pub(crate) fn retain_track(&self, id: &str, reader: &StreamReader) {
        let Some(media) = reader.prepared.get().cloned() else {
            return;
        };
        let Some(master) = reader.track.master.lock().ok().and_then(|m| m.clone()) else {
            return;
        };
        if let Ok(mut cache) = self.prefetch.lock() {
            cache.entries.retain(|existing| existing.id != id);
            if cache.entries.len() >= MAX_PREFETCHED_TRACKS {
                cache.entries.pop_front();
            }
            cache.entries.push_back(PrefetchedTrack {
                id: id.to_owned(),
                master,
                media,
            });
        }
    }

    fn take_prefetched(&self, id: &str, cancelled: &AtomicBool) -> Option<PrefetchedTrack> {
        let flight = {
            let mut cache = self.prefetch.lock().ok()?;
            if let Some(pos) = cache.entries.iter().position(|entry| entry.id == id) {
                return cache.entries.remove(pos);
            }
            cache.in_flight.get(id).cloned()
        }?;
        let result = join_prefetch(&flight, cancelled);
        if result.is_some()
            && let Ok(mut cache) = self.prefetch.lock()
        {
            cache.entries.retain(|existing| existing.id != id);
        }
        result
    }

    pub(crate) fn set_binaural_prewarm(&self, settings: Option<PlaybackSettings>) {
        if self.licensed.is_none() {
            return;
        }
        let enabled = settings.map_or(!self.system_spatial, |settings| {
            settings.renderer == AtmosRenderer::Custom && settings.atmos != AtmosMode::Off
        });
        if let Ok(mut warmup) = self.binaural.lock() {
            warmup.set_enabled(enabled);
        }
    }

    pub(crate) fn discard_binaural_prewarm(&self) {
        if let Ok(mut warmup) = self.binaural.lock() {
            warmup.pending = None;
        }
    }

    fn prewarm_atmos(
        &self,
        selection: Selection,
        quality: AudioQuality,
        track_cancelled: Option<&AtomicBool>,
    ) {
        if !selection.prewarms_binaural(quality) {
            return;
        }
        if let Ok(mut warmup) = self.binaural.lock()
            && warmup.enabled
            && warmup.pending.is_none()
            && !track_cancelled.is_some_and(|cancelled| cancelled.load(Ordering::Relaxed))
        {
            let (send, result) = mpsc::sync_channel(1);
            let cancelled = Arc::new(AtomicBool::new(false));
            let worker_cancelled = cancelled.clone();
            if thread::Builder::new()
                .name("cortland-binaural-prepare".into())
                .spawn(move || {
                    if !worker_cancelled.load(Ordering::Relaxed) {
                        let _ = send.send(binaural_session());
                    }
                })
                .is_ok()
            {
                warmup.pending = Some(BinauralPreparation { result, cancelled });
            }
        }
    }

    pub(crate) fn prewarm_spare(&self, selection: Selection, quality: AudioQuality) {
        if self.spare_binaural {
            self.prewarm_atmos(selection, quality, None);
        }
    }

    fn binaural(
        &self,
        selection: Selection,
        quality: AudioQuality,
        cancelled: &AtomicBool,
    ) -> CoreResult<OpenJocSession> {
        if let Some(mut pooled) = self
            .binaural_pool
            .lock()
            .ok()
            .and_then(|mut pool| pool.take())
            && pooled.try_reset().is_ok()
        {
            return Ok(pooled);
        }
        if selection.prewarms_binaural(quality)
            && let Some(prepared) = self
                .binaural
                .lock()
                .ok()
                .and_then(|mut warmup| warmup.pending.take())
        {
            while !cancelled.load(Ordering::Relaxed) {
                match prepared.result.recv_timeout(Duration::from_millis(50)) {
                    Ok(result) => return result,
                    Err(RecvTimeoutError::Timeout) => continue,
                    Err(RecvTimeoutError::Disconnected) => break,
                }
            }
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        binaural_session()
    }

    fn apple_bitstream(&self, codec: Codec) -> bool {
        if !self.system_spatial || codec != Codec::Eac3 {
            return false;
        }
        // Keep preroll and packet decoding on the same path. An EC-3-only
        // system decoder would silently drop JOC objects, so use OpenJOC.
        #[cfg(target_os = "macos")]
        return cortland_platform::spatial::has_joc_decoder();
        #[cfg(not(target_os = "macos"))]
        false
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct Selection {
    rendition: RenditionChoice,
    system_spatial: bool,
    custom_selected: bool,
}

impl Selection {
    #[cfg(test)]
    pub(crate) fn test_stereo() -> Self {
        Self {
            rendition: RenditionChoice::Exact(PlaybackPreference::Stereo),
            system_spatial: false,
            custom_selected: false,
        }
    }

    #[cfg(any(test, target_os = "windows", target_os = "macos"))]
    pub(crate) fn binaural_fallback(self) -> Self {
        Self {
            system_spatial: false,
            ..self
        }
    }

    pub(crate) fn keeps_stream(self, next: Self, quality: Option<AudioQuality>) -> bool {
        match quality {
            // A stereo fallback change cannot replace an Atmos rendition already playing.
            Some(AudioQuality::DolbyAtmos) => {
                next.rendition.prefers_atmos() && self.system_spatial == next.system_spatial
            }
            Some(_) => self.rendition == next.rendition,
            None => {
                self.rendition == next.rendition
                    && (!next.rendition.prefers_atmos()
                        || self.system_spatial == next.system_spatial)
            }
        }
    }

    fn prewarms_binaural(self, quality: AudioQuality) -> bool {
        self.custom_selected && quality == AudioQuality::DolbyAtmos
    }
}

impl StreamConfig {
    pub(crate) fn exact(&self, preference: PlaybackPreference) -> Selection {
        Selection {
            rendition: RenditionChoice::Exact(preference),
            system_spatial: self.system_spatial,
            custom_selected: !self.system_spatial,
        }
    }

    pub(crate) fn preferred(&self, settings: PlaybackSettings) -> Selection {
        let needs_spatial_route = match settings.atmos {
            AtmosMode::Automatic => true,
            AtmosMode::AlwaysOn => settings.renderer == AtmosRenderer::Native,
            AtmosMode::Off => false,
        };
        let spatial_route = needs_spatial_route && crate::native::spatial_route();
        Selection {
            rendition: RenditionChoice::Preferred {
                atmos: match settings.atmos {
                    AtmosMode::Automatic => spatial_route,
                    AtmosMode::AlwaysOn => true,
                    AtmosMode::Off => false,
                },
                quality: settings.quality,
            },
            system_spatial: spatial_route && settings.renderer == AtmosRenderer::Native,
            custom_selected: settings.renderer == AtmosRenderer::Custom,
        }
    }
}

pub(crate) struct Ready {
    pub(crate) format: StreamFormat,
    pub(crate) start: Duration,
    pub(crate) output: StreamOutput,
    pub(crate) sound_check_gain: f32,
}

pub(crate) enum StreamOutput {
    Pcm,
    #[cfg(target_os = "macos")]
    Apple(Vec<u8>),
    #[cfg(target_os = "windows")]
    Windows,
}

pub(crate) enum Packet {
    Pending,
    Audio(Vec<f32>),
    #[cfg(target_os = "macos")]
    Spatial(crate::native::macos::SpatialPacket),
    End,
}

pub(crate) enum StreamEvent {
    Prepared(SyncSender<Duration>),
    Ready(Ready),
}

pub(crate) enum StreamStartMode {
    Immediate(Duration),
    Handoff(Duration),
    Next,
}

pub(crate) struct StreamReader {
    prefix: Vec<f32>,
    prefix_end: bool,
    activation: Option<SyncSender<()>>,
    events: Receiver<CoreResult<StreamEvent>>,
    packets: Receiver<CoreResult<Packet>>,
    cancelled: Arc<AtomicBool>,
    prepared: Arc<OnceLock<Arc<PreparedStream>>>,
    track: Arc<TrackMedia>,
}

/// A live reader whose first PCM packet has already been decoded.
/// Dropping the handle cancels its bounded producer.
pub struct PreparedBroadcast(pub(crate) Box<StreamReader>);

impl PreparedBroadcast {
    pub fn open(url: &str) -> CoreResult<Self> {
        let mut reader = open_broadcast(url, WorkerWake::default())?;
        // Leave the format event queued for the output worker. The producer
        // cannot run ahead by more than its bounded packet channel.
        let first = reader
            .packets
            .recv_timeout(Duration::from_secs(15))
            .map_err(|_| failure("Broadcast startup failed"))??;
        let Packet::Audio(samples) = first else {
            return Err(failure("Missing broadcast audio"));
        };
        if samples.is_empty() {
            return Err(failure("Empty broadcast audio"));
        }
        reader.restore_prefix(samples, false);
        Ok(Self(Box::new(reader)))
    }
}

impl StreamReader {
    pub(crate) fn packet_format(&self) -> Option<(&'static str, Option<u32>)> {
        let init = &self.prepared.get()?.init;
        Some(match init.codec() {
            Codec::Alac => (
                "alac",
                Some(u32::from_be_bytes(init.config().get(..4)?.try_into().ok()?)),
            ),
            Codec::Aac => {
                // For AAC-LC with a table-indexed sample rate, the 14th bit
                // of AudioSpecificConfig is GASpecificConfig.frameLengthFlag.
                let config = u16::from_be_bytes(init.config().get(..2)?.try_into().ok()?);
                let lc = config >> 11 == 2 && (config >> 7) & 15 != 15;
                (
                    "aac",
                    lc.then_some(if config & 4 == 0 { 1024 } else { 960 }),
                )
            }
            Codec::Eac3 => ("ec-3", None),
        })
    }

    #[cfg(test)]
    pub(crate) fn test_packets() -> (Self, SyncSender<CoreResult<Packet>>) {
        let (send, packets) = mpsc::sync_channel(8);
        let (_, events) = mpsc::sync_channel(1);
        (
            Self {
                activation: None,
                prefix: Vec::new(),
                prefix_end: false,
                events,
                packets,
                cancelled: Arc::default(),
                prepared: Arc::default(),
                track: Arc::default(),
            },
            send,
        )
    }

    pub(crate) fn activate(&mut self) {
        if let Some(activation) = self.activation.take() {
            let _ = activation.send(());
        }
    }

    pub(crate) fn event(&self) -> CoreResult<Option<StreamEvent>> {
        poll(&self.events)
    }

    pub(crate) fn restore_prefix(&mut self, samples: Vec<f32>, end: bool) {
        self.prefix = samples;
        self.prefix_end = end;
    }

    pub(crate) fn read(&mut self) -> CoreResult<Packet> {
        if !self.prefix.is_empty() {
            return Ok(Packet::Audio(std::mem::take(&mut self.prefix)));
        }
        if self.prefix_end {
            return Ok(Packet::End);
        }
        Ok(poll(&self.packets)?.unwrap_or(Packet::Pending))
    }
}

impl Drop for StreamReader {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

fn poll<T>(receiver: &Receiver<CoreResult<T>>) -> CoreResult<Option<T>> {
    match receiver.try_recv() {
        Ok(value) => value.map(Some),
        Err(TryRecvError::Empty) => Ok(None),
        Err(TryRecvError::Disconnected) => Err(failure("Apple Music stream worker disconnected")),
    }
}

pub(crate) fn open(
    config: &StreamConfig,
    id: &str,
    selection: Selection,
    mode: StreamStartMode,
    previous: Option<&StreamReader>,
    wake: WorkerWake,
) -> CoreResult<StreamReader> {
    let cloud = cortland_core::Track::is_cloud_id(id);
    if !cloud && (id.is_empty() || id.len() > 20 || !id.bytes().all(|byte| byte.is_ascii_digit())) {
        return Err(failure("Invalid Apple Music song ID"));
    }
    let mut config = config.clone();
    config.system_spatial = selection.system_spatial;
    let preparing_next = matches!(mode, StreamStartMode::Next);
    if !cloud {
        config.licensed()?;
    }
    if preparing_next && !cloud {
        // Starting a speculative helper must not block the current reader's key requests.
        config.licensed = Some(config.licensed()?.independent());
    }
    let id = id.to_owned();
    let cancelled = Arc::new(AtomicBool::new(false));
    let cached = previous.and_then(|reader| reader.prepared.get()).cloned();
    let track = previous.map_or_else(Arc::default, |reader| reader.track.clone());
    let producer_track = track.clone();
    let (position, handoff) = match mode {
        StreamStartMode::Immediate(position) => (position, false),
        StreamStartMode::Handoff(position) => (position, true),
        StreamStartMode::Next => (Duration::ZERO, false),
    };
    let (activation, wait_for_activation) = (!handoff).then(|| mpsc::sync_channel(1)).unzip();
    let prepared = Arc::new(OnceLock::new());
    let publish_prepared = prepared.clone();
    let (notify, events) = mpsc::sync_channel(1);
    let (send, packets) = mpsc::sync_channel(PACKET_CHANNEL_CAPACITY);
    let producer_cancelled = cancelled.clone();
    thread::Builder::new()
        .name("cortland-apple-stream".into())
        .spawn(move || {
            #[cfg(target_os = "macos")]
            crate::native::macos::set_thread_qos(false);
            // The next reader has an isolated helper. Start its handshake
            // alongside catalog and media I/O, without blocking the output worker.
            if preparing_next && !cloud && !producer_cancelled.load(Ordering::Relaxed) {
                config.prewarm_runtime(WorkerWake::default());
            }
            let mut producer = Producer {
                send,
                wake: wake.clone(),
                startup_wakes: 0,
                notify: Some(StreamEventSender::new(notify, wake)),
                cancelled: producer_cancelled,
                staged_decoder: None,
            };
            let result = (|| {
                if let Some(wait_for_activation) = wait_for_activation {
                    wait_for_activation.recv().map_err(|_| stopped())?;
                }
                if cloud {
                    return producer.play_cloud(
                        &config.source,
                        &id,
                        selection.rendition,
                        position,
                        handoff,
                    );
                }
                config.licensed()?.play(
                    &mut producer,
                    CatalogRequest {
                        config: &config,
                        id: &id,
                        selection,
                        position,
                        handoff,
                        cached,
                        track: &producer_track,
                        prepared: &publish_prepared,
                    },
                )
            })();
            match result {
                Ok(()) => {
                    let _ = producer.send.send(Ok(Packet::End));
                }
                Err(error) => {
                    if let Some(notify) = producer.notify.take() {
                        let _ = notify.send(Err(error));
                    } else {
                        let _ = producer.send.send(Err(error));
                    }
                }
            }
        })
        .map_err(|_| failure("Couldn't start Apple Music stream worker"))?;
    Ok(StreamReader {
        prefix: Vec::new(),
        prefix_end: false,
        activation,
        events,
        packets,
        cancelled,
        prepared,
        track,
    })
}

#[derive(Default)]
struct TrackMedia {
    master: Mutex<Option<Arc<MasterPlaylist>>>,
}

struct PreparedStream {
    song_id: String,
    rendition: Rendition,
    playlist: StreamPlaylist,
    init: Init,
    duration: Duration,
    decoder: Mutex<Option<(bool, PacketDecoder)>>,
    recent_segments: RecentSegments,
    binaural_pool: Arc<Mutex<Option<OpenJocSession>>>,
}

impl Drop for PreparedStream {
    fn drop(&mut self) {
        if let Ok(mut slot) = self.decoder.lock()
            && let Some((false, decoder)) = slot.take()
            && let Some((false, session)) = decoder.into_atmos_session()
            && let Ok(mut pool) = self.binaural_pool.lock()
            && pool.is_none()
        {
            *pool = Some(session);
        }
    }
}

struct StreamStart {
    position: Duration,
    decode_from: Duration,
    index: usize,
    bytes: Vec<u8>,
}

impl PreparedStream {
    fn fetch_start(
        &self,
        config: &StreamConfig,
        position: Duration,
        prefetched: Option<StreamStart>,
        cancelled: &AtomicBool,
    ) -> CoreResult<StreamStart> {
        let (position, decode_from, index) =
            start_segment(config, &self.playlist, self.duration, position);
        let bytes = match prefetched {
            Some(prefetched) if index == prefetched.index => prefetched.bytes,
            _ => self.fetch_segment(config, index, cancelled)?,
        };
        Ok(StreamStart {
            position,
            decode_from,
            index,
            bytes,
        })
    }

    fn fetch_segment(
        &self,
        config: &StreamConfig,
        index: usize,
        cancelled: &AtomicBool,
    ) -> CoreResult<Vec<u8>> {
        if let Some(bytes) = self.recent_segments.get(index) {
            return Ok(bytes.to_vec());
        }
        let bytes = read_for_playback(cancelled, || {
            config
                .source
                .fetch_once(&self.playlist.segments[index].resource)
        })?;
        self.recent_segments.insert(index, &bytes, cancelled)?;
        Ok(bytes)
    }
}

type SegmentBytes = Arc<Vec<u8>>;

#[derive(Default)]
struct RecentSegments {
    entries: Mutex<VecDeque<(usize, SegmentBytes)>>,
}

impl RecentSegments {
    // Retain the original CDN bytes across eviction. Preparing mutable
    // decoder input must not hold up a concurrent seek or handoff.
    fn get(&self, index: usize) -> Option<SegmentBytes> {
        let mut entries = self.entries.lock().ok()?;
        let pos = entries.iter().position(|(cached, _)| *cached == index)?;
        let entry = entries.remove(pos)?;
        let bytes = entry.1.clone();
        entries.push_back(entry);
        Some(bytes)
    }

    fn insert(&self, index: usize, bytes: &[u8], cancelled: &AtomicBool) -> CoreResult<()> {
        if bytes.len() > MAX_CACHED_SEGMENT_BYTES {
            return Ok(());
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(stopped());
        }
        let bytes = Arc::new(bytes.to_vec());
        if let Ok(mut entries) = self.entries.lock() {
            if cancelled.load(Ordering::Relaxed) {
                return Err(stopped());
            }
            entries.retain(|(cached, _)| *cached != index);
            let mut total_bytes: usize = entries.iter().map(|(_, data)| data.len()).sum();
            while !entries.is_empty()
                && (entries.len() >= MAX_CACHED_SEGMENTS
                    || total_bytes.saturating_add(bytes.len()) > MAX_TRACK_SEGMENT_CACHE_BYTES)
            {
                if let Some((_, evicted)) = entries.pop_front() {
                    total_bytes = total_bytes.saturating_sub(evicted.len());
                }
            }
            entries.push_back((index, bytes));
        }
        Ok(())
    }
}

fn start_segment(
    config: &StreamConfig,
    playlist: &StreamPlaylist,
    duration: Duration,
    position: Duration,
) -> (Duration, Duration, usize) {
    let position = position.min(duration);
    let software_atmos =
        playlist.quality == AudioQuality::DolbyAtmos && !config.apple_bitstream(Codec::Eac3);
    let decode_from = if software_atmos {
        position.saturating_sub(ATMOS_PREROLL)
    } else {
        position
    };
    let index = playlist
        .segments
        .partition_point(|segment| segment.start_seconds <= decode_from.as_secs_f64())
        .saturating_sub(1);
    (position, decode_from, index)
}

pub(crate) struct StreamEventSender {
    sender: Option<SyncSender<CoreResult<StreamEvent>>>,
    wake: WorkerWake,
}

impl StreamEventSender {
    pub(crate) fn new(sender: SyncSender<CoreResult<StreamEvent>>, wake: WorkerWake) -> Self {
        Self {
            sender: Some(sender),
            wake,
        }
    }

    pub(crate) fn send(&self, event: CoreResult<StreamEvent>) -> CoreResult<()> {
        let handoff_waiting = matches!(event, Ok(StreamEvent::Prepared(_)));
        self.sender
            .as_ref()
            .expect("stream events sender is open")
            .send(event)
            .map_err(|_| stopped())?;
        if handoff_waiting {
            // The producer keeps the channel open for Ready while it waits for the playhead.
            self.wake.stream_opened();
        }
        Ok(())
    }
}

impl Drop for StreamEventSender {
    fn drop(&mut self) {
        // Close before waking so a parked worker can observe an early exit or panic.
        drop(self.sender.take());
        self.wake.stream_opened();
    }
}

struct Producer {
    notify: Option<StreamEventSender>,
    send: SyncSender<CoreResult<Packet>>,
    wake: WorkerWake,
    startup_wakes: u8,
    cancelled: Arc<AtomicBool>,
    staged_decoder: Option<PacketDecoder>,
}

impl Producer {
    #[allow(clippy::too_many_arguments)]
    fn prepare(
        &self,
        session: &CatalogSession<'_>,
        id: &str,
        selection: Selection,
        position: Duration,
        handoff: bool,
        cached: Option<Arc<PreparedStream>>,
        track: &TrackMedia,
    ) -> CoreResult<(Arc<PreparedStream>, StreamStart)> {
        let config = session.config;
        self.check_cancelled()?;
        let master = track
            .master
            .lock()
            .map_err(|_| failure("Apple Music rendition cache failed"))?
            .clone();
        let prefetched = if master.is_none() && cached.is_none() {
            config.take_prefetched(id, &self.cancelled)
        } else {
            None
        };
        let warm = master
            .map(|master| (master, cached))
            .or_else(|| prefetched.map(|entry| (entry.master, Some(entry.media))))
            .or_else(|| {
                config
                    .source
                    .cached_master(id)
                    .map(|master| (Arc::new(master), None))
            });
        if let Some((master, media)) = warm {
            match self.prepare_rendition(
                session,
                selection,
                position,
                handoff,
                &master,
                media.as_ref(),
            ) {
                Ok(prepared) => {
                    self.check_cancelled()?;
                    *track
                        .master
                        .lock()
                        .map_err(|_| failure("Apple Music rendition cache failed"))? = Some(master);
                    return Ok(prepared);
                }
                Err(error) if refresh_signed_urls(&error) => config.source.invalidate_song(id),
                Err(error) => return Err(error),
            }
        }
        self.check_cancelled()?;
        let master = Arc::new(read_for_playback(&self.cancelled, || {
            config.source.fetch_master(id)
        })?);
        let prepared =
            self.prepare_rendition(session, selection, position, handoff, &master, None)?;
        let mut cached_master = track
            .master
            .lock()
            .map_err(|_| failure("Apple Music rendition cache failed"))?;
        self.check_cancelled()?;
        *cached_master = Some(master);
        Ok(prepared)
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_rendition(
        &self,
        session: &CatalogSession<'_>,
        selection: Selection,
        position: Duration,
        handoff: bool,
        master: &MasterPlaylist,
        cached: Option<&Arc<PreparedStream>>,
    ) -> CoreResult<(Arc<PreparedStream>, StreamStart)> {
        let config = session.config;
        self.check_cancelled()?;
        let rendition = master.select(selection.rendition)?;
        if let Some(media) = cached.filter(|media| &media.rendition == rendition) {
            let needs_decoder = media
                .decoder
                .try_lock()
                .map_or(true, |decoder| !matches!(*decoder, Some((false, _))));
            if needs_decoder {
                config.prewarm_atmos(selection, media.playlist.quality, Some(&self.cancelled));
            }
            return Ok((
                media.clone(),
                media.fetch_start(config, position, None, &self.cancelled)?,
            ));
        }
        let playlist = read_for_playback(&self.cancelled, || config.source.playlist(rendition))?;
        self.check_cancelled()?;
        if !playlist.protected {
            return Err(CoreError::Unavailable(
                "Protected Apple Music song rendition",
            ));
        }
        // Prepare the custom renderer alongside the first downloads once Atmos is confirmed.
        config.prewarm_atmos(selection, playlist.quality, Some(&self.cancelled));
        let last = playlist
            .segments
            .last()
            .ok_or_else(|| failure("Empty media playlist"))?;
        let duration = secs(last.start_seconds + last.duration_seconds)?;
        let (position, decode_from, index) = start_segment(config, &playlist, duration, position);
        let first_key = (!handoff)
            .then(|| {
                playlist.segments[index]
                    .key_uri
                    .split(',')
                    .next()
                    .filter(|key| !key.is_empty())
            })
            .flatten();
        let (init, bytes) = thread::scope(|scope| -> CoreResult<_> {
            let initial_audio = thread::Builder::new()
                .name("cortland-first-segment".into())
                .spawn_scoped(scope, || {
                    read_for_playback(&self.cancelled, || {
                        config.source.fetch_once(&playlist.segments[index].resource)
                    })
                })
                .map_err(|_| failure("Couldn't start fetching the first segment"))?;
            // Overlap FairPlay key negotiation with the initial media downloads.
            let key_warmup = first_key.and_then(|key| {
                thread::Builder::new()
                    .name("cortland-key-warmup".into())
                    .spawn_scoped(scope, move || {
                        if self.cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        if let Ok(mut license) = session.license.lock() {
                            license.rebind(self.cancelled.clone());
                            let _ = license.open_key(&self.cancelled, &master.song_id, key);
                        }
                    })
                    .ok()
            });
            let init =
                read_for_playback(&self.cancelled, || config.source.fetch_once(&playlist.init))
                    .and_then(|bytes| Init::parse(&bytes));
            let bytes = initial_audio
                .join()
                .map_err(|_| failure("First segment fetch failed"))??;
            if let Some(handle) = key_warmup {
                let _ = handle.join();
            }
            Ok((init?, bytes))
        })?;
        self.check_cancelled()?;
        if !matches!(
            (init.codec(), playlist.quality),
            (
                Codec::Alac,
                AudioQuality::Lossless { .. } | AudioQuality::HiResLossless { .. }
            ) | (Codec::Aac, AudioQuality::LossyStereo | AudioQuality::Aac256)
                | (Codec::Eac3, AudioQuality::DolbyAtmos)
        ) {
            return Err(failure("Rendition metadata disagrees with the audio codec"));
        }
        let media = Arc::new(PreparedStream {
            song_id: master.song_id.clone(),
            rendition: rendition.clone(),
            playlist,
            init,
            duration,
            decoder: Mutex::default(),
            recent_segments: RecentSegments::default(),
            binaural_pool: config.binaural_pool.clone(),
        });
        media
            .recent_segments
            .insert(index, &bytes, &self.cancelled)?;
        let start = StreamStart {
            position,
            decode_from,
            index,
            bytes,
        };
        Ok((media, start))
    }

    fn stage_custom_decoder(
        &mut self,
        config: &StreamConfig,
        selection: Selection,
        media: &PreparedStream,
    ) -> CoreResult<()> {
        if selection.prewarms_binaural(media.playlist.quality)
            && !media
                .decoder
                .try_lock()
                .is_ok_and(|decoder| matches!(*decoder, Some((false, _))))
        {
            self.staged_decoder = Some(PacketDecoder::new(
                &media.init,
                media.duration,
                false,
                || config.binaural(selection, media.playlist.quality, &self.cancelled),
            )?);
        }
        Ok(())
    }

    fn await_handoff(&self) -> CoreResult<Duration> {
        let (start, position) = mpsc::sync_channel(1);
        self.notify
            .as_ref()
            .expect("stream is preparing")
            .send(Ok(StreamEvent::Prepared(start)))?;
        position.recv().map_err(|_| stopped())
    }

    fn run(
        &mut self,
        session: &CatalogSession<'_>,
        id: &str,
        selection: Selection,
        media: &PreparedStream,
        start: StreamStart,
    ) -> CoreResult<()> {
        let config = session.config;
        self.check_cancelled()?;
        let PreparedStream {
            playlist,
            init,
            duration,
            decoder,
            ..
        } = media;
        let duration = *duration;
        let StreamStart {
            position: start,
            decode_from,
            index,
            bytes,
        } = start;
        let system_spatial = config.system_spatial && init.codec() == Codec::Eac3;
        let apple_bitstream = config.apple_bitstream(init.codec());
        let speaker_bed = system_spatial && cfg!(target_os = "windows");
        let segments = &playlist.segments[index..];
        let first_start = secs(segments[0].start_seconds)?;
        let mut emission = Emission::new(start, first_start);
        emission.sound_check_gain = init.sound_check_gain();
        #[cfg(target_os = "macos")]
        if apple_bitstream {
            let description = init
                .eac3_description()
                .ok_or_else(|| failure("Missing Atmos description"))?;
            emission.output = StreamOutput::Apple(description.to_vec());
        }
        #[cfg(target_os = "windows")]
        if speaker_bed {
            emission.output = StreamOutput::Windows;
        }
        let mut first_bytes = Some(bytes);
        let mut tables = FragmentSamples::default();
        let mut pending: Option<Receiver<lookahead::SegmentResponse>> = None;
        for (relative_index, segment) in segments.iter().enumerate() {
            self.check_cancelled()?;
            let first = first_bytes.is_some();
            let current_index = index + relative_index;
            let mut bytes = match first_bytes.take() {
                Some(bytes) => bytes,
                None => {
                    let ready = pending
                        .take()
                        .and_then(|reply| lookahead::await_segment(reply, &self.cancelled));
                    self.check_cancelled()?;
                    match ready {
                        Some(ready) => {
                            let bytes = ready.bytes;
                            media
                                .recent_segments
                                .insert(current_index, &bytes, &self.cancelled)?;
                            bytes
                        }
                        None => media.fetch_segment(config, current_index, &self.cancelled)?,
                    }
                }
            };
            self.check_cancelled()?;
            // Waiting for output readiness leaves the first segment boundary exposed.
            if start < duration
                && let Some(next) = playlist.segments.get(current_index + 1)
                && media.recent_segments.get(current_index + 1).is_none()
            {
                pending = config
                    .lookahead
                    .start(&config.source, &next.resource, &self.cancelled);
            }
            let offset = segment
                .resource
                .byte_range
                .as_ref()
                .map_or(0, |range| range.offset);
            init.read_samples(&bytes, offset, &mut tables)?;
            let FragmentSamples { samples, protected } = &mut tables;
            // At EOF, inspect a packet for the output format before skipping audio.
            let skip = if first && start < duration {
                let (skip, skipped) = initial_packet_skip(
                    init.codec(),
                    samples,
                    decode_from.saturating_sub(first_start),
                    init.timescale(),
                );
                emission.first_start += skipped;
                skip
            } else {
                0
            };
            let key = segment
                .key_uri
                .split(',')
                .next()
                .filter(|key| !key.is_empty());
            let mut decoder = if apple_bitstream {
                None
            } else {
                let mut decoder = decoder
                    .lock()
                    .map_err(|_| failure("Apple Music decoder worker failed"))?;
                self.check_cancelled()?;
                if first {
                    if let Some((_, decoder)) =
                        decoder.as_mut().filter(|(bed, _)| *bed == speaker_bed)
                    {
                        // Reset packet history while retaining the prepared headphone filters.
                        decoder.reset()?;
                    } else {
                        let replacement = match self.staged_decoder.take() {
                            Some(decoder) => decoder,
                            None => PacketDecoder::new(init, duration, speaker_bed, || {
                                config.binaural(selection, playlist.quality, &self.cancelled)
                            })?,
                        };
                        *decoder = Some((speaker_bed, replacement));
                    }
                }
                Some(decoder)
            };
            let mut decoder = decoder
                .as_deref_mut()
                .and_then(Option::as_mut)
                .map(|(_, decoder)| decoder);
            let mut key_ready = false;
            let mut batch_regions = Vec::new();
            let active_samples = &samples[skip..];
            let mut offset_idx = 0;
            while offset_idx < active_samples.len() {
                self.check_cancelled()?;
                let chunk_len = emission.sample_batch_len(self.notify.is_some());
                let chunk_end = (offset_idx + chunk_len).min(active_samples.len());
                let chunk = &active_samples[offset_idx..chunk_end];
                batch_regions.clear();
                for sample in chunk {
                    if !sample.protected.is_empty() {
                        if segment.key_uri.is_empty() {
                            return Err(failure("Encrypted sample has no key context"));
                        }
                        for region in &protected[sample.protected.clone()] {
                            let abs_start = sample
                                .range
                                .start
                                .checked_add(region.start)
                                .ok_or_else(|| failure("Invalid protected sample bounds"))?;
                            let abs_end = sample
                                .range
                                .start
                                .checked_add(region.end)
                                .filter(|&end| end <= sample.range.end && end <= bytes.len())
                                .ok_or_else(|| failure("Invalid protected sample bounds"))?;
                            batch_regions.push(abs_start..abs_end);
                        }
                    }
                }
                if !batch_regions.is_empty() || (!key_ready && key.is_some()) {
                    // Release the license before decoding or channel backpressure.
                    let mut license = session
                        .license
                        .lock()
                        .map_err(|_| failure("Apple Music track worker failed"))?;
                    self.check_cancelled()?;
                    if first && !key_ready {
                        license.rebind(self.cancelled.clone());
                    }
                    if !key_ready && let Some(key) = key {
                        license.open_key(&self.cancelled, id, key)?;
                        key_ready = true;
                    }
                    if !batch_regions.is_empty() {
                        license.decrypt_batch(&mut bytes, &batch_regions)?;
                    }
                }
                for sample in chunk {
                    self.check_cancelled()?;
                    let data = bytes
                        .get(sample.range.clone())
                        .ok_or_else(|| failure("Invalid media sample bounds"))?;
                    if let Some(decoder) = decoder.as_deref_mut() {
                        decoder.decode(data, sample.duration, |format, pcm| {
                            self.emit(&mut emission, format, selection.rendition, pcm)
                        })?;
                    } else {
                        #[cfg(target_os = "macos")]
                        self.emit_spatial(&mut emission, init, duration, sample.duration, data)?;
                    }
                    if start == duration
                        && let Some(format) = emission.format
                    {
                        return self.announce(format, &mut emission);
                    }
                }
                offset_idx = chunk_end;
            }
            samples.clear();
            if relative_index + 1 == segments.len()
                && let Some(decoder) = decoder
            {
                self.check_cancelled()?;
                decoder.finish(|format, pcm| {
                    self.emit(&mut emission, format, selection.rendition, pcm)
                })?;
            }
        }
        if self.notify.is_some() {
            if let Some(format) = emission.format.filter(|_| start == duration) {
                self.announce(format, &mut emission)?;
            } else {
                return Err(failure("Apple Music stream contained no playable audio"));
            }
        }
        Ok(())
    }

    fn emit(
        &mut self,
        emission: &mut Emission,
        format: StreamFormat,
        choice: RenditionChoice,
        mut pcm: Vec<f32>,
    ) -> CoreResult<()> {
        if !choice.accepts_format(format) {
            return Err(CoreError::Unavailable("Requested audio quality"));
        }
        if emission.format.is_none() {
            emission.set_format(format);
        }
        let channels = usize::from(format.channels);
        let frames = pcm.len() / channels;
        let skip = frames.min(emission.skip);
        emission.skip -= skip;
        let frames = (frames - skip).min(emission.remaining);
        if frames == 0 {
            return Ok(());
        }
        emission.remaining -= frames;
        pcm.truncate((skip + frames) * channels);
        if skip > 0 {
            pcm.drain(..skip * channels);
        }
        self.send_pcm(format, emission, pcm)
    }

    fn send_pcm(
        &mut self,
        format: StreamFormat,
        emission: &mut Emission,
        pcm: Vec<f32>,
    ) -> CoreResult<()> {
        self.send
            .send(Ok(Packet::Audio(pcm)))
            .map_err(|_| stopped())?;
        self.announce(format, emission)?;
        if self.startup_wakes < 6 {
            self.startup_wakes += 1;
            self.wake.stream_opened();
        }
        Ok(())
    }

    #[cfg(target_os = "macos")]
    fn emit_spatial(
        &mut self,
        emission: &mut Emission,
        init: &Init,
        duration: Duration,
        ticks: u32,
        bytes: &[u8],
    ) -> CoreResult<()> {
        use crate::native::{atmos, macos::SpatialPacket};

        let header = openjoc_eac3::parse_syncframe_header(bytes).map_err(atmos::atmos_error)?;
        let frames = usize::try_from(
            u64::from(ticks) * u64::from(header.sample_rate) / u64::from(init.timescale()),
        )
        .map_err(|_| failure("Invalid Atmos packet duration"))?;
        let format = StreamFormat {
            sample_rate: header.sample_rate,
            channels: 2,
            duration,
            quality: Some(AudioQuality::DolbyAtmos),
        };
        if let Some(previous) = emission.format {
            if previous.sample_rate != format.sample_rate {
                return Err(failure("E-AC-3 sample rate changed"));
            }
        } else {
            emission.set_format(format);
        }
        let skip = frames.min(emission.skip);
        emission.skip -= skip;
        let keep = (frames - skip).min(emission.remaining);
        if keep == 0 {
            return Ok(());
        }
        emission.remaining -= keep;
        self.send
            .send(Ok(Packet::Spatial(SpatialPacket {
                bytes: bytes.to_vec(),
                frames: u32::try_from(frames)
                    .map_err(|_| failure("Atmos packet duration too long"))?,
                trim_start: skip as u32,
                trim_end: (frames - skip - keep) as u32,
            })))
            .map_err(|_| stopped())?;
        self.announce(format, emission)?;
        if emission.spatial_preroll_left > 0 {
            emission.spatial_preroll_left = emission.spatial_preroll_left.saturating_sub(keep);
            self.wake.stream_opened();
        }
        Ok(())
    }

    fn announce(&mut self, format: StreamFormat, emission: &mut Emission) -> CoreResult<()> {
        if let Some(notify) = self.notify.take() {
            notify.send(Ok(StreamEvent::Ready(Ready {
                format,
                sound_check_gain: emission.sound_check_gain,
                start: emission.start,
                output: std::mem::replace(&mut emission.output, StreamOutput::Pcm),
            })))?;
        }
        Ok(())
    }

    fn check_cancelled(&self) -> CoreResult<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(stopped())
        } else {
            Ok(())
        }
    }
}

fn initial_packet_skip(
    codec: Codec,
    samples: &[Sample],
    limit: Duration,
    timescale: u32,
) -> (usize, Duration) {
    let preroll_packets = match codec {
        // ALAC frames are self-contained; E-AC-3 preroll is already accounted for in `decode_from`.
        Codec::Alac | Codec::Eac3 => 0,
        // AAC MDCT overlap requires one prior packet to reconstruct the target frame accurately.
        Codec::Aac => 1,
    };
    let timescale = u128::from(timescale);
    let limit_ticks = limit.as_nanos() * timescale / 1_000_000_000;
    let mut ticks = 0;
    let raw_skip = samples
        .iter()
        .take_while(|sample| {
            let end = ticks + u128::from(sample.duration);
            if end > limit_ticks {
                return false;
            }
            ticks = end;
            true
        })
        .count();
    let skip = raw_skip.saturating_sub(preroll_packets);
    if skip < raw_skip {
        ticks = samples[..skip]
            .iter()
            .map(|sample| u128::from(sample.duration))
            .sum();
    }
    (
        skip,
        Duration::new(
            (ticks / timescale) as u64,
            ((ticks % timescale) * 1_000_000_000 / timescale) as u32,
        ),
    )
}

struct Emission {
    spatial_preroll_left: usize,
    sound_check_gain: f32,
    start: Duration,
    first_start: Duration,
    format: Option<StreamFormat>,
    skip: usize,
    remaining: usize,
    output: StreamOutput,
}

impl Emission {
    fn new(start: Duration, first_start: Duration) -> Self {
        Self {
            spatial_preroll_left: 0,
            start,
            first_start,
            sound_check_gain: 1.0,
            format: None,
            skip: 0,
            remaining: 0,
            output: StreamOutput::Pcm,
        }
    }

    fn sample_batch_len(&self, opening: bool) -> usize {
        if opening || self.spatial_preroll_left > 0 {
            4
        } else {
            64
        }
    }

    fn set_format(&mut self, format: StreamFormat) {
        #[cfg(target_os = "macos")]
        if matches!(self.output, StreamOutput::Apple(_)) {
            self.spatial_preroll_left = spatial_start_frames(format.sample_rate);
        }
        self.format = Some(format);
        let frames = |duration: Duration| {
            (duration.as_secs_f64() * f64::from(format.sample_rate)).round() as usize
        };
        self.skip = frames(self.start.saturating_sub(self.first_start));
        self.remaining = frames(format.duration.saturating_sub(self.start));
    }
}

fn secs(seconds: f64) -> CoreResult<Duration> {
    Duration::try_from_secs_f64(seconds).map_err(|_| failure("Invalid media duration"))
}

fn failure(message: &str) -> CoreError {
    CoreError::Playback(message.into())
}

fn stopped() -> CoreError {
    failure("Apple Music stream stopped")
}

#[cfg(test)]
mod seek_tests {
    use super::*;

    #[test]
    fn exhausted_reads_and_rate_limits_do_not_restart_loading() {
        assert!(refresh_signed_urls(&CoreError::RequestRejected(403)));
        assert!(refresh_signed_urls(&CoreError::RequestRejected(410)));
        assert!(!refresh_signed_urls(&CoreError::RequestRejected(429)));
        assert!(!refresh_signed_urls(&CoreError::Network("timeout".into())));
        assert!(!refresh_signed_urls(&stopped()));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_atmos_starts_before_the_first_large_batch() {
        let mut emission = Emission::new(Duration::ZERO, Duration::ZERO);
        emission.output = StreamOutput::Apple(Vec::new());
        emission.set_format(StreamFormat {
            sample_rate: 48_000,
            channels: 2,
            duration: Duration::from_secs(30),
            quality: Some(AudioQuality::DolbyAtmos),
        });
        assert_eq!(emission.spatial_preroll_left, 24_000);
        for batch in 0..4 {
            let packets = emission.sample_batch_len(batch == 0);
            assert_eq!(packets, 4);
            emission.spatial_preroll_left =
                emission.spatial_preroll_left.saturating_sub(packets * 1536);
        }
        assert_eq!(emission.sample_batch_len(false), 64);
    }

    #[test]
    fn stalled_prefetch_cannot_hold_a_skip() {
        let flight: PrefetchFlight = Arc::default();
        let (send, recv) = mpsc::channel();
        thread::spawn(move || {
            send.send(join_prefetch(&flight, &AtomicBool::new(false)).is_none())
                .unwrap();
        });
        assert!(recv.recv_timeout(Duration::from_millis(250)).unwrap());
    }

    #[test]
    fn cache_hits_share_immutable_bytes_until_decoder_copy() {
        let cache = RecentSegments::default();
        let cancelled = AtomicBool::new(false);
        let mut packet = vec![1, 2, 3];
        cache.insert(0, &packet, &cancelled).unwrap();
        packet.fill(0);
        let hit = cache.get(0).unwrap();
        assert!(Arc::ptr_eq(&hit, &cache.get(0).unwrap()));
        let mut decoder = hit.to_vec();
        decoder.fill(7);
        assert_eq!(&*cache.get(0).unwrap(), &[1, 2, 3]);
        cache.insert(0, &[4], &cancelled).unwrap();
        assert_eq!(&*hit, &[1, 2, 3]);
        assert_eq!(&*cache.get(0).unwrap(), &[4]);
        cancelled.store(true, Ordering::Relaxed);
        assert!(cache.insert(0, &[5], &cancelled).is_err());
        assert_eq!(&*cache.get(0).unwrap(), &[4]);
    }

    #[test]
    fn cache_evicts_least_recent_segments_even_with_outstanding_readers() {
        let cache = RecentSegments::default();
        let cancelled = AtomicBool::new(false);
        for index in 0..MAX_CACHED_SEGMENTS {
            cache.insert(index, &[index as u8], &cancelled).unwrap();
        }
        let stale = cache.get(1).unwrap();
        for index in 0..MAX_CACHED_SEGMENTS {
            if index != 1 {
                cache.get(index).unwrap();
            }
        }
        cache
            .insert(MAX_CACHED_SEGMENTS, &[42], &cancelled)
            .unwrap();
        assert!(cache.get(1).is_none());
        assert_eq!(&*stale, &[1]);
        assert_eq!(&*cache.get(0).unwrap(), &[0]);
    }

    #[test]
    fn native_output_failure_keeps_the_requested_rendition() {
        for rendition in [
            RenditionChoice::Exact(PlaybackPreference::DolbyAtmos),
            RenditionChoice::Preferred {
                atmos: true,
                quality: cortland_core::StereoQuality::Lossless,
            },
        ] {
            let native = Selection {
                rendition,
                system_spatial: true,
                custom_selected: false,
            };
            let fallback = native.binaural_fallback();
            assert!(fallback.rendition == rendition);
            assert!(!fallback.system_spatial);
            assert!(!fallback.prewarms_binaural(AudioQuality::DolbyAtmos));
        }
    }

    #[test]
    fn warms_binaural_only_for_selected_custom_atmos() {
        let custom = Selection {
            rendition: RenditionChoice::Preferred {
                atmos: true,
                quality: cortland_core::StereoQuality::Lossless,
            },
            system_spatial: false,
            custom_selected: true,
        };
        let native_fallback = Selection {
            custom_selected: false,
            ..custom
        };
        let native = Selection {
            system_spatial: true,
            ..native_fallback
        };
        assert!(custom.prewarms_binaural(AudioQuality::DolbyAtmos));
        assert!(!custom.prewarms_binaural(AudioQuality::Aac256));
        assert!(!native_fallback.prewarms_binaural(AudioQuality::DolbyAtmos));
        assert!(!native.prewarms_binaural(AudioQuality::DolbyAtmos));
    }

    #[test]
    fn reopens_only_when_the_current_rendition_or_output_may_change() {
        use cortland_core::StereoQuality;

        let select = |atmos, quality, system_spatial| Selection {
            rendition: RenditionChoice::Preferred { atmos, quality },
            system_spatial,
            custom_selected: !system_spatial,
        };
        let atmos = select(true, StereoQuality::Lossless, false);
        let new_fallback = select(true, StereoQuality::HighQuality, false);
        let native = select(true, StereoQuality::Lossless, true);
        let stereo = select(false, StereoQuality::Lossless, false);

        assert!(atmos.keeps_stream(new_fallback, Some(AudioQuality::DolbyAtmos)));
        assert!(!atmos.keeps_stream(new_fallback, Some(AudioQuality::Aac256)));
        assert!(!atmos.keeps_stream(new_fallback, None));
        assert!(!atmos.keeps_stream(native, Some(AudioQuality::DolbyAtmos)));
        assert!(atmos.keeps_stream(native, Some(AudioQuality::Aac256)));
        assert!(!atmos.keeps_stream(stereo, Some(AudioQuality::DolbyAtmos)));
        assert!(!stereo.keeps_stream(atmos, Some(AudioQuality::Aac256)));
    }

    #[test]
    fn disabling_warmup_cancels_the_pending_preparation() {
        let (_send, result) = mpsc::sync_channel(1);
        let cancelled = Arc::new(AtomicBool::new(false));
        let mut warmup = BinauralWarmup {
            enabled: true,
            pending: Some(BinauralPreparation {
                result,
                cancelled: cancelled.clone(),
            }),
        };

        warmup.set_enabled(true);
        assert!(!cancelled.load(Ordering::Relaxed));
        warmup.set_enabled(false);
        assert!(cancelled.load(Ordering::Relaxed));
        assert!(warmup.pending.is_none());
    }

    #[test]
    fn preroll_starts_on_or_before_the_requested_packet_time() {
        let samples = [1536, 1536, 1536].map(|duration| Sample {
            range: 0..0,
            duration,
            protected: 0..0,
        });
        let skip =
            |ms| initial_packet_skip(Codec::Eac3, &samples, Duration::from_millis(ms), 48_000);
        assert_eq!(skip(31), (0, Duration::ZERO));
        assert_eq!(skip(32), (1, Duration::from_millis(32)));
        assert_eq!(skip(63), (1, Duration::from_millis(32)));
        assert_eq!(skip(96), (3, Duration::from_millis(96)));
    }

    #[test]
    fn alac_skips_exact_packets_and_aac_keeps_one_preroll_packet() {
        let samples = [1024; 5].map(|duration| Sample {
            range: 0..0,
            duration,
            protected: 0..0,
        });
        // 3 packets at 48 kHz = 64 ms (3072 ticks).
        let target = Duration::from_millis(65);
        let (alac_skip, alac_skipped) = initial_packet_skip(Codec::Alac, &samples, target, 48_000);
        assert_eq!(alac_skip, 3);
        assert_eq!(alac_skipped, Duration::from_millis(64));

        // AAC retains 1 prior packet for MDCT overlap reconstruction.
        let (aac_skip, aac_skipped) = initial_packet_skip(Codec::Aac, &samples, target, 48_000);
        assert_eq!(aac_skip, 2);
        assert_eq!(aac_skipped, Duration::from_nanos(42_666_666));
    }
}

#[cfg(test)]
mod upload_tests {
    use super::*;

    struct NoRequests;
    impl TokenProvider for NoRequests {
        fn developer_or_web_token(&self) -> CoreResult<String> {
            panic!("unexpected catalog request")
        }
        fn media_user_token(&self) -> CoreResult<Option<String>> {
            panic!("unexpected account request")
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn native_output_requires_a_joc_decoder() {
        let mut config = StreamConfig::uploads(Arc::new(NoRequests));
        assert!(!config.apple_bitstream(Codec::Eac3));
        config.system_spatial = true;
        assert!(!config.apple_bitstream(Codec::Aac));
        assert_eq!(
            config.apple_bitstream(Codec::Eac3),
            cortland_platform::spatial::has_joc_decoder()
        );
    }

    #[test]
    #[ignore = "requires CORTLAND_TEST_JOC pointing to OpenJOC timestamps.ec3"]
    fn binaural_joc_output() {
        let data = std::fs::read(std::env::var_os("CORTLAND_TEST_JOC").unwrap()).unwrap();
        assert_eq!(data.len(), 6 * 4096);
        let mut session = binaural_session().unwrap();
        let mut samples = Vec::new();
        for packet in data.as_chunks::<4096>().0 {
            session
                .push_packet(openjoc_api::OpenJocPacket {
                    data: packet,
                    pts_samples: None,
                    discontinuity: false,
                    preroll: false,
                })
                .unwrap();
            while let Some(frame) = session.receive_frame() {
                assert_eq!((frame.sample_rate, frame.channel_count), (48_000, 2));
                samples.extend(frame.interleaved_f32);
            }
        }
        session.drain().unwrap();
        while let Some(frame) = session.receive_frame() {
            samples.extend(frame.interleaved_f32);
        }
        // The pinned generic binaural renderer adds a 255-frame filter tail on drain.
        assert_eq!(samples.len(), (6 * 1536 + 255) * 2);
        assert!(samples.iter().all(|sample| sample.is_finite()));
        assert!(samples.iter().any(|sample| sample.abs() > 1e-6));
    }

    #[test]
    fn uploads_reject_licensed_tracks_before_starting_a_worker() {
        let config = StreamConfig::uploads(Arc::new(NoRequests));
        config.prewarm_runtime(WorkerWake::default());
        for mode in [
            StreamStartMode::Immediate(Duration::ZERO),
            StreamStartMode::Next,
        ] {
            assert!(matches!(
                open(
                    &config,
                    "123",
                    Selection::test_stereo(),
                    mode,
                    None,
                    WorkerWake::default()
                ),
                Err(CoreError::Unavailable(_))
            ));
        }
    }
}
