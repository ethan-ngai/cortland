use cortland_core::{
    RepeatMode,
    media_session::{MediaCommand, MediaSessionState},
};
use playwire::{Capabilities, Event, MediaControls, PlaybackState, PlayerConfig, Repeat, Track};

pub struct MediaSession {
    controls: MediaControls,
    state: PlaybackState,
    needs_publish: bool,
}

impl MediaSession {
    pub fn new(
        #[cfg(target_os = "windows")] window: &impl raw_window_handle::HasWindowHandle,
        send: impl Fn(MediaCommand) + Send + Sync + 'static,
    ) -> playwire::Result<Self> {
        let config = PlayerConfig::new("Cortland")
            .desktop_entry("cortland")
            .track_id_prefix("/cortland/track");
        #[cfg(target_os = "windows")]
        let config = {
            let handle = window
                .window_handle()
                .map_err(|error| playwire::Error::Config(error.to_string()))?;
            let raw_window_handle::RawWindowHandle::Win32(handle) = handle.as_raw() else {
                return Err(playwire::Error::Config("Expected a Win32 window".into()));
            };
            config.hwnd(handle.hwnd.get() as u64)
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
        })
    }

    pub fn publish(&mut self, state: MediaSessionState<'_>) -> playwire::Result<()> {
        let artwork_url = state.artwork_url.unwrap_or_default();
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
            position: state.position,
            duration: (!state.duration.is_zero()).then_some(state.duration),
            volume: f64::from(state.volume) / 100.,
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
        self.needs_publish |= !same_track || self.state != next;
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
            self.controls.set_state(&self.state)?;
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
