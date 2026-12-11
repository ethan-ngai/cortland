use cortland_audio::native::{MediaLibrary, NativePlaybackEngine, parse_preference};
use cortland_audio::streaming::{StreamConfig, sign_in};
use cortland_core::{
    AudioQuality, CoreError, CoreResult, PcmRate, PlaybackEngine, PlaybackPreference, PlaybackState,
};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};
use std::{
    env,
    io::{self, BufRead, Write},
    process::ExitCode,
    time::Duration,
};

const MAX_REQUEST_BYTES: usize = 64 * 1024;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    id: u64,
    method: String,
    #[serde(default, deserialize_with = "object_params")]
    params: Params,
}

#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Params {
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

fn read_request(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Option<bool>> {
    line.clear();
    let mut oversized = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok((oversized || !line.is_empty()).then_some(oversized));
        }

        let newline = chunk.iter().position(|byte| *byte == b'\n');
        let end = newline.unwrap_or(chunk.len());
        if !oversized {
            oversized = line.len() + end > MAX_REQUEST_BYTES;
            if !oversized {
                line.extend_from_slice(&chunk[..end]);
            }
        }
        input.consume(end + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(Some(oversized));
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
    Hello(Value),
    State {
        duration: u64,
        pcm_rate: Option<PcmRate>,
        position: u64,
        quality: Option<Quality>,
        status: &'static str,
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

fn execute(engine: &mut NativePlaybackEngine, request: Request) -> Result<Payload, Failure> {
    let Params {
        track_id,
        position,
        quality,
        percent,
    } = request.params;
    match (
        request.method.as_str(),
        track_id,
        position,
        quality,
        percent,
    ) {
        ("hello", None, None, None, None) => {
            return Ok(Payload::Hello(json!({
                "protocolVersion": 1,
                "coreVersion": env!("CARGO_PKG_VERSION"),
                "formats": engine.supported_preferences().iter().map(preference_name).collect::<Vec<_>>(),
                "liveRadio": false
            })));
        }
        ("state", None, None, None, None) => return Ok(state_payload(engine.refresh()?)),
        ("play", Some(track_id), position, quality, None) if !track_id.trim().is_empty() => {
            let preference = parse_preference(quality.as_deref().unwrap_or("automatic"))
                .map_err(|_| Failure::INVALID)?;
            engine.play_at_with_preference(
                &track_id,
                Duration::from_millis(position.unwrap_or(0)),
                preference,
            )?;
        }
        ("pause", None, None, None, None) => engine.pause()?,
        ("resume", None, None, None, None) => engine.resume()?,
        ("stop", None, None, None, None) => engine.stop()?,
        ("seek", None, Some(position), None, None) => {
            engine.seek(Duration::from_millis(position))?;
        }
        ("volume", None, None, None, Some(percent)) if (0.0..=100.0).contains(&percent) => {
            engine.set_volume(percent.round() as u8)?;
        }
        ("hello" | "state" | "play" | "pause" | "resume" | "stop" | "seek" | "volume", ..) => {
            return Err(Failure::INVALID);
        }
        _ => return Err(Failure::UNSUPPORTED),
    }

    // Each command already updates the engine snapshot. State polls report asynchronous failures.
    Ok(state_payload(engine.state()))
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
        duration: u64::try_from(state.duration.as_millis()).unwrap_or(u64::MAX),
        pcm_rate: state.pcm_rate,
        position: u64::try_from(state.position.as_millis()).unwrap_or(u64::MAX),
        quality,
        status,
        track_id: state.current_track_id,
        volume: state.volume,
    }
}

fn failure_reply(id: Option<u64>, failure: Failure) -> Reply {
    Reply::Failure(
        json!({"id": id, "ok": false, "error": {"code": failure.code, "message": failure.message}}),
    )
}

fn serve(
    mut input: impl BufRead,
    mut output: impl Write,
    mut engine: NativePlaybackEngine,
) -> io::Result<()> {
    let mut line = Vec::new();
    let mut response = Vec::new();
    while let Some(oversized) = read_request(&mut input, &mut line)? {
        let reply = if oversized {
            failure_reply(
                None,
                Failure {
                    code: "invalid",
                    message: "Request exceeds 64 KiB",
                },
            )
        } else {
            match parse_request(&line) {
                Ok(request) => {
                    let id = request.id;
                    match execute(&mut engine, request) {
                        Ok(result) => Reply::Success {
                            id,
                            ok: true,
                            result,
                        },
                        Err(failure) => failure_reply(Some(id), failure),
                    }
                }
                Err(id) => failure_reply(id, Failure::INVALID),
            }
        };
        response.clear();
        serde_json::to_writer(&mut response, &reply)?;
        response.push(b'\n');
        output.write_all(&response)?;
        output.flush()?;
    }
    Ok(())
}

fn run() -> CoreResult<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let result = match args.as_slice() {
        [mode, manifest] if mode == "serve" => {
            let engine = NativePlaybackEngine::new(MediaLibrary::from_manifest(manifest)?)?;
            serve(io::stdin().lock(), io::stdout().lock(), engine)
        }
        [mode, helper, runtime, profile] if mode == "stream" => {
            let config = StreamConfig::new(
                helper.into(),
                runtime.into(),
                profile.into(),
                env::var("CORTLAND_APPLE_STOREFRONT").ok(),
            )?;
            let engine = NativePlaybackEngine::stream(config)?;
            serve(io::stdin().lock(), io::stdout().lock(), engine)
        }
        [mode, helper, runtime, profile] if mode == "auth" => {
            sign_in(helper.into(), runtime.into(), profile.into())?;
            eprintln!("Apple Music profile connected.");
            return Ok(());
        }
        _ => {
            return Err(CoreError::Playback(
                "Usage: cortland-audio serve <manifest-path> | <auth|stream> <native-helper> <runtime-dir> <profile-dir>".into(),
            ));
        }
    };
    result.map_err(|error| CoreError::Playback(format!("Stdio playback service failed: {error}")))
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
