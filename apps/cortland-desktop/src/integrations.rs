//! Session-only sharing. No persistent queue, tokens in settings or Apple URLs.
use cortland_core::{IntegrationsSettings, Track, media_session::MediaSessionState};
use cortland_ui::CortlandApp;
use discord_rich_presence::{
    DiscordIpc, DiscordIpcClient,
    activity::{Activity, ActivityType},
};
use gpui_kit::{App, AppContext, Entity};
use std::{
    io::Read,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

fn read_token(path: &Path) -> Option<Zeroizing<String>> {
    let file = crate::preferences::open_local_file(path, false).ok()?;
    let metadata = file.metadata().ok()?;
    if !metadata.is_file() || metadata.len() > 512 {
        return None;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return None;
        }
    }
    let mut value = Zeroizing::new(String::new());
    file.take(513).read_to_string(&mut value).ok()?;
    let token = value.trim();
    if token.is_empty() || token.len() > 512 || !token.bytes().all(|b| b.is_ascii_graphic()) {
        return None;
    }
    Some(Zeroizing::new(token.to_owned()))
}

#[derive(Default)]
struct Listen {
    occurrence: u64,
    start: u64,
    last: Option<(Instant, Duration, u64)>,
    heard: Duration,
    submitted: bool,
}

impl Listen {
    fn qualifies(&mut self, state: &MediaSessionState<'_>, occurrence: u64, now: Instant) -> bool {
        if state.track.is_none() || state.duration.is_zero() {
            self.last = None;
            return false;
        }
        if self.occurrence != occurrence {
            *self = Self {
                occurrence,
                ..Self::default()
            };
        }
        if !state.playing {
            self.last = None;
            return false;
        }
        if self.start == 0 {
            self.start = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_secs();
        }
        if let Some((time, position, epoch)) = self.last {
            if epoch == state.position_epoch && position == state.position {
                return false;
            }
            if epoch == state.position_epoch {
                self.heard += now
                    .saturating_duration_since(time)
                    .min(state.position.saturating_sub(position));
            }
        }
        self.last = Some((now, state.position, state.position_epoch));
        if !self.submitted
            && self.start != 0
            && self.heard >= (state.duration / 2).min(Duration::from_secs(240))
        {
            self.submitted = true;
            return true;
        }
        false
    }
}

fn payload(song: &Track, start: u64) -> serde_json::Value {
    serde_json::json!({"listen_type":"single","payload":[{"listened_at":start,
        "track_metadata":{"artist_name":song.artist,"track_name":song.title,"release_name":song.album}
    }]})
}

fn submit(token: &str, data: serde_json::Value, consent: &AtomicBool) {
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(10)))
            .build(),
    );
    if !consent.load(Ordering::Acquire) {
        return;
    }
    let result = agent
        .post("https://api.listenbrainz.org/1/submit-listens")
        .header("Authorization", format!("Token {token}"))
        .send_json(data);
    if !result.is_ok_and(|reply| reply.status().is_success()) {
        eprintln!("ListenBrainz submission failed. Check the connection and token file.");
    }
}

struct Presence {
    song: String,
    artist: String,
    playing: bool,
}

fn discord_worker(id: String, receiver: async_channel::Receiver<Option<Presence>>) {
    let mut client: Option<DiscordIpcClient> = None;
    while let Ok(next) = receiver.recv_blocking() {
        let Some(presence) = next else {
            if let Some(mut ipc) = client.take() {
                let _ = ipc.clear_activity();
                let _ = ipc.close();
            }
            continue;
        };
        if client.is_none() {
            let mut ipc = DiscordIpcClient::new(&id);
            if ipc.connect().is_err() {
                eprintln!("Discord desktop is unavailable.");
                continue;
            }
            client = Some(ipc);
        }
        if !receiver.is_empty() || receiver.is_closed() {
            continue;
        }
        let details = if presence.playing {
            presence.song
        } else {
            format!("Paused · {}", presence.song)
        };
        let activity = Activity::new()
            .activity_type(ActivityType::Listening)
            .details(details.chars().take(128).collect::<String>())
            .state(presence.artist.chars().take(128).collect::<String>());
        if client.as_mut().unwrap().set_activity(activity).is_err() {
            client = None;
            eprintln!("Discord status could not be updated.");
        }
    }
    if let Some(mut ipc) = client {
        let _ = ipc.clear_activity();
        let _ = ipc.close();
    }
}

fn visible(settings: &IntegrationsSettings, playing: bool) -> bool {
    settings.discord_rpc
        && !settings.private_session
        && (playing || !settings.discord_hide_when_paused)
}

pub(super) fn attach(app: &Entity<CortlandApp>, cx: &mut App) {
    if app.read(cx).media_artwork_provider().is_none() {
        return;
    }
    let id = std::env::var("CORTLAND_DISCORD_APP_ID")
        .ok()
        .filter(|id| id.parse::<u64>().is_ok_and(|n| n > 0));
    let token = std::env::var_os("CORTLAND_LISTENBRAINZ_TOKEN_FILE")
        .and_then(|path| read_token(Path::new(&path)))
        .map(Arc::new);
    if id.is_none() && token.is_none() {
        return;
    }
    let sender = id.and_then(|id| {
        let (tx, rx) = async_channel::bounded(1);
        std::thread::Builder::new()
            .name("cortland-discord".into())
            .spawn(move || discord_worker(id, rx))
            .ok()
            .map(|_| tx)
    });
    let mut shown = None::<(String, bool)>;
    let mut listen = Listen::default();
    let mut consent = Arc::new(AtomicBool::new(false));
    app.update(cx, |app, cx| {
        app.configure_integrations(sender.is_some(), token.is_some());
        cx.observe_self(move |app, cx| {
            let settings = app.integration_settings();
            let state = app.media_session_state();
            if let Some(tx) = &sender {
                let desired = state
                    .track
                    .filter(|_| visible(settings, state.playing) && !state.duration.is_zero());
                if desired.map(|s| (s.id.as_str(), state.playing))
                    != shown.as_ref().map(|(id, p)| (id.as_str(), *p))
                {
                    shown = desired.map(|s| (s.id.clone(), state.playing));
                    let _ = tx.force_send(desired.map(|s| Presence {
                        song: s.title.clone(),
                        artist: s.artist.clone(),
                        playing: state.playing,
                    }));
                }
            }
            if !settings.scrobbling_enabled || settings.private_session {
                if consent.swap(false, Ordering::AcqRel) {
                    listen = Listen::default();
                }
                return;
            }
            if let Some(token) = &token {
                if !consent.load(Ordering::Acquire) {
                    consent = Arc::new(AtomicBool::new(true));
                }
                if listen.qualifies(&state, app.playback_occurrence(), Instant::now())
                    && let Some(song) = state.track
                {
                    let data = payload(song, listen.start);
                    let token = token.clone();
                    let permission = consent.clone();
                    cx.background_spawn(async move { submit(&token, data, &permission) })
                        .detach();
                }
            }
        })
        .detach();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn token_file_rejects_invalid_values_and_public_permissions() {
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path();
        std::fs::write(path, "example-token\n").unwrap();
        assert!(read_token(path).is_some());
        for invalid in ["", "first\nsecond", &"x".repeat(513)] {
            std::fs::write(path, invalid).unwrap();
            assert!(read_token(path).is_none());
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::write(path, "example-token").unwrap();
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o644)).unwrap();
            assert!(read_token(path).is_none());
        }
    }

    #[test]
    fn private_and_paused_status_is_withdrawn() {
        let mut settings = IntegrationsSettings::default();
        assert!(!visible(&settings, true));
        settings.discord_rpc = true;
        assert!(visible(&settings, true));
        assert!(!visible(&settings, false));
        settings.discord_hide_when_paused = false;
        assert!(visible(&settings, false));
        settings.private_session = true;
        assert!(!visible(&settings, true));
        assert!(!visible(&settings, false));
        let saved = serde_json::to_value(settings).unwrap();
        assert!(saved.get("discord_rpc").is_none() && saved.get("scrobbling_enabled").is_none());
    }

    #[test]
    fn seek_and_pause_do_not_count_as_listening_and_payload_omits_urls() {
        let sample = cortland_core::sample_library();
        let mut song = sample.collections()[0].tracks[0].clone();
        song.artwork_url = Some("private-art".into());
        song.web_url = Some("private-link".into());
        let mut state = MediaSessionState {
            track: Some(&song),
            artwork_url: None,
            playing: true,
            position: Duration::ZERO,
            position_epoch: 0,
            duration: Duration::from_secs(100),
            volume: 80,
            repeat: cortland_core::RepeatMode::Off,
            shuffle: false,
            can_skip: true,
            can_seek: true,
        };
        let mut listen = Listen::default();
        let start = Instant::now();
        for (wall, position, epoch, playing, expected) in [
            (0, 0, 0, true, false),
            (10, 10, 0, true, false),
            (11, 50, 1, true, false),
            (12, 51, 1, false, false),
            (60, 51, 1, true, false),
            (99, 90, 1, true, false),
            (100, 91, 1, true, true),
            (101, 92, 1, true, false),
        ] {
            state.position = Duration::from_secs(position);
            state.position_epoch = epoch;
            state.playing = playing;
            assert_eq!(
                listen.qualifies(&state, 1, start + Duration::from_secs(wall)),
                expected
            );
        }
        state.position = Duration::ZERO;
        assert!(!listen.qualifies(&state, 2, start + Duration::from_secs(102)));
        state.position = Duration::from_secs(51);
        assert!(listen.qualifies(&state, 2, start + Duration::from_secs(153)));
        let data = payload(&song, listen.start);
        assert_eq!(
            data["payload"][0]["track_metadata"]["track_name"],
            song.title
        );
        assert!(!data.to_string().contains("private-"));
    }
}
