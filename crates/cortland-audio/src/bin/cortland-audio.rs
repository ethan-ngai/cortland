#[cfg(legacy_account)]
#[path = "cortland-audio/account.rs"]
mod account;
#[path = "cortland-audio/outputs.rs"]
mod outputs;
#[path = "cortland-audio/radio.rs"]
mod radio;
#[path = "cortland-audio/server.rs"]
mod server;
#[cfg(legacy_account)]
use account::Account;
use cortland_audio::native::{NativePlaybackEngine, OutputStats, SourceFormat, parse_preference};
use cortland_audio::streaming::StreamConfig;
use cortland_core::{
    AudioQuality, CoreError, CoreResult, PcmRate, PlaybackEngine, PlaybackPreference, PlaybackState,
};
use radio::Radio;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufReader},
    process::ExitCode,
    sync::Arc,
    time::Duration,
};

#[cfg(test)]
use cortland_native::protocol::MAX_REQUEST_BYTES;
use cortland_native::protocol::read_request;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    method: String,
    #[serde(default, deserialize_with = "object_params")]
    params: Params,
}

#[derive(Debug, Default, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Params {
    #[serde(default, deserialize_with = "present")]
    device_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    exclusive: Option<bool>,
    #[serde(default, deserialize_with = "present")]
    next_track_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    station_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    track_id: Option<String>,
    #[serde(default, deserialize_with = "present")]
    position: Option<u64>,
    #[serde(default, deserialize_with = "present")]
    quality: Option<String>,
    #[serde(default, deserialize_with = "present")]
    percent: Option<f64>,
}

// Derived struct deserialization also accepts positional arrays. The protocol
// requires an object, including for commands with no parameters.
fn object_params<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Params, D::Error> {
    struct Object;
    impl<'de> serde::de::Visitor<'de> for Object {
        type Value = Params;

        fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            formatter.write_str("a parameters object")
        }

        fn visit_map<A: serde::de::MapAccess<'de>>(self, map: A) -> Result<Params, A::Error> {
            Params::deserialize(serde::de::value::MapAccessDeserializer::new(map))
        }
    }
    deserializer.deserialize_map(Object)
}

fn present<'de, T: Deserialize<'de>, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<Option<T>, D::Error> {
    T::deserialize(deserializer).map(Some)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Failure {
    code: &'static str,
    message: &'static str,
}

impl Failure {
    const INVALID: Self = Self {
        code: "invalid",
        message: "Invalid request or parameters",
    };
    const UNSUPPORTED: Self = Self {
        code: "unsupported",
        message: "Unsupported method",
    };
}

impl From<CoreError> for Failure {
    fn from(error: CoreError) -> Self {
        // Backend errors can include private paths and device diagnostics.
        Self {
            code: if matches!(error, CoreError::AuthRequired(_)) {
                "signIn"
            } else {
                "unavailable"
            },
            message: match error {
                CoreError::AuthRequired(_) => "An authenticated Apple Music session is required",
                CoreError::NotFound(_) => "Track is unavailable",
                CoreError::Unavailable(_) => "Requested playback capability is unavailable",
                _ => "Playback operation failed",
            },
        }
    }
}

fn parse_request(line: &[u8]) -> Result<Request, Option<u64>> {
    if !line.trim_ascii_start().starts_with(b"{") {
        return Err(None);
    }
    match serde_json::from_slice::<Request>(line) {
        Ok(request) if request.id > 0 => Ok(request),
        Ok(_) => Err(None),
        // Recover the correlation ID only on errors, including duplicate fields.
        Err(_) => {
            let value: Value = serde_json::from_slice(line).map_err(|_| None)?;
            Err(value.get("id").and_then(Value::as_u64).filter(|id| *id > 0))
        }
    }
}

fn preference_name(value: &PlaybackPreference) -> &'static str {
    match value {
        PlaybackPreference::Automatic => "automatic",
        PlaybackPreference::Stereo => "stereo",
        PlaybackPreference::Lossless => "lossless",
        PlaybackPreference::HiResLossless => "hires",
        PlaybackPreference::DolbyAtmos => "atmos",
    }
}

// State is polled frequently. Serialize its fields directly instead of
// building a JSON tree and copying it again into the response envelope.
#[derive(Serialize)]
#[serde(untagged)]
enum Reply {
    Success { id: u64, ok: bool, result: Payload },
    Failure(Value),
}

#[derive(Serialize)]
#[serde(untagged, rename_all_fields = "camelCase")]
enum Payload {
    Data(Value),
    State {
        #[serde(skip_serializing_if = "std::ops::Not::not")]
        live: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        format: Option<SourceFormat>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_rate: Option<u32>,
        #[serde(skip_serializing_if = "Option::is_none")]
        output_stats: Option<OutputStats>,
        duration: u64,
        pcm_rate: Option<PcmRate>,
        position: u64,
        quality: Option<Quality>,
        status: &'static str,
        #[serde(skip_serializing_if = "Option::is_none")]
        error: Option<&'static str>,
        track_id: Option<String>,
        volume: u8,
    },
}

#[derive(Serialize)]
#[serde(
    tag = "mode",
    rename_all = "camelCase",
    rename_all_fields = "camelCase"
)]
enum Quality {
    Aac,
    Stereo,
    DolbyAudio,
    Atmos,
    Lossless {
        bits: Option<u8>,
        sample_rate: Option<u32>,
    },
    Hires {
        bits: Option<u8>,
        sample_rate: Option<u32>,
    },
}

fn idle() -> CoreResult<NativePlaybackEngine> {
    struct SignedOut;
    impl cortland_audio::native::MediaSource for SignedOut {
        fn resolve(&self, _: &str, _: PlaybackPreference) -> CoreResult<std::path::PathBuf> {
            Err(CoreError::AuthRequired("Sign in to Apple Music".into()))
        }
    }

    NativePlaybackEngine::new(SignedOut)
}

fn upload_snapshot(recording: cortland_native::cloud::Recording) -> Value {
    let resolved = cortland_native::cloud::ResolvedTags::resolve(None, None, Some(&recording));
    let lyrics = resolved.tags.lyrics.as_deref().map(|text| {
        cortland_apple::parse_upload_lyrics(text, recording.stream_duration().unwrap_or_default())
    });
    json!({"playback":recording, "libraryTags":recording.library_tags(), "stream":resolved.stream, "resolved":resolved, "parsedLyrics":lyrics})
}

enum Source {
    Local,
    Streaming(Arc<StreamConfig>),
    Disconnected,
}

struct Player {
    session: Option<cortland_apple::MusicSession>,
    outputs: outputs::Outputs,
    engine: NativePlaybackEngine,
    source: Source,
    #[cfg(legacy_account)]
    account: Option<Account>,
    preference: Option<PlaybackPreference>,
    prepared: Option<Radio>,
    live: bool,
    closed: bool,
    fault: Option<&'static str>,
}

impl Player {
    fn new(engine: NativePlaybackEngine) -> Self {
        Self {
            engine,
            source: Source::Local,
            session: None,
            outputs: Default::default(),
            preference: None,
            #[cfg(legacy_account)]
            account: None,
            prepared: None,
            live: false,
            closed: false,
            fault: None,
        }
    }

    fn streaming(config: StreamConfig) -> CoreResult<Self> {
        let mut player = Self::new(NativePlaybackEngine::stream(config.clone())?);
        player.source = Source::Streaming(Arc::new(config));
        Ok(player)
    }

    fn stream(&self) -> Option<&Arc<StreamConfig>> {
        match &self.source {
            Source::Streaming(stream) => Some(stream),
            Source::Local | Source::Disconnected => None,
        }
    }

    fn upload_session(&self) -> Result<&Arc<StreamConfig>, Failure> {
        match &self.source {
            Source::Streaming(stream) => Ok(stream),
            Source::Local => Err(Failure::UNSUPPORTED),
            Source::Disconnected => {
                Err(CoreError::AuthRequired("Apple Music disconnected".into()).into())
            }
        }
    }

    fn can_disconnect(&self) -> bool {
        !self.is_managed() && !matches!(self.source, Source::Local)
    }

    fn is_managed(&self) -> bool {
        #[cfg(legacy_account)]
        return self.account.is_some();
        #[cfg(not(legacy_account))]
        false
    }

    #[cfg(legacy_account)]
    fn managed(account: Account) -> CoreResult<Self> {
        let mut player = match account.stream_config()? {
            Some(config) => Self::streaming(config)?,
            None => Self::new(idle()?),
        };
        player.account = Some(account);
        Ok(player)
    }

    fn release(&mut self) -> Result<(), Failure> {
        let volume = self.engine.state().volume;
        let mut idle = idle()?;
        idle.set_volume(volume)?;
        self.outputs.restore(&mut idle)?;
        self.engine.stop()?;
        let previous = std::mem::replace(&mut self.engine, idle);
        self.session = None;
        self.source = Source::Disconnected;
        self.live = false;
        self.fault = None;
        self.prepared = None;
        previous.shutdown()?;
        Ok(())
    }

    #[cfg(legacy_account)]
    fn reopen(&mut self) -> Result<(), Failure> {
        let volume = self.engine.state().volume;
        let account = self.account.clone().ok_or(Failure::UNSUPPORTED)?;
        let mut player = Self::managed(account)?;
        player.engine.set_volume(volume)?;
        self.outputs.restore(&mut player.engine)?;
        player.outputs = std::mem::take(&mut self.outputs);
        player.preference = self.preference;
        *self = player;
        Ok(())
    }

    fn preference_for(
        &self,
        id: &str,
        requested: Option<PlaybackPreference>,
    ) -> Option<PlaybackPreference> {
        requested.or(self.preference).or_else(|| {
            (self.is_managed() && !cortland_core::Track::is_cloud_id(id))
                .then_some(PlaybackPreference::HiResLossless)
        })
    }

    fn execute(&mut self, request: Request) -> Result<Payload, Failure> {
        let mut params = request.params;
        if request.method == "setOutputDevice" {
            let id = params.device_id.take().ok_or(Failure::INVALID)?;
            let exclusive = params.exclusive.take().unwrap_or(false);
            if params != Params::default() {
                return Err(Failure::INVALID);
            }
            self.outputs.select(&mut self.engine, &id, exclusive)?;
            return Ok(Payload::Data(Value::Bool(true)));
        }
        if params.device_id.is_some() || params.exclusive.is_some() {
            return Err(Failure::INVALID);
        }
        let Params {
            track_id,
            position,
            quality,
            percent,
            station_id,
            next_track_id,
            ..
        } = params;
        let method = request.method.as_str();
        let quality = quality
            .as_deref()
            .map(parse_preference)
            .transpose()
            .map_err(|_| Failure::INVALID)?;
        if next_track_id.is_some() && method != "play" {
            return Err(Failure::INVALID);
        }
        let ack = || Payload::Data(json!(true));
        match (method, track_id, position, quality, percent, station_id) {
            ("hello", None, None, None, None, None) => {
                self.outputs.refresh(&self.engine);
                let mut formats: Vec<_> = self
                    .engine
                    .supported_preferences()
                    .iter()
                    .map(preference_name)
                    .collect();
                formats.extend(["alac", "aac"]);
                return Ok(Payload::Data(json!({
                    "protocol":1,"version":env!("CARGO_PKG_VERSION"),
                    "protocolVersion":1,"coreVersion":env!("CARGO_PKG_VERSION"),
                    "formats":formats,"liveRadio":true,"devices":self.outputs.ids(),
                    "capabilities":{
                        "setOutputDevice":true,
                        "uploadMetadata":self.stream().is_some(),
                        "probeUploadMetadata":self.stream().is_some(),
                        "uploadPlayback":self.stream().is_some(),
                        "catalogPlayback":self.stream().is_some_and(|s| s.has_catalog_provider()),
                        "managedAccount":self.is_managed(), "disconnect":self.can_disconnect()
                    }
                })));
            }
            ("disconnect", None, None, None, None, None) => {
                if !self.can_disconnect() {
                    return Err(Failure::UNSUPPORTED);
                }
                self.release()?;
                self.preference = None;
                return Ok(ack());
            }
            ("uploadMetadata", Some(id), None, None, None, None)
                if cortland_core::Track::is_cloud_id(&id) =>
            {
                let result = self
                    .upload_session()?
                    .cloud_library()
                    .cached(&id)
                    .map(upload_snapshot);
                return Ok(Payload::Data(result.unwrap_or(Value::Null)));
            }
            ("devices", None, None, None, None, None) => {
                self.outputs.refresh(&self.engine);
                return Ok(Payload::Data(self.outputs.list()));
            }
            ("close", None, None, None, None, None) => {
                self.closed = true;
                return Ok(ack());
            }
            #[cfg(not(legacy_account))]
            ("doctor" | "session" | "logout" | "auth" | "setup", None, None, None, None, None) => {
                return Err(Failure::UNSUPPORTED);
            }
            #[cfg(legacy_account)]
            ("doctor" | "session" | "logout", None, None, None, None, None) => {
                if method == "logout" {
                    if !self.is_managed() {
                        return Err(Failure::UNSUPPORTED);
                    }
                    self.release()?;
                }
                let account = self.account.as_ref().ok_or(Failure::UNSUPPORTED)?;
                match method {
                    "doctor" => return Ok(account.doctor()),
                    "session" => return account.session(),
                    _ => account.logout()?,
                }
                return Ok(ack());
            }
            ("state", None, None, None, None, None) => {
                if let Err(error) = self.engine.refresh() {
                    let failure = Failure::from(error);
                    if !self.is_managed() {
                        return Err(failure);
                    }
                    self.fault = Some(failure.code);
                }
            }
            ("quality", None, None, Some(q), None, None) => {
                self.preference = Some(q);
                return Ok(ack());
            }
            ("play", Some(id), position, quality, None, None) if !id.trim().is_empty() => {
                let preference = self.preference_for(&id, quality).unwrap_or_default();
                if next_track_id
                    .as_ref()
                    .is_some_and(|id| id.trim().is_empty())
                {
                    return Err(Failure::INVALID);
                }
                self.engine.play_at_with_preference(
                    &id,
                    Duration::from_millis(position.unwrap_or(0)),
                    preference,
                )?;
                self.live = false;
                if let Some(id) = next_track_id.filter(|next| next != &id) {
                    let next = self.preference_for(&id, quality).unwrap_or_default();
                    self.engine.hint_next(id, next);
                }
            }
            ("prepareRadio" | "playRadio", None, None, None, None, Some(id))
                if id.starts_with("ra.") =>
            {
                if !self.prepared.as_ref().is_some_and(|r| r.matches(&id)) {
                    return Err(Failure::INVALID);
                }
                if method == "prepareRadio" {
                    return Ok(ack());
                }
                let radio = self.prepared.take().ok_or(Failure::INVALID)?;
                self.engine.play_prepared_broadcast(id, radio.reader)?;
                self.live = true;
            }
            ("pause", None, None, None, None, None) => self.engine.pause()?,
            ("resume", None, None, None, None, None) => self.engine.resume()?,
            ("stop", None, None, None, None, None) => {
                self.engine.stop()?;
                self.live = false;
                self.prepared = None;
            }
            ("seek", None, Some(position), quality, None, None) => {
                if self.live {
                    return Err(Failure::UNSUPPORTED);
                }
                let position = Duration::from_millis(position);
                let state = self.engine.state();
                if self.is_managed() && !state.duration.is_zero() && position >= state.duration {
                    return Err(Failure::INVALID);
                }
                let Some(id) = state.current_track_id.as_deref() else {
                    return Ok(state_payload(state));
                };
                if let Some(preference) = self.preference_for(id, quality) {
                    self.engine.seek_with_preference(position, preference)?;
                } else {
                    self.engine.seek(position)?;
                }
            }
            ("volume", None, None, None, Some(percent), None)
                if (0.0..=100.0).contains(&percent) =>
            {
                self.engine.set_volume(percent.round() as u8)?
            }
            (
                "hello" | "disconnect" | "uploadMetadata" | "devices" | "close" | "doctor"
                | "setup" | "session" | "auth" | "logout" | "state" | "quality" | "play"
                | "prepareRadio" | "playRadio" | "pause" | "resume" | "stop" | "seek" | "volume",
                ..,
            ) => return Err(Failure::INVALID),
            _ => return Err(Failure::UNSUPPORTED),
        }
        if matches!(method, "play" | "playRadio" | "stop" | "seek") {
            self.fault = None;
        }
        if self.is_managed() && matches!(method, "pause" | "resume" | "stop" | "volume") {
            return Ok(ack());
        }
        let mut payload = state_payload(self.engine.state());
        if let Payload::State {
            live,
            format,
            output_rate,
            pcm_rate,
            output_stats,
            status,
            error,
            ..
        } = &mut payload
        {
            if let Some(code) = self.fault {
                *status = "error";
                *error = Some(code);
            }
            *format = self.engine.source_format();
            *output_rate = pcm_rate.map(|r| r.output_hz);
            *output_stats = self.engine.output_stats();
            *live = self.live;
        }
        Ok(payload)
    }
}

fn state_payload(state: PlaybackState) -> Payload {
    let status = if state.is_buffering {
        "buffering"
    } else if state.is_playing {
        "playing"
    } else if state.finished {
        "ended"
    } else if state.current_track_id.is_some() {
        "paused"
    } else {
        "idle"
    };
    let quality = state.active_quality.map(|quality| match quality {
        AudioQuality::Aac256 => Quality::Aac,
        AudioQuality::LossyStereo => Quality::Stereo,
        AudioQuality::DolbyAudio => Quality::DolbyAudio,
        AudioQuality::DolbyAtmos => Quality::Atmos,
        AudioQuality::Lossless {
            sample_rate_hz,
            bit_depth,
        } => Quality::Lossless {
            bits: bit_depth,
            sample_rate: sample_rate_hz,
        },
        AudioQuality::HiResLossless {
            sample_rate_hz,
            bit_depth,
        } => Quality::Hires {
            bits: bit_depth,
            sample_rate: sample_rate_hz,
        },
    });

    Payload::State {
        live: false,
        format: None,
        output_rate: None,
        output_stats: None,
        duration: u64::try_from(state.duration.as_millis()).unwrap_or(u64::MAX),
        pcm_rate: state.pcm_rate,
        position: u64::try_from(state.position.as_millis()).unwrap_or(u64::MAX),
        quality,
        status,
        error: None,
        track_id: state.current_track_id,
        volume: state.volume,
    }
}

fn failure_reply(id: Option<u64>, failure: Failure) -> Reply {
    Reply::Failure(
        json!({"id": id, "ok": false, "error": {"code": failure.code, "message": failure.message}}),
    )
}

fn serve(player: Player) -> CoreResult<()> {
    #[cfg(all(target_os = "macos", feature = "rust-spatial"))]
    if (player.is_managed() || player.stream().is_some_and(|s| s.has_catalog_provider()))
        && env::var("CORTLAND_ATMOS_OUTPUT").as_deref() == Ok("system")
        && !cortland_platform::spatial::prepare_joc_decoder()
    {
        eprintln!("System JOC decoder unavailable. Using binaural Atmos output.");
    }
    server::serve(BufReader::new(io::stdin()), io::stdout().lock(), player)
        .map_err(|error| CoreError::Playback(format!("Stdio playback service failed: {error}")))
}

fn run() -> CoreResult<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    match args.as_slice() {
        [mode, manifest] if mode == "serve" => {
            let engine = NativePlaybackEngine::new(
                cortland_audio::native::MediaLibrary::from_manifest(manifest)?,
            )?;
            serve(Player::new(engine))
        }
        #[cfg(profile_tokens)]
        [mode, profile] if mode == "uploads" => {
            let config = StreamConfig::uploads_from_profile(std::path::Path::new(profile))?;
            serve(Player::streaming(config)?)
        }
        [mode] if mode == "--token-session" => {
            let session = cortland_apple::MusicSession::from_environment()?;
            let mut player = Player::streaming(StreamConfig::uploads(session.tokens()))?;
            player.session = Some(session);
            serve(player)
        }
        #[cfg(not(legacy_account))]
        _ => Err(CoreError::Settings(
            #[cfg(not(profile_tokens))]
            "Usage: cortland-audio --token-session | serve <manifest-path>".into(),
            #[cfg(profile_tokens)]
            "Usage: cortland-audio --token-session | serve <manifest-path> | uploads <profile-dir>"
                .into(),
        )),
        #[cfg(legacy_account)]
        _ => run_profile(&args),
    }
}

#[cfg(legacy_account)]
fn run_profile(args: &[std::ffi::OsString]) -> CoreResult<()> {
    use cortland_audio::streaming::sign_in;
    match args {
        [mode, bundle, data] if mode == "core" => {
            let account = Account::new(bundle.as_ref(), data.as_ref());
            serve(Player::managed(account)?)
        }
        [mode, helper, runtime, profile] if mode == "stream" => {
            let config = StreamConfig::new(
                helper.into(),
                runtime.into(),
                profile.into(),
                env::var("CORTLAND_APPLE_STOREFRONT").ok(),
            )?;
            serve(Player::streaming(config)?)
        }
        [mode, helper, runtime, profile] if mode == "auth" => {
            sign_in(helper.into(), runtime.into(), profile.into())?;
            eprintln!("Apple Music profile connected.");
            Ok(())
        }
        _ => Err(CoreError::Playback(
                "Usage: cortland-audio --token-session | core <bundle-dir> <data-dir> | serve <manifest-path> | uploads <profile-dir> | <auth|stream> <native-helper> <runtime-dir> <profile-dir>".into(),
            )),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{BufReader, Cursor};

    #[cfg(legacy_account)]
    #[test]
    fn managed_catalog_default_does_not_force_hires_on_uploads() {
        use std::path::Path;
        let mut player = Player::new(idle().unwrap());
        player.account = Some(Account::new(Path::new("bundle"), Path::new("data")));
        assert_eq!(
            player.preference_for("42", None),
            Some(PlaybackPreference::HiResLossless)
        );
        assert_eq!(player.preference_for("i.test", None), None);
        player.preference = Some(PlaybackPreference::Stereo);
        assert_eq!(
            player.preference_for("i.test", None),
            Some(PlaybackPreference::Stereo)
        );
        assert_eq!(
            player.preference_for("i.test", Some(PlaybackPreference::Lossless)),
            Some(PlaybackPreference::Lossless)
        );
    }

    #[test]
    fn reports_buffering_while_playback_is_waiting_for_audio() {
        let state = PlaybackState {
            is_playing: true,
            is_buffering: true,
            ..PlaybackState::default()
        };
        assert_eq!(
            serde_json::to_value(state_payload(state)).unwrap()["status"],
            "buffering"
        );
    }

    #[test]
    fn state_replies_preserve_wire_fields_and_nullable_quality_details() {
        for (quality, expected) in [
            (None, Value::Null),
            (Some(AudioQuality::Aac256), json!({"mode":"aac"})),
            (Some(AudioQuality::DolbyAudio), json!({"mode":"dolbyAudio"})),
            (Some(AudioQuality::LossyStereo), json!({"mode":"stereo"})),
            (Some(AudioQuality::DolbyAtmos), json!({"mode":"atmos"})),
            (
                Some(AudioQuality::Lossless {
                    sample_rate_hz: None,
                    bit_depth: None,
                }),
                json!({"mode":"lossless","bits":null,"sampleRate":null}),
            ),
            (
                Some(AudioQuality::HiResLossless {
                    sample_rate_hz: Some(96000),
                    bit_depth: Some(24),
                }),
                json!({"mode":"hires","bits":24,"sampleRate":96000}),
            ),
        ] {
            let state = PlaybackState {
                current_track_id: Some("id".into()),
                volume: 84,
                position: Duration::from_millis(170),
                duration: Duration::MAX,
                active_quality: quality,
                pcm_rate: Some(PcmRate {
                    source_hz: 44100,
                    output_hz: 48000,
                }),
                ..PlaybackState::default()
            };
            let reply = Reply::Success {
                id: 1,
                ok: true,
                result: state_payload(state),
            };
            assert_eq!(
                serde_json::to_value(reply).unwrap(),
                json!({
                    "id":1,"ok":true,"result":{
                        "status":"paused","trackId":"id","volume":84,"position":170,"duration":u64::MAX,
                        "quality":expected,"pcmRate":{"sourceHz":44100,"outputHz":48000}
                    }
                })
            );
        }
    }

    #[test]
    fn rejects_invalid_envelopes_and_recovers_valid_ids() {
        assert_eq!(
            parse_request(br#"{"id":0,"method":"hello"}"#).unwrap_err(),
            None
        );
        assert_eq!(
            parse_request(br#"{"id":1,"method":"play","params":[]}"#).unwrap_err(),
            Some(1)
        );
        assert_eq!(
            parse_request(br#"{"id":2,"method":"seek","params":{"position":null}}"#).unwrap_err(),
            Some(2)
        );
        assert_eq!(
            parse_request(br#"{"id":3,"method":"seek","params":{"position":1,"position":2}}"#)
                .unwrap_err(),
            Some(3)
        );
        assert_eq!(
            parse_request(br#"{"id":4,"method":"state","extra":true}"#).unwrap_err(),
            Some(4)
        );
        assert!(parse_request(br#"{"id":5,"method":"hello"}"#).is_ok());
        assert_eq!(parse_request(br#"[6,"state",{}]"#).unwrap_err(), None);
        assert_eq!(
            parse_request(br#"{"id":7,"id":8,"method":"state"}"#).unwrap_err(),
            Some(8)
        );
        assert_eq!(
            parse_request(br#"{"id":9,"params":[ "a",1,"stereo",10 ],"method":"play"}"#)
                .unwrap_err(),
            Some(9)
        );
        let request =
            parse_request(br#"  {"id":10,"method":"seek","params":{"position":17}}"#).unwrap();
        assert_eq!(request.params.position, Some(17));
    }

    #[test]
    fn discards_oversized_lines_and_reads_final_unterminated_request() {
        let mut bytes = vec![b' '; MAX_REQUEST_BYTES + 1];
        bytes.extend_from_slice(b"\n{}");
        let mut reader = BufReader::with_capacity(7, Cursor::new(bytes));
        let mut line = Vec::new();
        assert_eq!(read_request(&mut reader, &mut line).unwrap(), Some(true));
        assert!(line.len() <= MAX_REQUEST_BYTES);
        assert_eq!(read_request(&mut reader, &mut line).unwrap(), Some(false));
        assert_eq!(line, b"{}");
        assert_eq!(read_request(&mut reader, &mut line).unwrap(), None);
    }
}
