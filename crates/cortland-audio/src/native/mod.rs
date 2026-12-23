pub(crate) mod atmos;
pub(crate) mod decode;
mod dsp;
#[cfg(target_os = "macos")]
#[allow(unsafe_code)]
pub(crate) mod macos;
mod output;
mod registry;
mod resample;
#[cfg(test)]
mod tests;
mod transition;
#[cfg(target_os = "windows")]
#[allow(unsafe_code)]
mod windows;

pub use registry::MediaLibrary;

use crate::streaming::{self, StreamConfig, StreamEvent, StreamReader, StreamStartMode};
use cortland_core::{
    AudioQuality, CoreError, CoreResult, PcmRate, PlaybackEngine, PlaybackPreference,
    PlaybackSettings, PlaybackState,
};
use std::{
    borrow::Cow,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, Weak,
        mpsc::{self, Receiver, RecvTimeoutError, Sender, SyncSender},
    },
    thread,
    time::Duration,
};

const PREFERENCES: &[PlaybackPreference] = &[
    PlaybackPreference::Automatic,
    PlaybackPreference::Stereo,
    PlaybackPreference::Lossless,
    PlaybackPreference::HiResLossless,
    PlaybackPreference::DolbyAtmos,
];
const REFILL_INTERVAL: Duration = Duration::from_millis(10);
// The packet channel holds enough spare audio to cover this wait.
const MAX_STREAMING_REFILL_INTERVAL: Duration = Duration::from_millis(200);
// Joining tracks reads both streams, so refill more often near the end.
const JOIN_REFILL_INTERVAL: Duration = Duration::from_millis(40);
const JOIN_LEAD: Duration = Duration::from_secs(16);

pub fn parse_preference(value: &str) -> CoreResult<PlaybackPreference> {
    match value {
        "automatic" => Ok(PlaybackPreference::Automatic),
        "aac" | "stereo" => Ok(PlaybackPreference::Stereo),
        "lossless" => Ok(PlaybackPreference::Lossless),
        "hires" => Ok(PlaybackPreference::HiResLossless),
        "atmos" => Ok(PlaybackPreference::DolbyAtmos),
        _ => Err(CoreError::Playback(
            "Unknown audio quality. Choose automatic, aac, stereo, lossless, hires or atmos."
                .into(),
        )),
    }
}

/// Resolves a track to a complete, readable media file the caller can play.
pub trait MediaSource: Send + 'static {
    fn resolve(&self, track_id: &str, preference: PlaybackPreference) -> CoreResult<PathBuf>;
}

#[derive(Clone, Copy)]
pub(crate) struct StreamFormat {
    pub(crate) sample_rate: u32,
    pub(crate) channels: u16,
    pub(crate) duration: Duration,
    pub(crate) quality: Option<AudioQuality>,
}

/// PCM callback health in output-device frames. Silence while paused or
/// draining a completed decoder is excluded from the underrun count.
#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OutputStats {
    pub queued_frames: usize,
    pub capacity_frames: usize,
    pub underruns: u64,
}

/// Installed audio path, even while paused or after falling back from system audio.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum AudioRenderer {
    SharedPcm,
    ExclusivePcm,
    OpenJocBinaural,
    AvFoundation,
    WindowsSpatial,
}

#[derive(Clone, Copy, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SourceFormat {
    pub renderer: AudioRenderer,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub codec: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub frames_per_packet: Option<u32>,
    pub sample_rate: u32,
    pub channels: u16,
    pub bits: Option<u8>,
}

impl From<&Session> for SourceFormat {
    fn from(session: &Session) -> Self {
        let format = session.format;
        let packet = session.reader().and_then(StreamReader::packet_format);
        let bits = match format.quality {
            Some(
                AudioQuality::Lossless { bit_depth, .. }
                | AudioQuality::HiResLossless { bit_depth, .. },
            ) => bit_depth,
            _ => None,
        };
        Self {
            renderer: session.output.renderer(format),
            codec: packet.map(|(codec, _)| codec),
            frames_per_packet: packet.and_then(|(_, frames)| frames),
            sample_rate: format.sample_rate,
            channels: format.channels,
            bits,
        }
    }
}

pub struct NativePlaybackEngine {
    track_playback: cortland_core::TrackPlayback,
    format: Option<SourceFormat>,
    stats: Option<OutputStats>,
    worker: thread::JoinHandle<()>,
    requests: Arc<Sender<Wake>>,
    // Commands borrow the engine mutably, so a single reply slot can serve every command.
    replies: Mutex<Receiver<Reply>>,
    state: PlaybackState,
}

impl NativePlaybackEngine {
    pub fn new(source: impl MediaSource) -> CoreResult<Self> {
        Self::spawn(Source::Local(Box::new(source)), None)
    }

    pub fn stream(config: StreamConfig) -> CoreResult<Self> {
        Self::spawn(Source::Streaming(Box::new(config)), None)
    }

    /// Starts the streaming worker with the initial playback settings.
    pub fn stream_with_settings(
        config: StreamConfig,
        settings: PlaybackSettings,
    ) -> CoreResult<Self> {
        config.set_binaural_prewarm(Some(settings));
        Self::spawn(Source::Streaming(Box::new(config)), Some(settings))
    }

    fn spawn(source: Source, settings: Option<PlaybackSettings>) -> CoreResult<Self> {
        let (requests, work) = mpsc::channel();
        let (reply, replies) = mpsc::sync_channel(1);
        let requests = Arc::new(requests);
        let wake = WorkerWake(Arc::downgrade(&requests));
        let state = PlaybackState {
            volume: 80,
            ..PlaybackState::default()
        };
        let track_playback = match &source {
            Source::Streaming(config) if !config.has_catalog_provider() => {
                cortland_core::TrackPlayback::UploadsOnly
            }
            _ => cortland_core::TrackPlayback::Standard,
        };
        let initial_state = state.clone();
        // Device streams stay on this thread on platforms where CPAL streams are !Send.
        let worker = thread::Builder::new()
            .name("cortland-audio".into())
            .spawn(move || {
                Worker {
                    source,
                    wake,
                    state: initial_state,
                    session: None,
                    reusable_pcm: None,
                    #[cfg(target_os = "macos")]
                    reusable_spatial: None,
                    reusable_converter: None,
                    local_path: None,
                    opening: None,
                    next_track: None,
                    switching: None,
                    play_when_ready: false,
                    preference: PlaybackPreference::Automatic,
                    settings,
                    output_settings: Default::default(),
                    active_selection: None,
                    fault: None,
                }
                .run(work, reply)
            })
            .map_err(|error| {
                CoreError::Playback(format!("Couldn't start audio worker: {error}"))
            })?;
        Ok(Self {
            track_playback,
            worker,
            requests,
            replies: Mutex::new(replies),
            format: None,
            stats: None,
            state,
        })
    }

    pub fn source_format(&self) -> Option<SourceFormat> {
        self.format
    }
    pub fn output_stats(&self) -> Option<OutputStats> {
        self.stats
    }

    pub fn play_at(&mut self, track_id: &str, position: Duration) -> CoreResult<()> {
        self.play_track_at(track_id, position, true)
    }

    pub fn play_at_with_preference(
        &mut self,
        track_id: &str,
        position: Duration,
        preference: PlaybackPreference,
    ) -> CoreResult<()> {
        self.request(Command::Play {
            id: track_id.to_owned(),
            position,
            preference: Some(preference),
            playing: true,
        })
    }

    /// Warm a matching play without appending any audio to the current song.
    pub fn hint_next(&self, id: String, quality: PlaybackPreference) {
        let _ = self.requests.send(Wake::HintNext(id, quality));
    }

    pub fn play_prepared_broadcast(
        &mut self,
        id: String,
        prepared: streaming::PreparedBroadcast,
    ) -> CoreResult<()> {
        self.request(Command::PreparedBroadcast { id, prepared })
    }

    pub fn seek_with_preference(
        &mut self,
        position: Duration,
        preference: PlaybackPreference,
    ) -> CoreResult<()> {
        let state = self.refresh()?;
        let id = state
            .current_track_id
            .ok_or(CoreError::Unavailable("Current track"))?;
        self.request(Command::Play {
            id,
            position,
            preference: Some(preference),
            playing: state.is_playing || state.is_buffering,
        })
    }

    pub fn stop(&mut self) -> CoreResult<()> {
        self.request(Command::Stop)
    }

    /// Wait for the worker to release the account and device before
    /// acknowledging a disconnect. Ordinary drops remain nonblocking.
    pub fn shutdown(self) -> CoreResult<()> {
        drop(self.requests);
        self.worker.join().map_err(|_| disconnected())
    }

    fn request(&mut self, command: Command) -> CoreResult<()> {
        self.requests
            .send(Wake::Command(command))
            .map_err(|_| disconnected())?;
        let reply = self
            .replies
            .get_mut()
            .map_err(|_| disconnected())?
            .recv()
            .map_err(|_| disconnected())?;
        self.format = reply.format;
        self.stats = reply.stats;
        self.state = reply.state;
        reply.result
    }
}

impl PlaybackEngine for NativePlaybackEngine {
    fn track_playback(&self) -> cortland_core::TrackPlayback {
        self.track_playback
    }

    fn notify_on_state_change(&mut self, wake: Box<dyn Fn() + Send>) -> bool {
        self.requests.send(Wake::Subscribe(wake)).is_ok()
    }

    fn play_track(&mut self, track_id: &str) -> CoreResult<()> {
        self.play_at(track_id, Duration::ZERO)
    }

    fn prepare_next_track(&mut self, track_id: Option<&str>) {
        self.prepare_transition(track_id, 0);
    }

    fn prepare_transition(&mut self, track_id: Option<&str>, seconds: u8) {
        let _ = self.requests.send(Wake::PrepareNext(
            track_id.map(str::to_owned),
            seconds.min(12),
        ));
    }

    fn prefetch_track(&mut self, track_id: &str) {
        let _ = self.requests.send(Wake::Prefetch(track_id.to_owned()));
    }

    fn play_broadcast(&mut self, id: &str, url: &str) -> CoreResult<()> {
        self.request(Command::Broadcast {
            id: id.to_owned(),
            url: url.to_owned(),
        })
    }

    fn play_track_at(
        &mut self,
        track_id: &str,
        position: Duration,
        playing: bool,
    ) -> CoreResult<()> {
        self.request(Command::Play {
            id: track_id.to_owned(),
            position,
            preference: None,
            playing,
        })
    }

    fn pause(&mut self) -> CoreResult<()> {
        self.request(Command::Pause)
    }

    fn resume(&mut self) -> CoreResult<()> {
        self.request(Command::Resume)
    }

    fn stop(&mut self) -> CoreResult<()> {
        Self::stop(self)
    }

    fn seek(&mut self, position: Duration) -> CoreResult<()> {
        self.request(Command::Seek(position))
    }

    fn set_volume(&mut self, volume: u8) -> CoreResult<()> {
        self.request(Command::Volume(volume.min(100)))
    }

    fn state(&self) -> PlaybackState {
        self.state.clone()
    }

    fn refresh(&mut self) -> CoreResult<PlaybackState> {
        self.request(Command::Refresh)?;
        Ok(self.state())
    }

    fn output_device_query(&self) -> Option<fn() -> Vec<String>> {
        Some(output::output_device_names)
    }

    fn set_output_settings(
        &mut self,
        settings: &cortland_core::OutputDspSettings,
    ) -> CoreResult<()> {
        self.request(Command::OutputSettings(settings.clone()))
    }

    fn set_playback_settings(&mut self, settings: PlaybackSettings) -> CoreResult<()> {
        self.request(Command::Settings(settings))
    }

    fn supported_preferences(&self) -> &[PlaybackPreference] {
        PREFERENCES
    }

    fn set_preference(&mut self, preference: PlaybackPreference) -> CoreResult<()> {
        self.request(Command::Preference(preference))
    }
}

enum Command {
    PreparedBroadcast {
        id: String,
        prepared: streaming::PreparedBroadcast,
    },
    Broadcast {
        id: String,
        url: String,
    },
    Play {
        id: String,
        position: Duration,
        preference: Option<PlaybackPreference>,
        playing: bool,
    },
    Stop,
    Pause,
    Resume,
    Seek(Duration),
    Volume(u8),
    Preference(PlaybackPreference),
    OutputSettings(cortland_core::OutputDspSettings),
    Settings(PlaybackSettings),
    Refresh,
}

// Background notifications must not keep the worker alive after the engine is dropped.
#[derive(Clone, Default)]
pub(crate) struct WorkerWake(Weak<Sender<Wake>>);

impl WorkerWake {
    fn send(&self, event: Wake) {
        if let Some(sender) = self.0.upgrade() {
            let _ = sender.send(event);
        }
    }

    pub(crate) fn startup_auth_required(&self, error: CoreError) {
        self.send(Wake::StartupAuthRequired(error));
    }

    pub(crate) fn stream_opened(&self) {
        self.send(Wake::StreamOpened);
    }
}

enum Wake {
    Command(Command),
    Prefetch(String),
    PrepareNext(Option<String>, u8),
    HintNext(String, PlaybackPreference),
    Subscribe(Box<dyn Fn() + Send>),
    StartupAuthRequired(CoreError),
    OutputFailed,
    StreamOpened,
}

struct Reply {
    format: Option<SourceFormat>,
    stats: Option<OutputStats>,
    state: PlaybackState,
    result: CoreResult<()>,
}

enum Source {
    Local(Box<dyn MediaSource>),
    Streaming(Box<StreamConfig>),
}

struct Worker {
    source: Source,
    wake: WorkerWake,
    session: Option<Session>,
    reusable_pcm: Option<output::PcmOutput>,
    #[cfg(target_os = "macos")]
    reusable_spatial: Option<macos::SpatialOutput>,
    reusable_converter: Option<resample::RateConverter>,
    local_path: Option<PathBuf>,
    opening: Option<StreamReader>,
    next_track: Option<PreparedNextTrack>,
    switching: Option<StreamSwitch>,
    play_when_ready: bool,
    state: PlaybackState,
    preference: PlaybackPreference,
    settings: Option<PlaybackSettings>,
    output_settings: cortland_core::OutputDspSettings,
    active_selection: Option<streaming::Selection>,
    fault: Option<CoreError>,
}

struct PreparedNextTrack {
    transition: transition::Transition,
    id: String,
    selection: streaming::Selection,
    reader: StreamReader,
}

struct StreamSwitch {
    selection: streaming::Selection,
    replacement: Replacement,
}

#[derive(PartialEq, Eq)]
struct TransportStatus {
    playing: bool,
    buffering: bool,
    finished: bool,
    quality: Option<AudioQuality>,
    pcm_rate: Option<PcmRate>,
    failed: bool,
}

enum Replacement {
    Opening(StreamReader),
    Primed(Box<Session>),
}

impl StreamSwitch {
    fn reader(&self) -> Option<&StreamReader> {
        match &self.replacement {
            Replacement::Opening(reader) => Some(reader),
            Replacement::Primed(session) => session.reader(),
        }
    }
}

impl Worker {
    fn run(mut self, work: Receiver<Wake>, reply: SyncSender<Reply>) {
        #[cfg(target_os = "macos")]
        macos::set_thread_qos(true);
        if let Source::Streaming(config) = &self.source {
            config.prewarm_runtime(self.wake.clone());
        }
        let mut notify = None::<Box<dyn Fn() + Send>>;
        loop {
            let before = notify.as_ref().map(|_| self.transport_status());
            if let Err(error) = self.pump() {
                self.fail_playback(error);
            }
            if let Some(notify) = &notify
                && before != Some(self.transport_status())
            {
                notify();
            }
            let interval = match (self.refill_interval(), self.park_idle_output()) {
                (Some(refill), Some(park)) => Some(refill.min(park)),
                (refill, park) => refill.or(park),
            };
            let next = if let Some(interval) = interval {
                work.recv_timeout(interval)
            } else {
                work.recv().map_err(|_| RecvTimeoutError::Disconnected)
            };
            let command = match next {
                Ok(Wake::Command(command)) => command,
                Ok(Wake::PrepareNext(id, seconds)) => {
                    self.prepare_next_track(id, seconds, None);
                    continue;
                }
                Ok(Wake::HintNext(id, preference)) => {
                    self.prepare_next_track(Some(id), 0, Some(preference));
                    continue;
                }
                Ok(Wake::Prefetch(id)) => {
                    // PrepareNext already owns the reader a skip will promote.
                    if self.next_track.as_ref().is_some_and(|next| next.id == id) {
                        continue;
                    }
                    if let Source::Streaming(config) = &self.source {
                        let selection = match self.settings {
                            Some(settings) => config.preferred(settings),
                            None => config.exact(self.preference),
                        };
                        config.prefetch(&id, selection);
                    }
                    continue;
                }
                Ok(Wake::StartupAuthRequired(error)) => {
                    // Once playback starts, the reader owns the same handshake result.
                    if self.state.current_track_id.is_none() && self.fault.is_none() {
                        self.fault = Some(error);
                        if let Some(notify) = &notify {
                            notify();
                        }
                    }
                    continue;
                }
                Ok(Wake::Subscribe(callback)) => {
                    // The helper may finish before the player has subscribed.
                    if self.fault.is_some() {
                        callback();
                    }
                    notify = Some(callback);
                    continue;
                }
                Ok(Wake::OutputFailed | Wake::StreamOpened) | Err(RecvTimeoutError::Timeout) => {
                    continue;
                }
                Err(RecvTimeoutError::Disconnected) => break,
            };
            let result = self.handle(command);
            if reply
                .send(Reply {
                    format: self.session.as_ref().map(SourceFormat::from),
                    stats: self.session.as_ref().and_then(|s| s.output.stats()),
                    state: self.state.clone(),
                    result,
                })
                .is_err()
            {
                break;
            }
        }
    }

    fn fail_playback(&mut self, error: CoreError) {
        if let Some(session) = self.session.take() {
            self.state.position = session.position();
        }
        self.reusable_pcm = None;
        #[cfg(target_os = "macos")]
        {
            self.reusable_spatial = None;
        }
        self.reusable_converter = None;
        self.opening = None;
        self.next_track = None;
        self.switching = None;
        if let Source::Streaming(config) = &self.source {
            config.discard_binaural_prewarm();
        }
        self.play_when_ready = false;
        self.state.is_playing = false;
        self.state.is_buffering = false;
        self.state.active_quality = None;
        self.state.pcm_rate = None;
        self.fault = Some(error);
    }

    fn transport_status(&self) -> TransportStatus {
        // Position ticks are sampled separately. Only discrete changes wake a stationary player.
        let state = &self.state;
        TransportStatus {
            playing: state.is_playing,
            buffering: state.is_buffering,
            finished: state.finished,
            quality: state.active_quality,
            pcm_rate: state.pcm_rate,
            failed: self.fault.is_some(),
        }
    }

    /// Stops devices left running by a pause, a finished queue or a slow open.
    fn park_idle_output(&mut self) -> Option<Duration> {
        let reusable = self.reusable_pcm.as_mut().and_then(|pcm| pcm.park());
        let session = match &mut self.session {
            Some(session) if !self.state.is_playing => session.output.park(),
            _ => None,
        };
        reusable.into_iter().chain(session).min()
    }

    fn refill_interval(&self) -> Option<Duration> {
        let session = self.session.as_ref()?;
        if !self.state.is_playing {
            return session.output.polls_for_errors().then_some(REFILL_INTERVAL);
        }
        if session.in_handoff() || session.waiting_for_audio {
            return Some(REFILL_INTERVAL);
        }
        if session.eof {
            // Do not include already queued frames from the incoming song in the wait.
            if self
                .next_track
                .as_ref()
                .is_some_and(|next| next.transition.engaged())
            {
                return Some(REFILL_INTERVAL);
            }
            return Some(if session.offset == session.pending.len() {
                session.output.refill_interval(true)
            } else {
                REFILL_INTERVAL
            });
        }
        let interval = session.output.refill_interval(false);
        Some(match session.decoder {
            // Streaming refill also consumes producer messages, so limit its wait.
            SessionDecoder::Streaming(_) => {
                let joining = self.switching.is_some()
                    || self.next_track.is_some()
                        && session
                            .format
                            .duration
                            .saturating_sub(session.buffered_end())
                            <= JOIN_LEAD;
                interval.min(if joining {
                    JOIN_REFILL_INTERVAL
                } else {
                    MAX_STREAMING_REFILL_INTERVAL
                })
            }
            _ => interval,
        })
    }

    fn handle(&mut self, command: Command) -> CoreResult<()> {
        match command {
            Command::Broadcast { id, url } => {
                let reader = streaming::open_broadcast(&url, self.wake.clone())?;
                return self.handle(Command::PreparedBroadcast {
                    id,
                    prepared: streaming::PreparedBroadcast(Box::new(reader)),
                });
            }
            Command::PreparedBroadcast { id, prepared } => {
                let opening = *prepared.0;
                self.local_path = None;
                self.next_track = None;
                self.install_opening(id, Duration::ZERO, None, true, opening);
            }
            Command::Play {
                id,
                position,
                preference,
                playing,
            } => {
                let source = match &self.source {
                    Source::Local(source) => source,
                    Source::Streaming(config) => {
                        let selection = match (preference, self.settings) {
                            (None, Some(settings)) => config.preferred(settings),
                            _ => config.exact(preference.unwrap_or(self.preference)),
                        };
                        let next = self.next_track.take().filter(|next| {
                            position.is_zero() && next.id == id && next.selection == selection
                        });
                        return self.begin_stream_with_next(id, position, selection, playing, next);
                    }
                };
                let preference = preference.unwrap_or(self.preference);
                let path = source.resolve(&id, preference)?;
                let decoder = Decoder::open(&path)?;
                if !decoder.format().matches(preference) {
                    return Err(CoreError::Unavailable("Requested audio quality"));
                }
                let session = Session::open_local(
                    decoder,
                    position,
                    self.state.volume,
                    &self.wake,
                    &self.output_settings,
                )?;
                self.install(id, session, playing)?;
                self.local_path = Some(path);
            }
            Command::Stop => {
                self.session = None;
                self.reusable_pcm = None;
                self.reusable_converter = None;
                self.local_path = None;
                self.opening = None;
                self.next_track = None;
                self.switching = None;
                if let Source::Streaming(config) = &self.source {
                    config.discard_binaural_prewarm();
                }
                self.play_when_ready = false;
                self.fault = None;
                self.state = PlaybackState {
                    volume: self.state.volume,
                    ..PlaybackState::default()
                };
            }
            Command::Pause => {
                self.play_when_ready = false;
                if let Some(session) = &mut self.session {
                    session.output.pause()?;
                    self.state.position = session.position();
                }
                self.state.is_playing = false;
                self.state.is_buffering = false;
                if let (Some(switching), Some(id)) =
                    (&self.switching, self.state.current_track_id.clone())
                    && self.session.as_ref().is_some_and(Session::drains_handoff)
                {
                    // A pause during the tail moves the handoff back to the actual playhead.
                    self.begin_stream(id, self.state.position, switching.selection, false)?;
                }
            }
            Command::Resume => {
                self.play_when_ready = true;
                if self.state.finished {
                    self.handle(Command::Seek(Duration::ZERO))?;
                } else if self.session.is_none() && self.opening.is_none() {
                    self.handle(Command::Seek(self.state.position))?;
                }
                if let Some(session) = &mut self.session {
                    session.resume()?;
                    self.state.is_playing = true;
                    self.state.is_buffering = session.holds_handoff() || session.waiting_for_audio;
                } else if self.opening.is_some() {
                    self.state.is_buffering = true;
                }
            }
            Command::Seek(position) => {
                if let Source::Streaming(config) = &self.source {
                    if let (Some(id), Some(active)) =
                        (self.state.current_track_id.clone(), self.active_selection)
                    {
                        let selection = if let Some(switching) = &self.switching {
                            switching.selection
                        } else if self.session.is_some() && !self.state.finished
                            || self.opening.is_some()
                        {
                            active
                        } else {
                            self.settings
                                .map_or(active, |settings| config.preferred(settings))
                        };
                        let playing = self.state.is_playing || self.play_when_ready;
                        self.begin_stream(id, position, selection, playing)?;
                    }
                    return Ok(());
                }
                if let Some(session) = &mut self.session
                    && session.seek_local_in_place(position, self.state.volume, self.settings)?
                {
                    let playing = self.play_when_ready;
                    if playing {
                        session.resume()?;
                    }
                    self.state.position = session.start;
                    self.state.finished = false;
                    self.state.is_playing = playing;
                    self.state.is_buffering = false;
                    self.fault = None;
                    return Ok(());
                }
                if let (Some(id), Some(path)) = (&self.state.current_track_id, &self.local_path) {
                    let decoder = Decoder::open(path)?;
                    let replacement = Session::open_local(
                        decoder,
                        position,
                        self.state.volume,
                        &self.wake,
                        &self.output_settings,
                    )?;
                    self.install(id.clone(), replacement, self.play_when_ready)?;
                }
            }
            Command::Volume(volume) => {
                self.state.volume = volume;
                self.update_output_gain();
            }
            Command::OutputSettings(settings) => {
                self.output_settings = settings;
                if let Some(session) = self.session.as_mut() {
                    session.output.configure_dsp(&self.output_settings);
                }
            }
            Command::Settings(settings) => self.apply_settings(settings)?,
            Command::Preference(preference) => {
                self.preference = preference;
                self.settings = None;
                self.update_output_gain();
                if let Source::Streaming(config) = &self.source {
                    config.set_binaural_prewarm(None);
                }
            }
            Command::Refresh => {
                if let Some(error) = self.fault.take() {
                    return Err(error);
                }
            }
        }
        // A command can interrupt the refill wait between playback clock samples.
        if self.state.is_playing
            && let Some(session) = &self.session
            && session.output.supports_adaptive_refill()
        {
            self.state.position = session.position();
        }
        Ok(())
    }

    fn apply_settings(&mut self, settings: PlaybackSettings) -> CoreResult<()> {
        let Source::Streaming(config) = &self.source else {
            return Err(CoreError::Unavailable("Apple Music streaming settings"));
        };
        let config = config.as_ref().clone();
        let stream_settings_changed = self.settings.is_none_or(|previous| {
            PlaybackSettings {
                sound_check: settings.sound_check,
                ..previous
            } != settings
        });
        config.set_binaural_prewarm(Some(settings));
        if stream_settings_changed
            && !self.state.finished
            && (self.session.is_some() || self.opening.is_some())
            && let (Some(id), Some(active)) =
                (self.state.current_track_id.clone(), self.active_selection)
        {
            let next = config.preferred(settings);
            if let Err(error) = self.switch_settings(&config, id, active, next) {
                config.set_binaural_prewarm(self.settings);
                return Err(error);
            }
        }
        self.settings = Some(settings);
        self.update_output_gain();
        Ok(())
    }

    fn switch_settings(
        &mut self,
        config: &StreamConfig,
        id: String,
        active: streaming::Selection,
        next: streaming::Selection,
    ) -> CoreResult<()> {
        if self
            .switching
            .as_ref()
            .is_some_and(|switch| switch.selection == next)
        {
            return Ok(());
        }
        // Uploads have a single file. Changing catalog quality or Atmos
        // preferences cannot change it and must not reopen the cloud stream.
        let keep = cortland_core::Track::is_cloud_id(&id)
            || active.keeps_stream(next, self.state.active_quality);
        if let Some(reader) = self.session.as_ref().and_then(Session::reader) {
            if keep {
                self.switching = None;
                self.active_selection = Some(next);
            } else {
                let replacement = streaming::open(
                    config,
                    &id,
                    next,
                    StreamStartMode::Handoff(self.state.position),
                    Some(reader),
                    self.wake.clone(),
                )?;
                self.switching = Some(StreamSwitch {
                    selection: next,
                    replacement: Replacement::Opening(replacement),
                });
                self.fault = None;
            }
        } else if !keep || self.switching.is_some() {
            self.begin_stream(id, self.state.position, next, self.play_when_ready)?;
        } else {
            self.active_selection = Some(next);
        }
        Ok(())
    }

    fn update_output_gain(&self) {
        if let Some(session) = &self.session {
            session
                .output
                .set_gain(session.gain(self.state.volume, self.settings));
        }
    }

    fn begin_stream(
        &mut self,
        id: String,
        position: Duration,
        selection: streaming::Selection,
        playing: bool,
    ) -> CoreResult<()> {
        self.begin_stream_with_next(id, position, selection, playing, None)
    }

    fn prepare_next_track(
        &mut self,
        id: Option<String>,
        seconds: u8,
        hint: Option<PlaybackPreference>,
    ) {
        let (Some(id), Source::Streaming(config)) = (id, &self.source) else {
            self.next_track = None;
            return;
        };
        let selection = match (hint, self.settings) {
            (Some(preference), _) => config.exact(preference),
            (None, Some(settings)) => config.preferred(settings),
            (None, None) => config.exact(self.preference),
        };
        if let Some(next) = self.next_track.as_mut()
            && next.id == id
            && next.selection == selection
        {
            next.transition.hint_only = hint.is_some();
            next.transition.set_duration(seconds);
            return;
        }
        self.next_track = None;
        // A repeated track shares the downloads of the pass that is playing.
        let playing = (self.state.current_track_id.as_deref() == Some(id.as_str()))
            .then(|| self.session.as_ref().and_then(Session::reader))
            .flatten();
        if let Ok(mut reader) = streaming::open(
            config,
            &id,
            selection,
            StreamStartMode::Next,
            playing,
            self.wake.clone(),
        ) {
            reader.activate();
            self.next_track = Some(PreparedNextTrack {
                transition: transition::Transition::new(seconds).with_hint_only(hint.is_some()),
                id,
                selection,
                reader,
            });
        }
    }

    fn begin_stream_with_next(
        &mut self,
        id: String,
        position: Duration,
        selection: streaming::Selection,
        playing: bool,
        next: Option<PreparedNextTrack>,
    ) -> CoreResult<()> {
        let Source::Streaming(config) = &self.source else {
            unreachable!("stream start requires a streaming source");
        };
        let same_track = self.state.current_track_id.as_deref() == Some(id.as_str());
        if !same_track
            && let Some(previous_id) = self.state.current_track_id.as_deref()
            && let Some(outgoing) = self
                .session
                .as_ref()
                .and_then(Session::reader)
                .or(self.opening.as_ref())
        {
            config.retain_track(previous_id, outgoing);
        }
        if let Some(mut next) = next
            && next.poll_ready().is_ok()
        {
            if self.state.finished
                && playing
                && next.transition.engaged()
                && let Some(session) = self.session.take()
            {
                self.active_selection = Some(selection);
                return self.install(id, next.continue_on(session), true);
            }
            let ready = next.transition.ready.take();
            next.restore_prefix();
            self.install_opening(id, position, Some(selection), playing, next.reader);
            if let Some(ready) = ready {
                self.finish_stream_opening(ready)?;
            }
            return Ok(());
        }
        let previous = same_track
            .then(|| {
                self.opening
                    .as_ref()
                    .or_else(|| self.session.as_ref().and_then(Session::reader))
                    .or_else(|| self.switching.as_ref().and_then(StreamSwitch::reader))
            })
            .flatten();
        let opening = streaming::open(
            config,
            &id,
            selection,
            StreamStartMode::Immediate(position),
            previous,
            self.wake.clone(),
        )?;
        self.install_opening(id, position, Some(selection), playing, opening);
        Ok(())
    }

    fn recycle_session(&mut self) {
        if let Some(session) = self.session.take() {
            match session.output {
                output @ output::Output::Pcm(_) => {
                    if let Some(pcm) = output.into_reusable_pcm() {
                        self.reusable_pcm = Some(pcm);
                    }
                }
                #[cfg(target_os = "macos")]
                output @ output::Output::System(_) => {
                    if let Some(spatial) = output.into_reusable_spatial() {
                        self.reusable_spatial = Some(spatial);
                    }
                }
            }
            if let Some(converter) = session.converter {
                self.reusable_converter = Some(converter);
            }
        }
    }

    fn take_converter(
        &mut self,
        source_rate: u32,
        device_rate: u32,
        channels: u16,
    ) -> CoreResult<Option<resample::RateConverter>> {
        if source_rate == device_rate {
            return Ok(None);
        }
        if let Some(mut converter) = self
            .reusable_converter
            .take_if(|c| c.matches(source_rate, device_rate, channels))
        {
            converter.reset();
            return Ok(Some(converter));
        }
        resample::RateConverter::new(source_rate, device_rate, channels)
    }

    fn install_opening(
        &mut self,
        id: String,
        position: Duration,
        selection: Option<streaming::Selection>,
        playing: bool,
        opening: StreamReader,
    ) {
        let same_track = self.state.current_track_id.as_deref() == Some(id.as_str());
        let same_stream = same_track && self.active_selection == selection;
        let duration = if same_track {
            self.state.duration
        } else {
            Duration::ZERO
        };
        let position = if same_stream && !duration.is_zero() {
            position.min(duration)
        } else {
            position
        };
        let active_quality = if same_stream {
            self.state.active_quality
        } else {
            None
        };
        // Preparation can overlap, but decoding starts after the old readers are cancelled.
        self.recycle_session();
        self.switching = None;
        self.opening = Some(opening);
        self.opening.as_mut().expect("stream is opening").activate();
        self.play_when_ready = playing;
        self.active_selection = selection;
        self.fault = None;
        self.state = PlaybackState {
            current_track_id: Some(id),
            position,
            duration,
            active_quality,
            is_buffering: playing,
            volume: self.state.volume,
            ..PlaybackState::default()
        };
    }

    fn install(&mut self, id: String, mut session: Session, playing: bool) -> CoreResult<()> {
        session.output.configure_dsp(&self.output_settings);
        session
            .output
            .set_gain(session.gain(self.state.volume, self.settings));
        session.fill()?;
        if playing && let Some(previous) = &mut self.session {
            previous.output.pause()?;
        }
        if playing && let Err(error) = session.resume() {
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            if session.output.is_spatial()
                && let Some(selection) = self.active_selection
            {
                let position = self
                    .session
                    .as_ref()
                    .map_or(session.start, Session::position);
                return self.retry_binaural(position, selection, session.reader());
            }
            if self.state.is_playing
                && let Some(previous) = &mut self.session
            {
                let _ = previous.resume();
            }
            return Err(error);
        }
        let format = session.format;
        self.state.current_track_id = Some(id);
        self.state.position = session.position();
        self.state.duration = format.duration;
        self.state.active_quality = format.quality;
        self.state.pcm_rate = match &session.output {
            output::Output::Pcm(_) => Some(PcmRate {
                source_hz: format.sample_rate,
                output_hz: session.output.sample_rate(),
            }),
            #[cfg(target_os = "macos")]
            output::Output::System(_) => None,
        };
        self.state.finished = false;
        self.play_when_ready = playing;
        self.state.is_playing = playing;
        self.state.is_buffering = playing && session.waiting_for_audio;
        self.fault = None;
        if let Some(next) = &mut self.next_track {
            next.transition.reset_progress();
        }
        self.session = Some(session);
        if let (Source::Streaming(config), Some(selection)) = (&self.source, self.active_selection)
        {
            match format.quality {
                Some(quality @ AudioQuality::DolbyAtmos) if playing => {
                    config.prewarm_spare(selection, quality);
                }
                Some(AudioQuality::DolbyAtmos) => {}
                _ => config.discard_binaural_prewarm(),
            }
        }
        Ok(())
    }

    fn pump(&mut self) -> CoreResult<()> {
        if let Some(opening) = &self.opening
            && let Some(event) = opening.event()?
        {
            let StreamEvent::Ready(ready) = event else {
                unreachable!("immediate streams only report readiness");
            };
            self.finish_stream_opening(ready)?;
        }
        self.pump_session()?;
        self.pump_switch()
    }

    fn finish_stream_opening(&mut self, ready: streaming::Ready) -> CoreResult<()> {
        let reader = self.opening.take().expect("stream is opening");
        let id = self
            .state
            .current_track_id
            .clone()
            .expect("stream has a track");
        if let Some(session) = self.open_stream_session(reader, ready, self.active_selection)? {
            self.install(id, session, self.play_when_ready)?;
        }
        Ok(())
    }

    fn pump_switch(&mut self) -> CoreResult<()> {
        let Some(switching) = self.switching.take() else {
            return Ok(());
        };
        match self.advance_switch(switching) {
            Ok(switching) => self.switching = switching,
            Err(error) => {
                if self.session.as_ref().is_some_and(Session::in_handoff)
                    && let (Some(id), Some(active)) =
                        (self.state.current_track_id.clone(), self.active_selection)
                {
                    self.begin_stream(id, self.state.position, active, self.play_when_ready)?;
                }
                self.fault = Some(CoreError::PlaybackSwitch(error.to_string()));
            }
        }
        Ok(())
    }

    fn advance_switch(&mut self, mut switching: StreamSwitch) -> CoreResult<Option<StreamSwitch>> {
        let current = self
            .session
            .as_mut()
            .expect("stream switch has an active session");
        if let Replacement::Opening(reader) = &switching.replacement
            && let Some(event) = reader.event()?
        {
            match event {
                StreamEvent::Prepared(start) => {
                    let drain = self.state.is_playing && current.output.queued_frames() != 0;
                    let position = if drain {
                        current.buffered_end()
                    } else {
                        current.output.pause()?;
                        self.state.position = current.position();
                        self.state.position
                    };
                    // Release the licensed producer, then play out audio already queued to the device.
                    current.decoder = SessionDecoder::Handoff { drain };
                    if drain && current.waiting_for_audio {
                        current.resume()?;
                    }
                    start.send(position).map_err(|_| disconnected())?;
                }
                StreamEvent::Ready(ready) => {
                    let Replacement::Opening(reader) = switching.replacement else {
                        unreachable!()
                    };
                    let Some(mut replacement) =
                        self.open_stream_session(reader, ready, Some(switching.selection))?
                    else {
                        return Ok(None);
                    };
                    replacement.output.configure_dsp(&self.output_settings);
                    replacement.fill()?;
                    switching.replacement = Replacement::Primed(Box::new(replacement));
                }
            }
        }
        let current = self.session.as_ref().expect("stream switch has a session");
        if current.drains_handoff() && current.output.queued_frames() != 0 {
            return Ok(Some(switching));
        }
        if let Replacement::Primed(replacement) = switching.replacement {
            let id = self
                .state
                .current_track_id
                .clone()
                .expect("stream switch has a track");
            let previous = self.active_selection.replace(switching.selection);
            if let Err(error) = self.install(id, *replacement, self.play_when_ready) {
                self.active_selection = previous;
                return Err(error);
            }
            return Ok(None);
        }
        Ok(Some(switching))
    }

    fn open_stream_session(
        &mut self,
        reader: StreamReader,
        ready: streaming::Ready,
        _selection: Option<streaming::Selection>,
    ) -> CoreResult<Option<Session>> {
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        let spatial = !matches!(ready.output, streaming::StreamOutput::Pcm);
        let output = match ready.output {
            streaming::StreamOutput::Pcm => {
                if let Some(mut pcm) = self
                    .reusable_pcm
                    .take()
                    .filter(|pcm| pcm.matches_format(ready.format, &self.output_settings))
                {
                    pcm.reset(self.state.volume);
                    Ok(output::Output::Pcm(pcm))
                } else {
                    output::Output::open_stream(
                        ready.format,
                        streaming::StreamOutput::Pcm,
                        self.state.volume,
                        &self.wake,
                        &self.output_settings,
                    )
                }
            }
            #[cfg(target_os = "macos")]
            streaming::StreamOutput::Apple(description) => {
                if let Some(mut spatial) = self
                    .reusable_spatial
                    .take_if(|s| s.matches(&description, ready.format.sample_rate))
                {
                    spatial.reset(self.state.volume);
                    Ok(output::Output::System(spatial))
                } else {
                    output::Output::open_stream(
                        ready.format,
                        streaming::StreamOutput::Apple(description),
                        self.state.volume,
                        &self.wake,
                        &self.output_settings,
                    )
                }
            }
            #[cfg(target_os = "windows")]
            other => output::Output::open_stream(
                ready.format,
                other,
                self.state.volume,
                &self.wake,
                &self.output_settings,
            ),
        };
        let output = match output {
            Ok(output) => output,
            #[cfg(any(target_os = "windows", target_os = "macos"))]
            Err(_) if spatial => {
                let position = self.session.as_ref().map_or(ready.start, Session::position);
                let selection = _selection.expect("spatial streams have a rendition selection");
                self.retry_binaural(position, selection, Some(&reader))?;
                return Ok(None);
            }
            Err(error) => return Err(error),
        };
        let converter = self.take_converter(
            ready.format.sample_rate,
            output.sample_rate(),
            ready.format.channels,
        )?;
        Ok(Some(Session::from_stream_with_converter(
            reader,
            ready.format,
            ready.start,
            ready.sound_check_gain,
            output,
            converter,
        )))
    }

    #[cfg(any(target_os = "windows", target_os = "macos"))]
    fn retry_binaural(
        &mut self,
        position: Duration,
        selection: streaming::Selection,
        previous: Option<&StreamReader>,
    ) -> CoreResult<()> {
        let Source::Streaming(config) = &self.source else {
            unreachable!("System spatial audio requires a streaming source");
        };
        let id = self
            .state
            .current_track_id
            .clone()
            .expect("stream has a track");
        let selection = selection.binaural_fallback();
        let opening = streaming::open(
            config,
            &id,
            selection,
            StreamStartMode::Immediate(position),
            previous,
            self.wake.clone(),
        )?;
        self.install_opening(id, position, Some(selection), self.play_when_ready, opening);
        Ok(())
    }

    fn pump_session(&mut self) -> CoreResult<()> {
        let Some(session) = &mut self.session else {
            return Ok(());
        };
        let status = session.output.check_error();
        #[cfg(any(target_os = "windows", target_os = "macos"))]
        if status.is_err()
            && session.output.is_spatial()
            && let (Some(id), Some(selection)) =
                (self.state.current_track_id.clone(), self.active_selection)
        {
            // The selected endpoint can disappear after the spatial stream starts.
            let next = self
                .switching
                .as_ref()
                .map_or(selection, |switch| switch.selection);
            let position = session.position();
            return self.begin_stream(id, position, next.binaural_fallback(), self.play_when_ready);
        }
        status?;
        if !self.state.is_playing {
            return Ok(());
        }
        if session.holds_handoff() {
            self.state.is_buffering = true;
            return Ok(());
        }
        session.output.unpark()?;
        let joining = if self.switching.is_none()
            && session
                .output
                .matches_route(session.format, &self.output_settings)
            && let Some(next) = &mut self.next_track
        {
            match next.stage(session, self.settings.is_some_and(|s| s.sound_check)) {
                Ok(Some(max)) => {
                    next.transition.plan(session, max)?;
                    true
                }
                Ok(None) => false,
                Err(_) => {
                    // Speculative failures must never interrupt the current song.
                    self.next_track = None;
                    false
                }
            }
        } else {
            false
        };
        let mut transition = self
            .next_track
            .as_mut()
            .filter(|_| joining)
            .map(|next| &mut next.transition);
        session.refill_transition(transition.as_deref_mut())?;
        if let Some(t) = transition {
            t.bridge(session)?;
        }
        self.state.is_buffering = session.waiting_for_audio
            || session.drains_handoff() && session.output.queued_frames() == 0;
        self.state.position = session.position();
        if !session.in_handoff()
            && session.eof
            && session.offset == session.pending.len()
            && (session.output.queued_frames() == 0
                || joining && session.output.played_frames() >= session.submitted_frames)
        {
            if !joining || session.output.queued_frames() == 0 {
                session.output.pause()?;
            }
            self.state.is_playing = false;
            self.play_when_ready = false;
            self.state.finished = true;
            self.switching = None;
        }
        Ok(())
    }
}

impl StreamFormat {
    pub(crate) fn matches(self, preference: PlaybackPreference) -> bool {
        match preference {
            PlaybackPreference::Automatic => true,
            PlaybackPreference::Stereo => {
                self.channels <= 2 && self.quality != Some(AudioQuality::DolbyAtmos)
            }
            PlaybackPreference::Lossless => {
                matches!(self.quality, Some(AudioQuality::Lossless { .. }))
            }
            PlaybackPreference::HiResLossless => {
                matches!(self.quality, Some(AudioQuality::HiResLossless { .. }))
            }
            PlaybackPreference::DolbyAtmos => self.quality == Some(AudioQuality::DolbyAtmos),
        }
    }
}

enum Decoder {
    Standard(Box<decode::Decoder>),
    Atmos(Box<atmos::AtmosDecoder>),
}

impl Decoder {
    fn open(path: &Path) -> CoreResult<Self> {
        let metadata = path
            .metadata()
            .map_err(|error| CoreError::Playback(format!("Couldn't read media file: {error}")))?;
        if !metadata.is_file() {
            return Err(CoreError::Playback(
                "Media source must be a regular file".into(),
            ));
        }
        let extension = path
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or_default();
        if extension.eq_ignore_ascii_case("ec3") || extension.eq_ignore_ascii_case("eac3") {
            atmos::AtmosDecoder::open(path)
                .map(Box::new)
                .map(Self::Atmos)
        } else {
            decode::Decoder::open(path)
                .map(Box::new)
                .map(Self::Standard)
        }
    }

    fn format(&self) -> StreamFormat {
        match self {
            Self::Standard(decoder) => decoder.format(),
            Self::Atmos(decoder) => decoder.format(),
        }
    }

    fn read(&mut self) -> CoreResult<Option<Cow<'_, [f32]>>> {
        match self {
            Self::Standard(decoder) => Ok(decoder.read()?.map(Cow::Borrowed)),
            Self::Atmos(decoder) => Ok(decoder.read()?.map(Cow::Owned)),
        }
    }

    fn seek(&mut self, position: Duration) -> CoreResult<()> {
        match self {
            Self::Standard(decoder) => decoder.seek(position),
            Self::Atmos(decoder) => decoder.seek(position),
        }
    }
}

struct Session {
    decoder: SessionDecoder,
    format: StreamFormat,
    output: output::Output,
    sound_check_gain: f32,
    start: Duration,
    submitted_frames: u64,
    eof: bool,
    waiting_for_audio: bool,
    pending: Vec<f32>,
    offset: usize,
    converter: Option<resample::RateConverter>,
}

enum SessionDecoder {
    Local(Decoder),
    Streaming(StreamReader),
    Handoff { drain: bool },
}

impl Session {
    fn seek_local_in_place(
        &mut self,
        position: Duration,
        volume: u8,
        settings: Option<PlaybackSettings>,
    ) -> CoreResult<bool> {
        let SessionDecoder::Local(decoder) = &mut self.decoder else {
            return Ok(false);
        };
        let pcm = match &mut self.output {
            output::Output::Pcm(pcm) if pcm.check_error().is_ok() => pcm,
            _ => return Ok(false),
        };
        let start = if self.format.duration.is_zero() {
            position
        } else {
            position.min(self.format.duration)
        };
        let eof = !start.is_zero() && start == self.format.duration;
        if !eof {
            decoder.seek(start)?;
        }
        pcm.reset(volume);
        let gain = self.gain(volume, settings);
        self.output.set_gain(gain);
        if let Some(converter) = &mut self.converter {
            converter.reset();
        }
        self.start = start;
        self.submitted_frames = 0;
        self.eof = eof;
        self.waiting_for_audio = false;
        self.pending.clear();
        self.offset = 0;
        self.fill()?;
        Ok(true)
    }

    fn resume(&mut self) -> CoreResult<()> {
        // A paused handoff has already committed to the held playhead.
        if self.holds_handoff() {
            return Ok(());
        }
        // Short streams must play their tail even when it cannot fill the reserve.
        let reserve = self.output.start_reserve();
        if !self.waiting_for_audio
            || self.eof
            || self.drains_handoff()
            || self.output.queued_frames() >= reserve
            || (!self.output.ready_for_more() && self.output.queued_frames() > 0)
        {
            self.output.resume()?;
            self.waiting_for_audio = false;
        }
        Ok(())
    }

    #[cfg(test)]
    fn refill_playing(&mut self) -> CoreResult<()> {
        self.refill_transition(None)
    }

    fn refill_transition(
        &mut self,
        transition: Option<&mut transition::Transition>,
    ) -> CoreResult<()> {
        if !self.waiting_for_audio
            && !self.eof
            && self.reader().is_some()
            && self.output.queued_frames() == 0
        {
            self.output.pause()?;
            self.waiting_for_audio = true;
        }
        self.fill_transition(transition)?;
        if self.waiting_for_audio && !self.in_handoff() {
            self.resume()?;
        }
        Ok(())
    }

    fn reader(&self) -> Option<&StreamReader> {
        match &self.decoder {
            SessionDecoder::Streaming(reader) => Some(reader),
            _ => None,
        }
    }

    fn in_handoff(&self) -> bool {
        matches!(self.decoder, SessionDecoder::Handoff { .. })
    }

    fn drains_handoff(&self) -> bool {
        matches!(self.decoder, SessionDecoder::Handoff { drain: true })
    }

    fn holds_handoff(&self) -> bool {
        matches!(self.decoder, SessionDecoder::Handoff { drain: false })
    }

    fn frame_position(&self, frames: u64) -> Duration {
        let elapsed = self.start
            + Duration::from_secs_f64(frames as f64 / f64::from(self.output.sample_rate()));
        if self.format.duration.is_zero() {
            elapsed
        } else {
            elapsed.min(self.format.duration)
        }
    }

    fn position(&self) -> Duration {
        self.frame_position(self.output.played_frames())
    }

    fn buffered_end(&self) -> Duration {
        self.frame_position(self.submitted_frames)
    }

    fn gain(&self, volume: u8, settings: Option<PlaybackSettings>) -> f32 {
        let normalization = if settings.is_some_and(|settings| settings.sound_check) {
            self.sound_check_gain
        } else {
            1.0
        };
        f32::from(volume) / 100.0 * normalization
    }

    fn open_local(
        mut decoder: Decoder,
        position: Duration,
        volume: u8,
        wake: &WorkerWake,
        settings: &cortland_core::OutputDspSettings,
    ) -> CoreResult<Self> {
        let format = decoder.format();
        let start = if format.duration.is_zero() {
            position
        } else {
            position.min(format.duration)
        };
        if !start.is_zero() && start != format.duration {
            decoder.seek(start)?;
        }
        Self::open(
            SessionDecoder::Local(decoder),
            format,
            start,
            !start.is_zero() && start == format.duration,
            output::Output::open_stream(
                format,
                streaming::StreamOutput::Pcm,
                volume,
                wake,
                settings,
            )?,
        )
    }

    fn from_stream_with_converter(
        reader: StreamReader,
        format: StreamFormat,
        start: Duration,
        sound_check_gain: f32,
        output: output::Output,
        converter: Option<resample::RateConverter>,
    ) -> Self {
        Self {
            decoder: SessionDecoder::Streaming(reader),
            format,
            sound_check_gain,
            output,
            start,
            submitted_frames: 0,
            eof: false,
            waiting_for_audio: true,
            pending: Vec::new(),
            offset: 0,
            converter,
        }
    }

    fn open(
        decoder: SessionDecoder,
        format: StreamFormat,
        start: Duration,
        eof: bool,
        output: output::Output,
    ) -> CoreResult<Self> {
        let converter = resample::RateConverter::new(
            format.sample_rate,
            output.sample_rate(),
            format.channels,
        )?;
        Ok(Self {
            decoder,
            format,
            output,
            sound_check_gain: 1.0,
            start,
            submitted_frames: 0,
            eof,
            waiting_for_audio: false,
            pending: Vec::new(),
            offset: 0,
            converter,
        })
    }

    fn fill(&mut self) -> CoreResult<()> {
        self.fill_transition(None)
    }

    fn fill_transition(
        &mut self,
        mut transition: Option<&mut transition::Transition>,
    ) -> CoreResult<()> {
        if self.in_handoff() {
            return Ok(());
        }
        let format = self.format;
        let target = self.output.refill_target();
        let channels = usize::from(format.channels);
        // Yield between blocks even if a slow decoder cannot fill the queue.
        for _ in 0..32 {
            if self.output.queued_frames() >= target || !self.output.ready_for_more() {
                break;
            }
            if self.offset == self.pending.len() {
                if self.eof {
                    break;
                }
                let next = match &mut self.decoder {
                    SessionDecoder::Local(decoder) => decoder.read()?,
                    SessionDecoder::Streaming(reader) => match reader.read()? {
                        streaming::Packet::Audio(next) => Some(Cow::Owned(next)),
                        #[cfg(target_os = "macos")]
                        streaming::Packet::Spatial(packet) => {
                            let frames = packet
                                .frames
                                .saturating_sub(packet.trim_start)
                                .saturating_sub(packet.trim_end);
                            if self.output.push_spatial(packet)? {
                                self.waiting_for_audio = true;
                            }
                            self.submitted_frames += u64::from(frames);
                            continue;
                        }
                        streaming::Packet::Pending => break,
                        streaming::Packet::End => None,
                    },
                    SessionDecoder::Handoff { .. } => unreachable!("handoff output has no decoder"),
                };
                let Some(next) = next else {
                    self.eof = true;
                    self.output.set_draining(true);
                    match &mut self.converter {
                        Some(converter) => converter.finish(&mut self.pending)?,
                        None => break,
                    }
                    self.offset = 0;
                    continue;
                };
                if next.is_empty() || !next.len().is_multiple_of(channels) {
                    return Err(CoreError::Playback(
                        "Decoder returned an invalid PCM packet".into(),
                    ));
                }
                match (&mut self.converter, next) {
                    (Some(converter), next) => converter.convert(&next, &mut self.pending)?,
                    (None, Cow::Owned(next)) => self.pending = next,
                    (None, Cow::Borrowed(next)) => {
                        self.pending.clear();
                        self.pending.extend_from_slice(next);
                    }
                }
                self.offset = 0;
            }
            let queue_room = target.saturating_sub(self.output.queued_frames()) * channels;
            let end = self.pending.len().min(self.offset + queue_room);
            if end > self.offset {
                if self.eof
                    && let Some(t) = &mut transition
                {
                    let left = (self.pending.len() - self.offset) / channels;
                    t.mix(&mut self.pending[self.offset..end], left);
                }
                self.output.push(&mut self.pending[self.offset..end])?;
                self.submitted_frames += ((end - self.offset) / channels) as u64;
                self.offset = end;
            }
        }
        Ok(())
    }
}

fn disconnected() -> CoreError {
    CoreError::Playback("Native audio worker disconnected".into())
}

pub(crate) fn spatial_route() -> bool {
    #[cfg(target_os = "macos")]
    return macos::spatial_route();
    #[cfg(target_os = "windows")]
    return windows::spatial_route();
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    false
}
