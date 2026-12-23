use std::sync::Arc;
#[cfg(any(target_os = "macos", target_os = "windows"))]
use std::time::{Duration, Instant, SystemTime};

use cortland_core::{
    RepeatMode,
    media_session::{MediaCommand, MediaSessionState},
};
use playwire::{Capabilities, Event, MediaControls, PlaybackState, PlayerConfig, Repeat, Track};

#[cfg(target_os = "linux")]
pub const DESKTOP_ENTRY: &str = "cortland";

#[derive(Clone)]
pub struct MediaArtwork(Arc<NativeArtwork>);

#[cfg(any(target_os = "macos", target_os = "windows"))]
type NativeArtwork = playwire::NativeArtwork;

#[cfg(any(target_os = "linux", all(test, unix)))]
mod runtime_artwork;

#[cfg(target_os = "linux")]
struct NativeArtwork {
    url: String,
    _file: runtime_artwork::RuntimeArtwork,
}

impl MediaArtwork {
    pub fn from_bytes(bytes: Arc<Vec<u8>>) -> playwire::Result<Self> {
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let artwork = NativeArtwork::from_bytes(bytes)?;

        #[cfg(target_os = "linux")]
        let artwork = {
            let publish_error =
                |error| playwire::Error::Publish(format!("Preparing MPRIS artwork: {error}"));
            let uid = rustix::process::geteuid().as_raw();
            let runtime = std::env::var_os("XDG_RUNTIME_DIR")
                .map(std::path::PathBuf::from)
                .unwrap_or_else(|| std::path::Path::new("/run/user").join(uid.to_string()));
            let file = runtime_artwork::RuntimeArtwork::new(&runtime, uid, &bytes)
                .map_err(publish_error)?;
            let url = url::Url::from_file_path(file.path())
                .map_err(|()| playwire::Error::Publish("Invalid MPRIS artwork file URL".into()))?;
            NativeArtwork {
                url: url.into(),
                _file: file,
            }
        };
        Ok(Self(Arc::new(artwork)))
    }
}

// Now Playing and SMTC extrapolate elapsed time at the published playback rate.
// Compare with the last *published* sample so small errors cannot accumulate.
#[cfg(any(target_os = "macos", target_os = "windows"))]
struct PublishedPosition {
    at: Instant,
    wall: SystemTime,
    position: Duration,
    epoch: u64,
}

/// Upper bound on the age of a published sample. Drift publishes sooner.
#[cfg(target_os = "macos")]
const MAX_SAMPLE_AGE: Duration = Duration::from_secs(60);
/// SMTC clients can read the last sample without extrapolating it.
#[cfg(target_os = "windows")]
const MAX_SAMPLE_AGE: Duration = Duration::from_secs(1);
#[cfg(any(target_os = "macos", target_os = "windows"))]
const MAX_DRIFT: Duration = Duration::from_millis(20);

#[cfg(any(target_os = "macos", target_os = "windows"))]
impl PublishedPosition {
    fn needs_update(
        &self,
        previous: Duration,
        next: &PlaybackState,
        epoch: u64,
        now: Instant,
        wall: SystemTime,
    ) -> bool {
        if self.epoch != epoch {
            return true;
        }
        if previous == next.position {
            return false;
        }
        if !next.playing
            || !next.capabilities.can_seek
            || next.position < previous
            || next.duration.is_none_or(|end| next.position >= end)
        {
            return true;
        }
        let drifted = |elapsed: Duration| {
            self.position
                .saturating_add(elapsed)
                .abs_diff(next.position)
                >= MAX_DRIFT
        };
        let elapsed = now.duration_since(self.at);
        // The system dates samples by the wall clock. Instant can stop during
        // sleep, so check both before trusting an old sample.
        elapsed >= MAX_SAMPLE_AGE
            || drifted(elapsed)
            || wall.duration_since(self.wall).map_or(true, drifted)
    }
}

pub struct MediaSession {
    controls: MediaControls,
    state: PlaybackState,
    needs_publish: bool,
    #[cfg(any(target_os = "macos", target_os = "windows"))]
    published: Option<PublishedPosition>,
    artwork: Option<MediaArtwork>,
}

impl MediaSession {
    pub fn new(
        #[cfg(target_os = "windows")] window: &impl raw_window_handle::HasWindowHandle,
        send: impl Fn(MediaCommand) + Send + Sync + 'static,
    ) -> playwire::Result<Self> {
        let config = PlayerConfig::new("Cortland").track_id_prefix("/cortland/track");
        #[cfg(target_os = "linux")]
        let config = config.desktop_entry(DESKTOP_ENTRY);
        #[cfg(target_os = "windows")]
        let config = {
            let handle = window
                .window_handle()
                .map_err(|error| playwire::Error::Config(error.to_string()))?;
            let raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return Err(playwire::Error::Config("Expected a Win32 window".into()));
            };
            config
                .hwnd(handle.hwnd.get() as u64)
                .app_media_id(crate::windows_shell::APP_ID)
        };
        let controls = MediaControls::new(config, move |event| {
            if let Some(command) = media_command(event) {
                send(command);
            }
        })?;
        Ok(Self {
            controls,
            state: PlaybackState::default(),
            needs_publish: true,
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            published: None,
            artwork: None,
        })
    }

    pub fn publish(
        &mut self,
        state: MediaSessionState<'_>,
        artwork: Option<&MediaArtwork>,
    ) -> playwire::Result<()> {
        #[cfg(target_os = "linux")]
        let artwork_url = artwork
            .map(|artwork| artwork.0.url.as_str())
            .unwrap_or_default();
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        let artwork_url = "";

        let artwork_changed = match (&self.artwork, artwork) {
            (Some(old), Some(new)) => !Arc::ptr_eq(&old.0, &new.0),
            (None, None) => false,
            _ => true,
        };
        let old_track = self.state.track.take();
        let same_track = match (old_track.as_ref(), state.track) {
            (Some(old), Some(new)) => {
                old.id == new.id
                    && old.title == new.title
                    && old.primary_artist() == new.artist
                    && old.album == new.album
                    && old.artwork_url == artwork_url
            }
            (None, None) => true,
            _ => false,
        };
        let mut next = PlaybackState {
            track: None,
            playing: state.playing,
            position: self.state.position,
            duration: (!state.duration.is_zero()).then_some(state.duration),
            // Only MPRIS exposes app volume. Elsewhere a volume drag would
            // republish identical metadata for every step.
            volume: if cfg!(target_os = "linux") {
                f64::from(state.volume) / 100.
            } else {
                self.state.volume
            },
            repeat: match state.repeat {
                RepeatMode::Off => Repeat::Off,
                RepeatMode::All => Repeat::All,
                RepeatMode::One => Repeat::One,
            },
            shuffle: state.shuffle,
            capabilities: Capabilities {
                can_go_next: state.can_skip,
                can_go_previous: state.can_skip || state.can_seek,
                can_seek: state.can_seek,
            },
        };
        self.needs_publish |= !same_track || self.state != next || artwork_changed;
        next.position = state.position;
        #[cfg(any(target_os = "macos", target_os = "windows"))]
        if !self.needs_publish {
            self.needs_publish = self.published.as_ref().is_none_or(|published| {
                published.needs_update(
                    self.state.position,
                    &next,
                    state.position_epoch,
                    Instant::now(),
                    SystemTime::now(),
                )
            });
        }
        #[cfg(target_os = "linux")]
        {
            self.needs_publish |= self.state.position != next.position;
        }
        next.track = if same_track {
            old_track
        } else {
            state.track.map(|track| Track {
                id: track.id.clone(),
                title: track.title.clone(),
                artists: vec![track.artist.clone()],
                album: track.album.clone(),
                artwork_url: artwork_url.to_owned(),
                ..Track::default()
            })
        };
        self.state = next;
        if self.needs_publish {
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            if let Some(artwork) = artwork {
                self.controls
                    .set_state_with_artwork(&self.state, &artwork.0)?;
            } else {
                self.controls.set_state(&self.state)?;
            }
            #[cfg(target_os = "linux")]
            self.controls.set_state(&self.state)?;

            // MPRIS clients can open the previous file until replacement succeeds.
            self.artwork = artwork.cloned();
            #[cfg(any(target_os = "macos", target_os = "windows"))]
            {
                self.published = Some(PublishedPosition {
                    at: Instant::now(),
                    wall: SystemTime::now(),
                    position: self.state.position,
                    epoch: state.position_epoch,
                });
            }
            self.needs_publish = false;
        }
        Ok(())
    }
}

fn media_command(event: Event) -> Option<MediaCommand> {
    Some(match event {
        Event::Play => MediaCommand::Play,
        Event::Pause => MediaCommand::Pause,
        Event::PlayPause => MediaCommand::Toggle,
        Event::Stop => MediaCommand::Stop,
        Event::Next => MediaCommand::Next,
        Event::Previous => MediaCommand::Previous,
        Event::SeekTo(position) => MediaCommand::SeekTo(position),
        Event::SeekBy(delta) => MediaCommand::SeekBy(delta),
        Event::SetVolume(volume) if volume.is_finite() => {
            MediaCommand::SetVolume((volume.clamp(0., 1.) * 100.).round() as u8)
        }
        Event::SetShuffle(shuffle) => MediaCommand::SetShuffle(shuffle),
        Event::SetRepeat(repeat) => MediaCommand::SetRepeat(match repeat {
            Repeat::Off => RepeatMode::Off,
            Repeat::All => RepeatMode::All,
            Repeat::One => RepeatMode::One,
        }),
        Event::Raise => MediaCommand::Raise,
        Event::Quit => MediaCommand::Quit,
        _ => return None,
    })
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn now_playing_corrects_drift_and_preserves_seeks() {
        let start = Instant::now();
        let wall = SystemTime::now();
        let mut published = PublishedPosition {
            at: start,
            wall,
            position: Duration::ZERO,
            epoch: 7,
        };
        let mut state = PlaybackState {
            playing: true,
            duration: Some(Duration::from_secs(180)),
            ..Default::default()
        };
        let mut updates = 0;
        for tick in 1..=600 {
            let last = state.position;
            state.position = Duration::from_millis(tick * 100);
            let now = start + state.position;
            let wall = wall + state.position;
            if published.needs_update(last, &state, 7, now, wall) {
                updates += 1;
                published = PublishedPosition {
                    at: now,
                    wall,
                    position: state.position,
                    epoch: 7,
                };
            }
        }
        assert_eq!(updates, 1);
        let previous = state.position;
        let now = published.at + Duration::from_millis(100);
        let wall = published.wall + Duration::from_millis(100);
        state.position += Duration::from_millis(99);
        assert!(!published.needs_update(previous, &state, 7, now, wall));
        // Sleep advances the wall clock while playback and Instant stand still.
        let woke = wall + Duration::from_secs(300);
        assert!(published.needs_update(previous, &state, 7, now, woke));
        let set_back = wall - Duration::from_secs(300);
        assert!(published.needs_update(previous, &state, 7, now, set_back));
        assert!(published.needs_update(previous, &state, 8, now, wall));
        assert!(published.needs_update(state.position, &state, 8, now, wall));
        state.playing = false;
        assert!(published.needs_update(previous, &state, 7, now, wall));
        state.playing = true;
        state.position = previous + Duration::from_millis(80);
        assert!(published.needs_update(previous, &state, 7, now, wall));
        state.position = previous - Duration::from_millis(1);
        assert!(published.needs_update(previous, &state, 7, published.at, published.wall));
        state.position = previous + Duration::from_millis(100);
        state.duration = Some(state.position);
        assert!(published.needs_update(previous, &state, 7, now, wall));
    }
}
