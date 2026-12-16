//! One owner serializes playback and replies. Account changes, radio lookups
//! and explicit upload probes each have at most one background worker.
use super::PlaybackEngine;
use super::{
    Failure, Params, Payload, Player, Radio, Reply, Request, failure_reply, parse_request,
    read_request,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::{
    io::{self, BufRead, Write},
    sync::mpsc::{self, SyncSender},
    thread,
};

enum Event {
    Request(Request),
    Invalid(Option<u64>),
    End(io::Result<()>),
    #[cfg(legacy_account)]
    Account {
        id: u64,
        auth: bool,
        result: Result<(), Failure>,
    },
    Probe {
        id: u64,
        result: Result<serde_json::Value, Failure>,
    },
    Station {
        request: Request,
        result: Result<Radio, Failure>,
    },
}

fn read(mut input: impl BufRead, tx: SyncSender<Event>) -> io::Result<()> {
    let mut line = Vec::new();
    while let Some(oversized) = read_request(&mut input, &mut line)? {
        let event = if oversized {
            Event::Invalid(None)
        } else {
            match parse_request(&line) {
                Ok(request) => Event::Request(request),
                Err(id) => Event::Invalid(id),
            }
        };
        if tx.send(event).is_err() {
            break;
        }
    }
    Ok(())
}

#[cfg(legacy_account)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum AccountJob {
    Setup,
    Auth,
}

struct Jobs {
    #[cfg(legacy_account)]
    account: Option<AccountJob>,
    probe: Option<Arc<AtomicBool>>,
    radio: bool,
    discard_station: bool,
    #[cfg(legacy_account)]
    cancel: Arc<AtomicBool>,
    tx: SyncSender<Event>,
}

impl Drop for Jobs {
    fn drop(&mut self) {
        self.cancel_probe();
        #[cfg(legacy_account)]
        self.cancel.store(true, Ordering::Release);
    }
}

const BUSY: Failure = Failure {
    code: "busy",
    message: "A conflicting operation is already running",
};

impl Jobs {
    fn new(tx: mpsc::SyncSender<Event>) -> Self {
        Self {
            tx,
            #[cfg(legacy_account)]
            account: None,
            probe: None,
            radio: false,
            discard_station: false,
            #[cfg(legacy_account)]
            cancel: Arc::default(),
        }
    }

    fn cancel_probe(&self) {
        if let Some(cancel) = &self.probe {
            cancel.store(true, Ordering::Release);
        }
    }

    fn finish_probe(
        &mut self,
        result: Result<serde_json::Value, Failure>,
    ) -> Result<Payload, Failure> {
        if self
            .probe
            .take()
            .is_some_and(|flag| !flag.load(Ordering::Acquire))
        {
            result.map(Payload::Data)
        } else {
            Err(BUSY)
        }
    }

    fn dispatch(
        &mut self,
        player: &mut Player,
        request: Request,
    ) -> Result<Option<Payload>, Failure> {
        let method = request.method.as_str();
        #[cfg(legacy_account)]
        let id = request.id;
        #[cfg(legacy_account)]
        if self.account.is_some()
            && matches!(
                method,
                "auth" | "logout" | "disconnect" | "setup" | "session"
            )
            || self.account == Some(AccountJob::Auth)
                && matches!(method, "play" | "seek" | "playRadio" | "uploadMetadata")
        {
            return Err(BUSY);
        }
        #[cfg(legacy_account)]
        if matches!(method, "auth" | "setup") && request.params == Params::default() {
            let account = player.account.clone().ok_or(Failure::UNSUPPORTED)?;
            let auth = method == "auth";
            if auth {
                self.discard_station = true;
                player.release()?;
            }
            self.cancel_probe();
            let tx = self.tx.clone();
            let cancel = self.cancel.clone();
            thread::Builder::new()
                .name("cortland-account".into())
                .spawn(move || {
                    let result = if auth {
                        account.authenticate(&cancel)
                    } else {
                        account.install()
                    };
                    let _ = tx.send(Event::Account { id, auth, result });
                })
                .map_err(|_| BUSY)?;
            self.account = Some(if auth {
                AccountJob::Auth
            } else {
                AccountJob::Setup
            });
            return Ok(None);
        }
        if method == "probeUploadMetadata" {
            #[cfg(legacy_account)]
            if self.account.is_some() {
                return Err(BUSY);
            }
            let mut params = request.params;
            let track = params
                .track_id
                .take()
                .filter(|id| cortland_core::Track::is_cloud_id(id))
                .ok_or(Failure::INVALID)?;
            if params != Params::default() {
                return Err(Failure::INVALID);
            }
            let session = player.upload_session()?.clone();
            if self.probe.is_some() || player.engine.state().current_track_id.is_some() {
                return Err(BUSY);
            }
            let id = request.id;
            let tx = self.tx.clone();
            let pending = Arc::<AtomicBool>::default();
            let cancel = pending.clone();
            thread::Builder::new()
                .name("cortland-upload-metadata".into())
                .spawn(move || {
                    let result = session
                        .probe_upload_metadata(&track, cancel)
                        .map(super::upload_snapshot)
                        .map_err(Failure::from);
                    let _ = tx.send(Event::Probe { id, result });
                })
                .map_err(|_| BUSY)?;
            self.probe = Some(pending);
            return Ok(None);
        }
        if matches!(method, "prepareRadio" | "playRadio")
            && let Some(station) = &request.params.station_id
            && station.starts_with("ra.")
            && request.params
                == (Params {
                    station_id: Some(station.clone()),
                    ..Default::default()
                })
            && !player.prepared.as_ref().is_some_and(|r| r.matches(station))
        {
            if self.radio {
                return Err(BUSY);
            }
            let tx = self.tx.clone();
            let station = station.clone();
            thread::Builder::new()
                .name("cortland-prepare-radio".into())
                .spawn(move || {
                    let result = Radio::prepare(&station).map_err(Failure::from);
                    let _ = tx.send(Event::Station { request, result });
                })
                .map_err(|_| BUSY)?;
            self.radio = true;
            self.discard_station = false;
            return Ok(None);
        }
        let supersedes = matches!(
            method,
            "play" | "stop" | "playRadio" | "logout" | "disconnect"
        );
        let payload = player.execute(request)?;
        if supersedes {
            self.cancel_probe();
            self.discard_station = true;
        }
        Ok(Some(payload))
    }
}

pub(super) fn serve(
    input: impl BufRead + Send + 'static,
    mut output: impl Write,
    mut player: Player,
) -> io::Result<()> {
    let (tx, rx) = mpsc::sync_channel(16);
    let input_tx = tx.clone();
    thread::Builder::new()
        .name("cortland-protocol-input".into())
        .spawn(move || {
            let end = read(input, input_tx.clone());
            let _ = input_tx.send(Event::End(end));
        })?;
    let mut jobs = Jobs::new(tx);
    let mut bytes = Vec::new();
    for event in rx {
        let (id, result) = match event {
            Event::End(result) => return result,
            Event::Invalid(id) => (id, Err(Failure::INVALID)),
            Event::Request(request) => {
                let id = request.id;
                match jobs.dispatch(&mut player, request) {
                    Ok(None) => continue,
                    Ok(Some(payload)) => (Some(id), Ok(payload)),
                    Err(err) => (Some(id), Err(err)),
                }
            }
            #[cfg(legacy_account)]
            Event::Account { id, auth, result } => {
                jobs.account = None;
                let restore =
                    if auth || result.is_ok() && player.engine.state().current_track_id.is_none() {
                        player.reopen()
                    } else {
                        Ok(())
                    };
                (
                    Some(id),
                    result.and(restore).map(|_| Payload::Data(true.into())),
                )
            }
            Event::Probe { id, result } => (Some(id), jobs.finish_probe(result)),
            Event::Station { request, result } => {
                jobs.radio = false;
                let id = request.id;
                let payload = if jobs.discard_station {
                    Err(BUSY)
                } else {
                    result.and_then(|radio| {
                        player.prepared = Some(radio);
                        player.execute(request)
                    })
                };
                (Some(id), payload)
            }
        };
        let reply = match (id, result) {
            (Some(id), Ok(result)) => Reply::Success {
                id,
                ok: true,
                result,
            },
            (id, Err(failure)) => failure_reply(id, failure),
            (None, Ok(_)) => unreachable!(),
        };
        bytes.clear();
        serde_json::to_writer(&mut bytes, &reply)?;
        bytes.push(b'\n');
        output.write_all(&bytes)?;
        output.flush()?;
        bytes.fill(0);
        if player.closed {
            break;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Arc;

    #[test]
    fn handles_control_requests_and_acknowledges_close_before_eof() {
        let input = Cursor::new(
            &br#"{"id":1,"method":"hello"}
{"id":2,"method":"quality","params":{"quality":"aac"}}
{"id":3,"method":"state","params":{"nextTrackId":"13"}}
{"id":4,"method":"devices"}
{"id":5,"method":"logout"}
{"id":6,"method":"state"}
{"id":7,"method":"close"}
{"id":8,"method":"stop"}"#[..],
        );
        let mut output = Vec::new();
        serve(input, &mut output, Player::new(crate::idle().unwrap())).unwrap();
        let replies: Vec<serde_json::Value> = serde_json::Deserializer::from_slice(&output)
            .into_iter()
            .map(Result::unwrap)
            .collect();
        assert_eq!(replies.len(), 7);
        assert_eq!(replies[0]["result"]["liveRadio"], true);
        assert_eq!(replies[1]["result"], true);
        assert_eq!(replies[2]["error"]["code"], "invalid");
        assert_eq!(replies[3]["result"][0]["id"], "default");
        assert_eq!(replies[4]["error"]["code"], "unsupported");
        assert_eq!(replies[5]["result"]["status"], "idle");
        assert_eq!(replies[6]["id"], 7);
    }

    #[test]
    fn token_player_contract_before_first_playback() {
        use cortland_apple::StaticTokenProvider;
        use cortland_audio::streaming::StreamConfig;
        use serde_json::{Value, json};

        let config = StreamConfig::uploads(Arc::new(StaticTokenProvider::new(String::new(), None)));
        let player = Player::streaming(config).unwrap();
        let requests = br#"{"id":1,"method":"hello"}
{"id":2,"method":"uploadMetadata","params":{"trackId":"i.example"}}
{"id":3,"method":"uploadMetadata","params":{"trackId":"42"}}
{"id":4,"method":"session"}
{"id":5,"method":"close"}
{"id":6,"method":"hello"}"#;
        let mut output = Vec::new();
        serve(Cursor::new(requests), &mut output, player).unwrap();
        let replies: Vec<Value> = output
            .lines()
            .map(|line| serde_json::from_str(&line.unwrap()).unwrap())
            .collect();
        let version = env!("CARGO_PKG_VERSION");
        let devices = replies[0]["result"]["devices"].as_array().unwrap();
        assert_eq!(devices[0], "default");
        assert!(
            devices[1..]
                .iter()
                .all(|id| id.as_str().unwrap().starts_with("pcm-"))
        );
        assert_eq!(
            replies,
            [
                json!({"id":1,"ok":true,"result":{
                    "protocol":1,"protocolVersion":1,"coreVersion":version,"version":version,
                    "formats":["automatic","stereo","lossless","hires","atmos","alac","aac"],
                    "liveRadio":true,"devices":devices,
                    "capabilities":{"setOutputDevice":true,"uploadMetadata":true,"probeUploadMetadata":true,"uploadPlayback":true,"catalogPlayback":false,"managedAccount":false,"disconnect":true}
                }}),
                json!({"id":2,"ok":true,"result":null}),
                json!({"id":3,"ok":false,"error":{"code":"invalid","message":"Invalid request or parameters"}}),
                json!({"id":4,"ok":false,"error":{"code":"unsupported","message":"Unsupported method"}}),
                json!({"id":5,"ok":true,"result":true}),
            ]
        );
    }

    #[test]
    fn output_selection_requires_an_exact_device_request() {
        let mut player = Player::new(crate::idle().unwrap());
        let mut execute = |method: &str, params: &str| {
            let request = format!(r#"{{"id":1,"method":"{method}","params":{params}}}"#);
            player.execute(parse_request(request.as_bytes()).map_err(|_| Failure::INVALID)?)
        };
        for params in [
            r#"{}"#,
            r#"{"deviceId":null}"#,
            r#"{"deviceId":"default","exclusive":true}"#,
            r#"{"deviceId":"default","exclusive":null}"#,
            r#"{"deviceId":"default","trackId":"1"}"#,
        ] {
            assert!(matches!(
                execute("setOutputDevice", params),
                Err(Failure::INVALID)
            ));
        }
        assert!(matches!(
            execute("setOutputDevice", r#"{"deviceId":"pcm-1"}"#),
            Err(Failure {
                code: "unavailable",
                ..
            })
        ));
        for params in [r#"{"deviceId":"default"}"#, r#"{"exclusive":false}"#] {
            assert!(matches!(execute("state", params), Err(Failure::INVALID)));
        }
        assert!(matches!(
            execute("setOutputDevice", r#"{"deviceId":"unknown"}"#),
            Err(Failure {
                code: "unavailable",
                ..
            })
        ));
        assert!(matches!(
            execute("setOutputDevice", r#"{"deviceId":"default"}"#),
            Ok(Payload::Data(serde_json::Value::Bool(true)))
        ));
        let Ok(Payload::Data(devices)) = execute("devices", "{}") else {
            panic!()
        };
        assert_eq!(
            devices[0],
            serde_json::json!({"id":"default","name":"System Audio Output","active":true})
        );
    }

    #[test]
    fn explicit_probe_is_serialized_and_disconnect_discards_late_results() {
        use cortland_apple::StaticTokenProvider;
        use cortland_audio::streaming::StreamConfig;
        let config = StreamConfig::uploads(Arc::new(StaticTokenProvider::new(String::new(), None)));
        let mut player = Player::streaming(config).unwrap();
        let (tx, rx) = mpsc::sync_channel(2);
        let mut jobs = Jobs::new(tx);
        let query = || {
            parse_request(
                br#"{"id":1,"method":"probeUploadMetadata","params":{"trackId":"i.test"}}"#,
            )
            .unwrap()
        };
        for invalid in [
            r#"{"trackId":"1234"}"#,
            r#"{"trackId":"i.test","quality":"aac"}"#,
            r#"{}"#,
        ] {
            let request =
                format!(r#"{{"id":1,"method":"probeUploadMetadata","params":{invalid}}}"#);
            assert!(matches!(
                jobs.dispatch(&mut player, parse_request(request.as_bytes()).unwrap()),
                Err(Failure::INVALID)
            ));
        }
        assert!(jobs.dispatch(&mut player, query()).unwrap().is_none());
        assert!(matches!(jobs.dispatch(&mut player, query()), Err(BUSY)));
        let state = parse_request(br#"{"id":2,"method":"state"}"#).unwrap();
        assert!(jobs.dispatch(&mut player, state).unwrap().is_some());
        let Event::Probe { id: 1, result } =
            rx.recv_timeout(std::time::Duration::from_secs(3)).unwrap()
        else {
            panic!()
        };
        assert!(matches!(
            jobs.finish_probe(result),
            Err(Failure { code: "signIn", .. })
        ));
        assert!(jobs.dispatch(&mut player, query()).unwrap().is_none());
        let flag = jobs.probe.clone().unwrap();
        let disconnect = parse_request(br#"{"id":3,"method":"disconnect"}"#).unwrap();
        assert!(jobs.dispatch(&mut player, disconnect).unwrap().is_some());
        assert!(flag.load(Ordering::Acquire));
        assert!(matches!(
            jobs.finish_probe(Ok(serde_json::json!({"private":true}))),
            Err(BUSY)
        ));
        assert!(matches!(
            jobs.dispatch(&mut player, query()),
            Err(Failure { code: "signIn", .. })
        ));
    }

    #[test]
    fn upload_metadata_is_cache_only_and_scoped_to_the_player() {
        use cortland_apple::StaticTokenProvider;
        use cortland_audio::streaming::StreamConfig;
        let config = StreamConfig::uploads(Arc::new(StaticTokenProvider::new(String::new(), None)));
        let cache = Arc::downgrade(&config.cloud_library());
        let mut player = Player::streaming(config).unwrap();
        let query = || {
            parse_request(br#"{"id":1,"method":"uploadMetadata","params":{"trackId":"i.test"}}"#)
                .unwrap()
        };
        assert!(matches!(
            player.execute(query()),
            Ok(Payload::Data(serde_json::Value::Null))
        ));
        let invalid =
            parse_request(br#"{"id":2,"method":"uploadMetadata","params":{"trackId":"1234"}}"#)
                .unwrap();
        assert!(matches!(player.execute(invalid), Err(Failure::INVALID)));
        let (tx, _rx) = mpsc::sync_channel(1);
        let mut jobs = Jobs::new(tx);
        jobs.radio = true;
        let malformed =
            parse_request(br#"{"id":3,"method":"disconnect","params":{"trackId":"i.test"}}"#)
                .unwrap();
        assert!(matches!(
            jobs.dispatch(&mut player, malformed),
            Err(Failure::INVALID)
        ));
        assert!(!jobs.discard_station);
        assert!(cache.upgrade().is_some());
        for _ in 0..2 {
            let disconnect = parse_request(br#"{"id":4,"method":"disconnect"}"#).unwrap();
            assert!(matches!(
                jobs.dispatch(&mut player, disconnect),
                Ok(Some(Payload::Data(serde_json::Value::Bool(true))))
            ));
            assert!(jobs.discard_station);
        }
        assert!(cache.upgrade().is_none());
        let hello = parse_request(br#"{"id":3,"method":"hello"}"#).unwrap();
        let Ok(Payload::Data(reply)) = player.execute(hello) else {
            panic!("hello failed")
        };
        assert_eq!(
            reply["capabilities"],
            serde_json::json!({
                "setOutputDevice":true,"uploadMetadata":false,"probeUploadMetadata":false,"uploadPlayback":false,"catalogPlayback":false,"managedAccount":false,"disconnect":true
            })
        );
        assert!(matches!(
            player.execute(query()),
            Err(Failure { code: "signIn", .. })
        ));
    }

    #[cfg(legacy_account)]
    #[test]
    fn auth_serializes_account_access_but_keeps_state_responsive() {
        let (tx, _rx) = mpsc::sync_channel(1);
        let cancel = Arc::new(AtomicBool::new(false));
        let mut jobs = Jobs {
            account: Some(AccountJob::Auth),
            probe: None,
            radio: false,
            discard_station: false,
            cancel: cancel.clone(),
            tx,
        };
        let mut player = Player::new(crate::idle().unwrap());
        for method in [
            "play",
            "seek",
            "logout",
            "session",
            "setup",
            "auth",
            "uploadMetadata",
            "probeUploadMetadata",
        ] {
            let request = Request {
                id: 1,
                method: method.to_owned(),
                params: Params::default(),
            };
            assert!(matches!(jobs.dispatch(&mut player, request), Err(BUSY)));
        }
        assert!(
            jobs.dispatch(
                &mut player,
                parse_request(br#"{"id":2,"method":"state"}"#).unwrap()
            )
            .is_ok()
        );
        drop(jobs);
        assert!(cancel.load(Ordering::Acquire));
    }
}
