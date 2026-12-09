use super::*;
use cortland_core::media_session::{MediaCommand, MediaSessionState};
use cortland_core::{CatalogProvider, CoreResult};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};

pub(super) enum PlayerCommand {
    Play {
        id: String,
        broadcast: Option<String>,
        source_index: usize,
        collection: Option<PlaybackCollection>,
    },
    Restore {
        id: String,
        position: Duration,
        volume: u8,
        collection: Option<(PlaybackCollection, usize)>,
    },
    Pause,
    Resume,
    Stop,
    Seek(Duration),
    Volume(u8),
    Settings {
        previous: Box<AppSettings>,
        next: Box<AppSettings>,
    },
    Refresh,
    StateChanged,
}

impl PlayerCommand {
    fn is_transport(&self) -> bool {
        matches!(self, Self::Pause | Self::Resume | Self::Stop)
    }
}

pub(super) struct LivePlayer {
    commands: Arc<mpsc::Sender<PlayerCommand>>,
    refresh_pending: bool,
    transport_pending: usize,
    play_pending: usize,
    seek_pending: bool,
    volume_pending: bool,
    supports_volume: bool,
    supports_settings: bool,
    pub(super) notifies_state_changes: bool,
}

impl LivePlayer {
    pub(super) fn new(
        mut engine: Box<dyn PlaybackEngine>,
        save: Option<SettingsWriter>,
        cx: &mut Context<CortlandApp>,
    ) -> Self {
        let (commands, work) = mpsc::channel();
        let commands = Arc::new(commands);
        let weak_commands = Arc::downgrade(&commands);
        let state_change_pending = Arc::new(AtomicBool::new(false));
        let pending = state_change_pending.clone();
        let notifies_state_changes = engine.notify_on_state_change(Box::new(move || {
            if let Some(commands) = weak_commands.upgrade()
                && !pending.swap(true, Ordering::Relaxed)
            {
                let _ = commands.send(PlayerCommand::StateChanged);
            }
        }));
        let (updates, results) = async_channel::unbounded();
        let supports_volume = engine.supports_volume();
        let supports_settings = save.is_some();
        std::thread::spawn(move || {
            while let Ok(command) = work.recv() {
                let result = match &command {
                    PlayerCommand::Play { id, broadcast, .. } => match broadcast {
                        Some(url) => engine.play_broadcast(id, url),
                        None => engine.play_track(id),
                    },
                    PlayerCommand::Restore {
                        id,
                        position,
                        volume,
                        ..
                    } => {
                        let volume = if supports_volume {
                            engine.set_volume(*volume)
                        } else {
                            Ok(())
                        };
                        volume.and_then(|()| engine.play_track_at(id, *position, false))
                    }
                    PlayerCommand::Pause => engine.pause(),
                    PlayerCommand::Resume => engine.resume(),
                    PlayerCommand::Stop => {
                        engine.pause().and_then(|()| engine.seek(Duration::ZERO))
                    }
                    PlayerCommand::Seek(position) => engine.seek(*position),
                    PlayerCommand::Volume(volume) => engine.set_volume(*volume),
                    PlayerCommand::Settings { previous, next } => {
                        let result = save
                            .as_ref()
                            .ok_or(cortland_core::CoreError::Unavailable("Playback settings"))
                            .and_then(|save| {
                                let save = save.lock().expect("settings writer");
                                save((**next).clone())?;
                                if let Err(error) = engine.set_playback_settings(next.playback) {
                                    save((**previous).clone())?;
                                    return Err(error);
                                }
                                Ok(())
                            });
                        if updates
                            .send_blocking((
                                command,
                                result.map(|()| engine.state()),
                                std::time::Instant::now(),
                            ))
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }
                    PlayerCommand::Refresh | PlayerCommand::StateChanged => {
                        if matches!(command, PlayerCommand::StateChanged) {
                            // Clear before sampling so a change during refresh can queue another wake.
                            state_change_pending.store(false, Ordering::Relaxed);
                        }
                        if updates
                            .send_blocking((command, engine.refresh(), std::time::Instant::now()))
                            .is_err()
                        {
                            break;
                        }
                        continue;
                    }
                }
                .map(|()| engine.state());
                if updates
                    .send_blocking((command, result, std::time::Instant::now()))
                    .is_err()
                {
                    break;
                }
            }
        });
        cx.spawn(async move |this, cx| {
            while let Ok((command, result, sampled_at)) = results.recv().await {
                if this
                    .update(cx, |app, cx| {
                        app.apply_player_update(command, result, sampled_at, cx)
                    })
                    .is_err()
                {
                    return;
                }
            }
            let _ = this.update(cx, |app, cx| {
                if app.live_player.is_some() {
                    app.player_disconnected();
                    cx.notify();
                }
                app.settings_player_disconnected(cx);
            });
        })
        .detach();
        Self {
            commands,
            refresh_pending: false,
            transport_pending: 0,
            play_pending: 0,
            seek_pending: false,
            volume_pending: false,
            supports_volume,
            supports_settings,
            notifies_state_changes,
        }
    }
}

#[derive(PartialEq, Eq)]
struct PlaybackSessionKey {
    track_id: String,
    volume: u8,
    last_nonzero_volume: u8,
    shuffle: bool,
    repeat: RepeatMode,
    queue: Arc<Vec<QueuedTrack>>,
    cursor: Option<usize>,
    collection: Option<PlaybackCollection>,
    loading_playlist_queue: bool,
    queue_collection: Option<PlaybackCollection>,
    station_id: Option<String>,
}

pub struct PlaybackCheckpoint {
    session: PlaybackSessionKey,
    pub position: Duration,
    pub playing: bool,
    pub position_epoch: u64,
}

impl PlaybackCheckpoint {
    pub fn same_session(&self, other: &Self) -> bool {
        self.session == other.session
    }
}

impl CortlandApp {
    pub fn playback_checkpoint(&self) -> Option<PlaybackCheckpoint> {
        // Wait for the engine to commit the track and position.
        if self
            .live_player
            .as_ref()
            .is_some_and(|player| player.play_pending > 0 || player.seek_pending)
        {
            return None;
        }
        let track_id = self.playback.current_track_id.clone()?;
        if self
            .stations
            .broadcast_track()
            .is_some_and(|station| station.id == track_id)
        {
            return None;
        }
        Some(PlaybackCheckpoint {
            session: PlaybackSessionKey {
                track_id,
                volume: self.playback.volume,
                last_nonzero_volume: self.last_nonzero_volume,
                shuffle: self.playback.shuffle,
                repeat: self.playback.repeat,
                queue: self.playback_order.clone(),
                cursor: self.queue_index(),
                collection: self
                    .playing_collection
                    .as_ref()
                    .map(|(source, _)| source.clone()),
                loading_playlist_queue: self.playlist_queue_progress.is_some(),
                queue_collection: self.queue_collection.clone(),
                station_id: self.stations.queue_id().map(str::to_owned),
            },
            position: self.playback.position,
            playing: self.playback.is_playing,
            position_epoch: self.playback_position_epoch,
        })
    }

    pub fn playback_session(&self) -> Option<PlaybackSession> {
        let PlaybackCheckpoint {
            session, position, ..
        } = self.playback_checkpoint()?;
        let mut seen = HashSet::new();
        let tracks = self
            .current_track()
            .into_iter()
            .chain(
                session
                    .queue
                    .iter()
                    .filter_map(|entry| self.library_track(&entry.id)),
            )
            .filter(|track| seen.insert(track.id.as_str()))
            .cloned()
            .collect();
        Some(PlaybackSession {
            track_id: session.track_id,
            position,
            volume: session.volume,
            last_nonzero_volume: session.last_nonzero_volume,
            shuffle: session.shuffle,
            repeat: session.repeat,
            queue: session.queue.as_ref().clone(),
            cursor: session.cursor,
            collection: session.collection,
            loading_playlist_queue: session.loading_playlist_queue,
            queue_collection: session.queue_collection,
            station_id: session.station_id,
            tracks,
        })
    }

    pub fn restore_playback(&mut self, session: PlaybackSession, cx: &mut Context<Self>) {
        let source_index = session
            .cursor
            .and_then(|index| session.queue.get(index))
            .or_else(|| {
                session
                    .queue
                    .iter()
                    .find(|track| track.id == session.track_id)
            })
            .map(|track| track.source_index);
        let collection = session.collection.clone().zip(source_index);
        if let Some(live) = &mut self.live {
            if self.live_player.is_none() {
                return;
            }
            live.restore_queue_tracks(session.tracks);
            self.send_player(
                PlayerCommand::Restore {
                    id: session.track_id,
                    position: session.position,
                    volume: session.volume.min(100),
                    collection,
                },
                cx,
            );
        } else {
            let Some(track) = self
                .library_track(&session.track_id)
                .or_else(|| {
                    session
                        .tracks
                        .iter()
                        .find(|track| track.id == session.track_id)
                })
                .cloned()
            else {
                return;
            };
            self.queued_track_details.extend(
                session
                    .tracks
                    .into_iter()
                    .map(|track| (track.id.clone(), track)),
            );
            self.start_track(&track);
            self.playing_collection = collection;
            self.ad_hoc_playing_track = Some(track);
            self.playback.position = session.position.min(self.playback.duration);
            self.playback.is_playing = false;
        }
        self.queue_generation = self.queue_generation.wrapping_add(1);
        self.autoplay = Autoplay::Ready;
        self.playback_order = Arc::new(session.queue);
        self.queue_collection = session.queue_collection.or(session.collection);
        self.playlist_queue_progress = None;
        self.queue_cursor = session.cursor;
        if let Some(id) = session.station_id {
            self.stations.restore_queue(id, &self.playback_order);
            if let Some(cursor) = self.queue_cursor {
                self.refill_station_queue(cursor, false, cx);
            }
        }
        self.playback.volume = session.volume.min(100);
        self.last_nonzero_volume = session.last_nonzero_volume.clamp(1, 100);
        self.playback.shuffle = session.shuffle;
        self.playback.repeat = session.repeat;
        if session.loading_playlist_queue
            && !session.shuffle
            && self.live.is_some()
            && let Some(source) = self
                .queue_collection
                .as_ref()
                .filter(|source| source.kind == CollectionKind::Playlist)
        {
            let id = source.id.clone();
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
            self.load_collection(id, cx);
        }
        cx.notify();
    }

    pub fn media_session_state(&self) -> MediaSessionState<'_> {
        let track = self.current_track();
        let artwork_url = track
            .and_then(|track| track.artwork_url.as_deref())
            .or_else(|| self.playing_album()?.artwork_url.as_deref())
            .or_else(|| {
                self.canonical_album_for_track(track?)?
                    .artwork_url
                    .as_deref()
            });
        MediaSessionState {
            track,
            artwork_url,
            playing: self.playback.is_playing && !self.playback.is_buffering,
            position: self.playback.position,
            duration: self.playback.duration,
            volume: self.playback.volume,
            repeat: self.playback.repeat,
            shuffle: self.playback.shuffle,
            can_skip: self.playback_order.len() > 1 && !self.playback_pending(),
            can_seek: self.can_seek() && !self.playback_pending(),
        }
    }

    pub fn media_artwork_provider(&self) -> Option<&Arc<dyn CatalogProvider>> {
        self.live.as_ref().map(|live| &live.provider)
    }

    pub fn handle_media_command(&mut self, command: MediaCommand, cx: &mut Context<Self>) {
        match command {
            MediaCommand::Play if !self.playback.is_playing && !self.waiting_on_playlist() => {
                self.toggle_play_pause(cx)
            }
            MediaCommand::Pause if self.live_play_is_pending() => {
                self.send_player(PlayerCommand::Pause, cx);
                cx.notify();
            }
            MediaCommand::Pause if self.playback.is_playing || self.waiting_on_playlist() => {
                self.toggle_transport(cx)
            }
            MediaCommand::Toggle => self.toggle_play_pause(cx),
            MediaCommand::Stop
                if self.live_player.is_some()
                    && (self.playback.current_track_id.is_some()
                        || self.live_play_is_pending()) =>
            {
                if self.waiting_on_playlist() {
                    self.toggle_transport(cx);
                }
                self.send_player(PlayerCommand::Stop, cx);
                cx.notify();
            }
            MediaCommand::Stop if !self.playback_pending() => {
                if self.playback.is_playing || self.waiting_on_playlist() {
                    self.toggle_transport(cx);
                }
                self.seek_to(Duration::ZERO, cx);
            }
            MediaCommand::Next if !self.playback_pending() => self.next_track(cx),
            MediaCommand::Previous if !self.playback_pending() => self.prev_track(cx),
            MediaCommand::SeekTo(position) if !self.playback_pending() => {
                self.seek_to(position, cx)
            }
            MediaCommand::SeekBy(delta) if delta.is_finite() && !self.playback_pending() => {
                let seconds = (self.playback.position.as_secs_f64() + delta)
                    .clamp(0., self.playback.duration.as_secs_f64());
                self.seek_to(Duration::from_secs_f64(seconds), cx);
            }
            MediaCommand::SetVolume(volume) => self.set_volume(volume.min(100), cx),
            MediaCommand::SetShuffle(shuffle) if shuffle != self.playback.shuffle => {
                self.toggle_shuffle(cx);
            }
            MediaCommand::SetRepeat(repeat) => self.set_repeat(repeat, cx),
            _ => {}
        }
    }

    pub(super) fn set_repeat(&mut self, repeat: RepeatMode, cx: &mut Context<Self>) {
        if self.playback.repeat != repeat {
            self.playback.repeat = repeat;
            cx.notify();
        }
    }

    pub(super) fn supports_playback_settings(&self) -> bool {
        self.is_live_connected()
            && self
                .live_player
                .as_ref()
                .is_some_and(|player| player.supports_settings)
    }

    pub(super) fn send_settings(&mut self, previous: AppSettings, next: AppSettings) -> bool {
        let sent = self.live_player.as_ref().is_some_and(|player| {
            player
                .commands
                .send(PlayerCommand::Settings {
                    previous: Box::new(previous),
                    next: Box::new(next),
                })
                .is_ok()
        });
        if !sent {
            self.player_disconnected();
        }
        sent
    }

    pub(super) fn send_player(&mut self, command: PlayerCommand, cx: &mut Context<Self>) {
        if matches!(command, PlayerCommand::Play { .. } | PlayerCommand::Resume) {
            self.close_music_video(cx);
        }
        let Some(player) = &mut self.live_player else {
            self.playback_error =
                Some("Apple Music playback is unavailable on this device.".into());
            return;
        };
        let playing = matches!(
            command,
            PlayerCommand::Play { .. } | PlayerCommand::Restore { .. }
        );
        let seeking = matches!(command, PlayerCommand::Seek(_));
        let transport = command.is_transport();
        if player.commands.send(command).is_err() {
            self.player_disconnected();
        } else if playing {
            player.play_pending += 1;
            self.playback_error = None;
        } else if seeking {
            player.seek_pending = true;
        } else if transport {
            player.transport_pending += 1;
        }
    }

    fn apply_player_update(
        &mut self,
        command: PlayerCommand,
        result: CoreResult<PlaybackState>,
        sampled_at: std::time::Instant,
        cx: &mut Context<Self>,
    ) {
        if let PlayerCommand::Settings { next, .. } = &command {
            match result {
                Ok(_) => self.finish_settings((**next).clone(), Ok(()), cx),
                Err(error) => {
                    self.finish_settings((**next).clone(), Err(error), cx);
                    return;
                }
            }
        }
        let refresh = matches!(
            command,
            PlayerCommand::Refresh | PlayerCommand::StateChanged
        );
        let Some(player) = &mut self.live_player else {
            return;
        };
        if matches!(command, PlayerCommand::Refresh) {
            player.refresh_pending = false;
        }
        if command.is_transport() {
            player.transport_pending -= 1;
            cx.notify();
        }
        if matches!(
            command,
            PlayerCommand::Play { .. } | PlayerCommand::Restore { .. }
        ) {
            player.play_pending -= 1;
            cx.notify();
        }
        if matches!(command, PlayerCommand::Seek(_)) {
            player.seek_pending = false;
            cx.notify();
        }
        if let PlayerCommand::Volume(sent) = command {
            player.volume_pending = false;
            let desired = self.playback.volume;
            if desired != sent {
                self.request_volume(desired);
            }
        }
        let Some(player) = &self.live_player else {
            cx.notify();
            return;
        };
        match result {
            Ok(mut state) => {
                let changed_track = state.current_track_id != self.playback.current_track_id;
                if !player.seek_pending
                    && (changed_track
                        || state.position != self.playback.position
                        || state.is_playing != self.playback.is_playing
                        || state.is_buffering != self.playback.is_buffering
                        || matches!(command, PlayerCommand::Seek(_)))
                {
                    self.playback_sampled_at = sampled_at;
                }
                let finished = state.finished && !self.playback.finished && !player.seek_pending;
                if changed_track
                    || matches!(
                        command,
                        PlayerCommand::Play { .. } | PlayerCommand::Seek(_) | PlayerCommand::Stop
                    )
                {
                    self.playback_position_epoch = self.playback_position_epoch.wrapping_add(1);
                    self.scrub_epoch.set(self.scrub_epoch.get().wrapping_add(1));
                    self.scrub_active = false;
                    self.seek_task = None;
                }
                match &command {
                    PlayerCommand::Play {
                        id,
                        source_index,
                        collection,
                        ..
                    } if state.current_track_id.as_ref() == Some(id) => {
                        self.playing_collection =
                            collection.clone().map(|source| (source, *source_index));
                        self.queue_cursor = self.playback_order.iter().position(|track| {
                            let source = self
                                .queue_collection
                                .as_ref()
                                .filter(|_| track.placement.is_none());
                            source == collection.as_ref()
                                && track.id == *id
                                && track.source_index == *source_index
                        });
                    }
                    PlayerCommand::Restore { id, collection, .. }
                        if state.current_track_id.as_ref() == Some(id) =>
                    {
                        self.playing_collection.clone_from(collection);
                    }
                    _ if changed_track => self.playing_collection = None,
                    _ => {}
                }
                state.repeat = self.playback.repeat;
                state.shuffle = self.playback.shuffle;
                if player.seek_pending {
                    state.position = self.playback.position;
                }
                if player.volume_pending {
                    state.volume = self.playback.volume;
                }
                if state.volume > 0 {
                    self.last_nonzero_volume = state.volume;
                }
                if self.playback != state || !refresh {
                    self.playback = state;
                    if changed_track {
                        self.load_playing_artwork(cx);
                        self.load_playing_lyrics(false, cx);
                    }
                    if !refresh
                        && (!matches!(command, PlayerCommand::Settings { .. })
                            || self.playback.is_buffering)
                    {
                        self.playback_error = None;
                    }
                    cx.notify();
                }
                if finished
                    && self
                        .live_player
                        .as_ref()
                        .is_some_and(|player| player.play_pending == 0)
                {
                    self.advance_after_track(cx);
                }
            }
            Err(error)
                if !refresh
                    || self.playback.is_playing
                    || self.playback.is_buffering
                    || matches!(error, cortland_core::CoreError::PlaybackSwitch(_)) =>
            {
                if refresh && !matches!(error, cortland_core::CoreError::PlaybackSwitch(_)) {
                    self.clear_live_playback();
                }
                self.playback_error = Some(error.to_string());
                cx.notify();
            }
            Err(_) => {}
        }
    }

    pub(super) fn refresh_player(&mut self, cx: &mut Context<Self>) {
        let Some(player) = &mut self.live_player else {
            return;
        };
        if !player.refresh_pending
            && player.play_pending == 0
            && (self.playback.current_track_id.is_some() || self.playback.is_buffering)
        {
            if player.commands.send(PlayerCommand::Refresh).is_ok() {
                player.refresh_pending = true;
            } else {
                self.player_disconnected();
                cx.notify();
            }
        }
    }

    fn clear_live_playback(&mut self) {
        self.scrub_active = false;
        self.seek_task = None;
        self.playback.is_playing = false;
        self.playback.is_buffering = false;
        self.playback.active_quality = None;
        self.playback.pcm_rate = None;
    }

    fn player_disconnected(&mut self) {
        self.live_player = None;
        self.clear_live_playback();
        self.playback_error = Some("The Apple Music player disconnected.".into());
    }

    pub(crate) fn can_adjust_volume(&self) -> bool {
        self.live.is_none()
            || self
                .live_player
                .as_ref()
                .is_some_and(|player| player.supports_volume)
    }

    pub(super) fn transport_pending(&self) -> bool {
        self.live_player
            .as_ref()
            .is_some_and(|player| player.transport_pending > 0)
    }

    pub(crate) fn playback_pending(&self) -> bool {
        self.live_play_is_pending()
            || self
                .live_player
                .as_ref()
                .is_some_and(|player| player.seek_pending)
    }

    pub(crate) fn live_play_is_pending(&self) -> bool {
        self.playback.is_buffering
            || self
                .live_player
                .as_ref()
                .is_some_and(|player| player.play_pending > 0)
    }

    pub(super) fn can_seek(&self) -> bool {
        !self.playback.duration.is_zero()
            && (self.live.is_none()
                || self
                    .live_player
                    .as_ref()
                    .is_some_and(|player| player.play_pending == 0 && !player.seek_pending))
    }

    fn waiting_on_playlist(&self) -> bool {
        self.playlist_queue_progress == Some(PlaylistQueueProgress::Waiting)
    }

    pub(super) fn toggle_transport(&mut self, cx: &mut Context<Self>) {
        if self.stations.cancel_waiting() {
            cx.notify();
            return;
        }
        if self.playback.finished && self.stations.has_queue() {
            self.next_track(cx);
            return;
        }
        if self.waiting_on_playlist() {
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
            cx.notify();
            return;
        }
        if self.playback_pending() {
            return;
        }
        if self.live.is_some() {
            let command = if self.playback.is_playing {
                PlayerCommand::Pause
            } else {
                PlayerCommand::Resume
            };
            self.send_player(command, cx);
        } else {
            if self.playback.finished {
                self.restart_track_position();
            }
            if self.playback.is_playing {
                self.playback.position = self.playback_playhead().0;
            }
            self.playback.is_playing = !self.playback.is_playing;
            self.playback_sampled_at = std::time::Instant::now();
        }
        cx.notify();
    }

    pub(super) fn set_volume(&mut self, volume: u8, cx: &mut Context<Self>) {
        if !self.can_adjust_volume() || self.playback.volume == volume {
            return;
        }
        self.playback.volume = volume;
        if volume > 0 {
            self.last_nonzero_volume = volume;
        }
        self.request_volume(volume);
        cx.notify();
    }

    fn request_volume(&mut self, volume: u8) {
        let Some(player) = &mut self.live_player else {
            return;
        };
        // Keep only the newest level while the worker applies the current one.
        if !player.volume_pending {
            if player.commands.send(PlayerCommand::Volume(volume)).is_ok() {
                player.volume_pending = true;
            } else {
                self.player_disconnected();
            }
        }
    }

    pub(super) fn render_playback_error(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = self.theme;
        let shown = self.playback_error.is_some();
        let opacity = spring(
            "playback-error",
            if shown { 1.0f32 } else { 0.0 },
            Spring::new(Duration::from_millis(160)).with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let message = self.playback_error.as_ref()?;
        Some(
            div()
                .absolute()
                .left_4()
                .right_4()
                .bottom_24()
                .px_3()
                .py_2()
                .opacity(opacity.clamp(0., 1.))
                .rounded_md()
                .bg(theme.sidebar_surface)
                .text_color(theme.text_primary)
                .flex()
                .justify_between()
                .items_center()
                .gap_3()
                .child(message.clone())
                .child(
                    gpui_kit::base::Link::new("dismiss-player-error")
                        .child("Dismiss")
                        .text_color(theme.accent_text)
                        .on_click(cx.listener(|app, _, _, cx| {
                            app.playback_error = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}
