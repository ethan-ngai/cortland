use super::*;
use cortland_core::media_session::{MediaCommand, MediaSessionState};
use cortland_core::{CatalogProvider, CoreResult};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    mpsc,
};
use std::time::Instant;

const SKIP_MOMENTUM_WINDOW: Duration = Duration::from_secs(6);

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum SkipDirection {
    Forward,
    Backward,
}

#[derive(Default)]
pub(super) struct SkipMomentum {
    last_direction: Option<SkipDirection>,
    last_skip_at: Option<Instant>,
    streak: u8,
}

impl SkipMomentum {
    pub(super) fn record(&mut self, direction: SkipDirection, now: Instant) {
        if self
            .last_skip_at
            .is_some_and(|at| now.saturating_duration_since(at) <= SKIP_MOMENTUM_WINDOW)
            && self.last_direction == Some(direction)
        {
            self.streak = self.streak.saturating_add(1).min(4);
        } else {
            self.last_direction = Some(direction);
            self.streak = 1;
        }
        self.last_skip_at = Some(now);
    }

    pub(super) fn prefetch_offsets(&self, now: Instant) -> &'static [isize] {
        let active = self
            .last_skip_at
            .is_some_and(|at| now.saturating_duration_since(at) <= SKIP_MOMENTUM_WINDOW);
        if !active {
            return &[1, -1];
        }
        match (self.last_direction, self.streak) {
            (Some(SkipDirection::Forward), 2..) => &[1, 2, 3, -1],
            (Some(SkipDirection::Forward), _) => &[1, 2, -1],
            (Some(SkipDirection::Backward), 2..) => &[-1, -2, -3, 1],
            (Some(SkipDirection::Backward), _) => &[-1, -2, 1],
            (None, _) => &[1, -1],
        }
    }
}

// Play acknowledges the new ID before audio is ready. Wait for the
// buffering transition (or a paused restore's duration) before doing extra I/O.
fn queue_preparation_ready(state: &PlaybackState, pending_plays: usize) -> bool {
    pending_plays == 0
        && !state.is_buffering
        && (state.current_track_id.is_none() || !state.duration.is_zero())
}

pub(super) enum PlayerCommand {
    Play {
        id: String,
        broadcast: Option<String>,
        source_index: usize,
        collection: Option<PlaybackCollection>,
        location: QueuePlayback,
    },
    Superseded(Box<PlayerCommand>),
    Prefetch(String),
    PrepareNext {
        id: Option<String>,
        seconds: u8,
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
    ClearTrack,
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

    fn changes_track(&self) -> bool {
        matches!(
            self,
            Self::Play { .. } | Self::Restore { .. } | Self::ClearTrack
        )
    }
}

pub(super) enum PlaybackNotice {
    SignIn,
    Message(String),
}

impl From<cortland_core::CoreError> for PlaybackNotice {
    fn from(error: cortland_core::CoreError) -> Self {
        match error {
            cortland_core::CoreError::AuthRequired(_) => Self::SignIn,
            other => Self::Message(other.to_string()),
        }
    }
}

impl From<String> for PlaybackNotice {
    fn from(message: String) -> Self {
        Self::Message(message)
    }
}

impl From<&str> for PlaybackNotice {
    fn from(message: &str) -> Self {
        Self::Message(message.into())
    }
}

pub(super) struct LivePlayer {
    commands: Arc<mpsc::Sender<PlayerCommand>>,
    refresh_pending: bool,
    transport_pending: usize,
    play_pending: usize,
    seek_pending: usize,
    volume_pending: bool,
    pub(super) track_playback: cortland_core::TrackPlayback,
    supports_volume: bool,
    supports_settings: bool,
    pub(super) device_query: Option<fn() -> Vec<String>>,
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
        let track_playback = engine.track_playback();
        let supports_volume = engine.supports_volume();
        let supports_settings = save.is_some();
        let device_query = engine.output_device_query();
        std::thread::spawn(move || {
            let mut backlog = std::collections::VecDeque::new();
            loop {
                let command = match backlog.pop_front() {
                    Some(command) => command,
                    None => match work.recv() {
                        Ok(command) => command,
                        Err(_) => break,
                    },
                };
                while let Ok(next) = work.try_recv() {
                    backlog.push_back(next);
                }
                // Coalesce superseded Play, Seek, or Refresh commands even across intervening
                // Refresh/StateChanged/Prefetch messages so rapid skipping and scrubbing jump
                // directly to the latest target.
                let superseded = match &command {
                    PlayerCommand::Seek(_) => {
                        let mut found = false;
                        for pending in &backlog {
                            match pending {
                                PlayerCommand::Seek(_) => {
                                    found = true;
                                    break;
                                }
                                PlayerCommand::Refresh
                                | PlayerCommand::StateChanged
                                | PlayerCommand::Prefetch(_)
                                | PlayerCommand::PrepareNext { .. }
                                | PlayerCommand::Volume(_) => continue,
                                _ => break,
                            }
                        }
                        found
                    }
                    PlayerCommand::Play { .. } => {
                        let mut found = false;
                        for pending in &backlog {
                            match pending {
                                PlayerCommand::Play { .. } => {
                                    found = true;
                                    break;
                                }
                                PlayerCommand::Refresh
                                | PlayerCommand::StateChanged
                                | PlayerCommand::Prefetch(_)
                                | PlayerCommand::PrepareNext { .. }
                                | PlayerCommand::Volume(_)
                                | PlayerCommand::Seek(_) => continue,
                                _ => break,
                            }
                        }
                        found
                    }
                    PlayerCommand::Refresh => backlog.iter().any(|pending| {
                        matches!(
                            pending,
                            PlayerCommand::Refresh | PlayerCommand::StateChanged
                        )
                    }),
                    _ => false,
                };
                if superseded {
                    if updates
                        .send_blocking((
                            PlayerCommand::Superseded(Box::new(command)),
                            Ok(engine.state()),
                            std::time::Instant::now(),
                        ))
                        .is_err()
                    {
                        break;
                    }
                    continue;
                }
                if let PlayerCommand::Prefetch(id) = &command {
                    engine.prefetch_track(id);
                    continue;
                }
                if let PlayerCommand::PrepareNext { id, seconds } = &command {
                    engine.prepare_transition(id.as_deref(), *seconds);
                    continue;
                }
                let result = match &command {
                    PlayerCommand::Play { id, broadcast, .. } => match broadcast {
                        Some(url) => engine.play_broadcast(id, url),
                        None => engine.play_track(id),
                    },
                    PlayerCommand::Prefetch(_)
                    | PlayerCommand::PrepareNext { .. }
                    | PlayerCommand::Superseded(_) => {
                        unreachable!("handled above")
                    }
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
                    PlayerCommand::ClearTrack => engine.stop(),
                    PlayerCommand::Seek(position) => engine.seek(*position),
                    PlayerCommand::Volume(volume) => engine.set_volume(*volume),
                    PlayerCommand::Settings { previous, next } => {
                        let result = save
                            .as_ref()
                            .ok_or(cortland_core::CoreError::Unavailable("Playback settings"))
                            .and_then(|save| {
                                let save = save.lock().expect("settings writer");
                                save((**next).clone())?;
                                let output_changed = previous.output != next.output;
                                if output_changed
                                    && let Err(error) = engine.set_output_settings(&next.output)
                                {
                                    save((**previous).clone())?;
                                    return Err(error);
                                }
                                if previous.playback != next.playback
                                    && let Err(error) = engine.set_playback_settings(next.playback)
                                {
                                    if output_changed {
                                        let _ = engine.set_output_settings(&previous.output);
                                    }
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
            seek_pending: 0,
            volume_pending: false,
            track_playback,
            supports_volume,
            supports_settings,
            device_query,
            notifies_state_changes,
        }
    }
}

#[derive(PartialEq, Eq)]
struct PlaybackSessionKey {
    history: Arc<Vec<HistoryEntry>>,
    history_cursor: Option<usize>,
    track_id: String,
    volume: u8,
    last_nonzero_volume: u8,
    shuffle: bool,
    repeat: RepeatMode,
    queue: Arc<Vec<QueuedTrack>>,
    cursor: Option<usize>,
    collection: Option<PlaybackCollection>,
    loading_playlist_queue: bool,
    playlist_queue_loaded: usize,
    queue_pins: Vec<usize>,
    queue_stopped: bool,
    autoplay_cleared: bool,
    queue_collection: Option<PlaybackCollection>,
    queue_list: Option<cortland_core::PlaybackList>,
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

    pub fn queue(&self) -> &Arc<Vec<QueuedTrack>> {
        &self.session.queue
    }

    pub fn history(&self) -> &Arc<Vec<HistoryEntry>> {
        &self.session.history
    }

    /// The transport and queue state without its queue, history or track lists.
    pub fn state(&self) -> PlaybackSession {
        let session = &self.session;
        PlaybackSession {
            history: Vec::new(),
            history_cursor: session.history_cursor,
            track_id: session.track_id.clone(),
            position: self.position,
            volume: session.volume,
            last_nonzero_volume: session.last_nonzero_volume,
            shuffle: session.shuffle,
            repeat: session.repeat,
            queue: Vec::new(),
            cursor: session.cursor,
            collection: session.collection.clone(),
            loading_playlist_queue: session.loading_playlist_queue,
            playlist_queue_loaded: Some(session.playlist_queue_loaded),
            queue_pins: session.queue_pins.clone(),
            queue_stopped: session.queue_stopped,
            autoplay_cleared: session.autoplay_cleared,
            queue_collection: session.queue_collection.clone(),
            queue_list: session.queue_list.clone(),
            station_id: session.station_id.clone(),
            tracks: Vec::new(),
        }
    }
}

impl CortlandApp {
    pub fn playback_checkpoint(&self) -> Option<PlaybackCheckpoint> {
        // Wait for the engine to commit the track and position.
        if self
            .live_player
            .as_ref()
            .is_some_and(|player| player.play_pending > 0 || player.seek_pending > 0)
        {
            return None;
        }
        let track_id = self.playback.current_track_id.clone().unwrap_or_default();
        if self
            .stations
            .broadcast_track()
            .is_some_and(|station| station.id == track_id)
        {
            return None;
        }
        let mut queue_pins = self.queue_pins.iter().copied().collect::<Vec<_>>();
        queue_pins.sort_unstable();
        Some(PlaybackCheckpoint {
            session: PlaybackSessionKey {
                history: self.playback_history.clone(),
                history_cursor: self.history_cursor,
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
                playlist_queue_loaded: self.playlist_queue_loaded,
                queue_pins,
                queue_stopped: self.queue_stopped || self.playback.finished,
                autoplay_cleared: self.autoplay.cleared,
                queue_collection: self.queue_collection().cloned(),
                queue_list: self.queue_list().cloned(),
                station_id: self.stations.queue_id().map(str::to_owned),
            },
            position: self.playback.position,
            playing: self.playback.is_playing,
            position_epoch: self.playback_position_epoch,
        })
    }

    /// Details for the current track and the given queue rows. Rows that repeat
    /// the current track are skipped because its playing details take precedence.
    pub fn playback_tracks<'a>(
        &'a self,
        rows: &'a [QueuedTrack],
    ) -> impl Iterator<Item = &'a Track> {
        let current = self.current_track();
        current.into_iter().chain(
            rows.iter()
                .filter(move |row| current.is_none_or(|track| track.id != row.id))
                .filter_map(|row| self.library_track(&row.id)),
        )
    }

    pub fn restore_playback(&mut self, mut session: PlaybackSession, cx: &mut Context<Self>) {
        self.track_playback().filter_session(&mut session);
        let dropped = session
            .history
            .len()
            .saturating_sub(cortland_core::model::HISTORY_LIMIT);
        session.history.drain(..dropped);
        let history_cursor = session
            .history_cursor
            .and_then(|i| i.checked_sub(dropped))
            .filter(|&i| {
                session
                    .history
                    .get(i)
                    .is_some_and(|entry| entry.track.id == session.track_id)
            });
        let cursor = session
            .cursor
            .filter(|&index| index < session.queue.len())
            .or_else(|| {
                session
                    .queue
                    .iter()
                    .position(|track| track.id == session.track_id)
            });
        let source_index = cursor
            .and_then(|index| session.queue.get(index))
            .filter(|entry| entry.id == session.track_id)
            .map(|entry| entry.source_index);
        let collection = match history_cursor {
            Some(i) => session.history[i].collection.clone(),
            None => session.collection.clone().zip(source_index),
        };
        let track_id = session.track_id;
        self.replace_queue(
            session.queue,
            session.queue_list.map(QueueSource::List).or_else(|| {
                session
                    .queue_collection
                    .or(session.collection)
                    .map(QueueSource::Collection)
            }),
        );
        self.queue_cursor = cursor;
        self.playback_history = Arc::new(session.history);
        self.history_cursor = history_cursor;
        self.history_pending = history_cursor.is_none()
            && self
                .playback_history
                .last()
                .is_none_or(|entry| entry.track.id != track_id);
        self.queue_pins.extend(session.queue_pins);
        self.queue_stopped = session.queue_stopped;
        self.autoplay.cleared = session.autoplay_cleared;
        self.playlist_queue_loaded = session.playlist_queue_loaded.unwrap_or_else(|| {
            self.playback_order
                .iter()
                .filter(|entry| entry.placement.is_none())
                .map(|entry| entry.source_index.saturating_add(1))
                .max()
                .unwrap_or(0)
        });
        if let Some(live) = &mut self.live {
            live.restore_queue_tracks(session.tracks);
            if !track_id.is_empty() {
                self.send_player(
                    PlayerCommand::Restore {
                        id: track_id,
                        position: session.position,
                        volume: session.volume.min(100),
                        collection,
                    },
                    cx,
                );
            }
        } else {
            self.queued_track_details.extend(
                session
                    .tracks
                    .into_iter()
                    .map(|track| (track.id.clone(), track)),
            );
            if let Some(track) = self.library_track(&track_id).cloned() {
                self.start_track(&track);
                self.playing_collection = collection;
                self.playback.position = session.position.min(self.playback.duration);
            } else {
                self.playback.current_track_id = None;
            }
            self.playback.is_playing = false;
        }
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
            && self.live.is_some()
            && let Some(id) = self
                .queue_list()
                .and_then(|list| list.id.strip_prefix("artist:"))
                .map(str::to_owned)
        {
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
            self.load_artist(id.clone(), cx);
            if !self.artist_songs_loading(&id) {
                self.finish_artist_songs(&id, cx);
            }
        } else if session.loading_playlist_queue
            && !session.shuffle
            && self.live.is_some()
            && let Some(source) = self
                .queue_collection()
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
            position_epoch: self.playback_position_epoch,
            duration: self.playback.duration,
            volume: self.playback.volume,
            repeat: self.playback.repeat,
            shuffle: self.playback.shuffle,
            can_skip: !self.playback_pending()
                && self.stations.broadcast_track().is_none()
                && (self.has_upcoming_tracks()
                    || self.stations.has_queue()
                    || self.playlist_queue_progress.is_some()
                    || self.playback.repeat == RepeatMode::All
                    || self.playback.repeat == RepeatMode::Off
                        && self.autoplay_enabled()
                        && track.is_some()),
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
            MediaCommand::Pause
                if self.playback.is_playing
                    || self.waiting_on_playlist()
                    || self.autoplay_is_waiting() =>
            {
                self.toggle_transport(cx)
            }
            MediaCommand::Toggle => self.toggle_play_pause(cx),
            MediaCommand::Stop
                if self.live_player.is_some()
                    && (self.playback.current_track_id.is_some()
                        || self.live_play_is_pending()) =>
            {
                self.cancel_autoplay_waiting();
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
            MediaCommand::Next => self.next_track(cx),
            MediaCommand::Previous => self.prev_track(cx),
            MediaCommand::SeekTo(position) => self.seek_to(position, cx),
            MediaCommand::SeekBy(delta) if delta.is_finite() => {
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
            self.repeat_changed(cx);
            self.prepare_playback_boundary();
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
        let changes_track = command.changes_track();
        let seeking = matches!(command, PlayerCommand::Seek(_));
        let transport = command.is_transport();
        if player.commands.send(command).is_err() {
            self.player_disconnected();
        } else if changes_track {
            player.play_pending += 1;
            self.playback_error = None;
        } else if seeking {
            player.seek_pending += 1;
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
        let (command, superseded) = match command {
            PlayerCommand::Superseded(command) => (*command, true),
            command => (command, false),
        };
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
        if command.changes_track() {
            player.play_pending -= 1;
            cx.notify();
        }
        if matches!(command, PlayerCommand::Seek(_)) {
            player.seek_pending = player.seek_pending.saturating_sub(1);
            cx.notify();
        }
        if superseded {
            return;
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
                let became_ready = !queue_preparation_ready(&self.playback, 0)
                    && queue_preparation_ready(&state, player.play_pending);
                let changed_track = state.current_track_id != self.playback.current_track_id;
                let finished_buffering = self.playback.is_buffering && !state.is_buffering;
                if player.seek_pending == 0
                    && (changed_track
                        || state.position != self.playback.position
                        || state.is_playing != self.playback.is_playing
                        || state.is_buffering != self.playback.is_buffering
                        || matches!(command, PlayerCommand::Seek(_)))
                {
                    self.playback_sampled_at = sampled_at;
                }
                let finished =
                    state.finished && !self.playback.finished && player.seek_pending == 0;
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
                state.repeat = self.playback.repeat;
                state.shuffle = self.playback.shuffle;
                if player.seek_pending > 0 {
                    state.position = self.playback.position;
                }
                if player.volume_pending {
                    state.volume = self.playback.volume;
                }
                if state.volume > 0 {
                    self.last_nonzero_volume = state.volume;
                }
                if self.playback != state || !refresh {
                    let previous = self.playback.position;
                    let only_position = refresh
                        && !self.history_pending
                        && only_position_changed(&self.playback, &state);
                    self.playback = state;
                    match &command {
                        PlayerCommand::Play {
                            id,
                            source_index,
                            collection,
                            location,
                            ..
                        } if self.playback.current_track_id.as_ref() == Some(id) => {
                            self.confirm_queue_play(
                                id,
                                *source_index,
                                collection.clone(),
                                *location,
                            );
                            self.prepare_autoplay(cx);
                        }
                        PlayerCommand::Restore { id, collection, .. }
                            if self.playback.current_track_id.as_ref() == Some(id) =>
                        {
                            self.playing_collection.clone_from(collection);
                            self.prepare_autoplay(cx);
                        }
                        _ if changed_track => self.playing_collection = None,
                        _ => {}
                    }
                    if matches!(command, PlayerCommand::Stop | PlayerCommand::ClearTrack) {
                        self.history_pending = true;
                    }
                    if self.playback.is_playing
                        && command.changes_track()
                        && self.skips_explicit()
                        && self.current_track().is_some_and(|song| song.explicit)
                    {
                        // The preference may have changed while the worker was opening this song.
                        self.stop_at_queue_end(cx);
                    }
                    self.record_playback_history();
                    if changed_track {
                        self.load_playing_artwork(cx);
                    }
                    if changed_track || finished_buffering || command.changes_track() {
                        self.load_playing_lyrics(false, cx);
                    }
                    if changed_track || became_ready {
                        self.prefetch_upcoming_track();
                    } else if command.changes_track()
                        || matches!(command, PlayerCommand::Settings { .. })
                    {
                        self.prepare_playback_boundary();
                    }
                    if !refresh
                        && (!matches!(command, PlayerCommand::Settings { .. })
                            || self.playback.is_buffering)
                    {
                        self.playback_error = None;
                    }
                    if only_position {
                        self.notify_progress(previous, cx);
                    } else {
                        cx.notify();
                    }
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
                    || matches!(
                        error,
                        cortland_core::CoreError::PlaybackSwitch(_)
                            | cortland_core::CoreError::AuthRequired(_)
                    ) =>
            {
                if refresh && !matches!(error, cortland_core::CoreError::PlaybackSwitch(_)) {
                    self.clear_live_playback();
                }
                // A media denial says nothing about library access. Only the
                // notice’s explicit sign-in action may leave the current player.
                self.playback_error = Some(error.into());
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

    pub(super) fn clear_finished_track(&mut self, cx: &mut Context<Self>) {
        if self.playback.current_track_id.is_none() {
            return;
        }
        self.replace_queue(Vec::new(), None);
        if self.live_player.is_some() {
            self.send_player(PlayerCommand::ClearTrack, cx);
        } else {
            self.restart_track_position();
            self.clear_live_playback();
            self.playback.current_track_id = None;
            self.playback.duration = Duration::ZERO;
            self.playing_collection = None;
            self.history_pending = true;
            self.load_fullscreen_artwork(cx);
        }
        cx.notify();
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
                .is_some_and(|player| player.seek_pending > 0)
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
                    .is_some_and(|player| player.play_pending == 0))
    }

    pub(super) fn prepare_playback_boundary(&self) {
        if let Some(player) = &self.live_player
            && queue_preparation_ready(&self.playback, player.play_pending)
        {
            let id = self.next_boundary_track_id().map(str::to_owned);
            let behavior = &self.app_settings().playback_behavior;
            let seconds = if behavior.crossfade_enabled {
                behavior.crossfade_secs
            } else {
                0
            };
            let _ = player
                .commands
                .send(PlayerCommand::PrepareNext { id, seconds });
        }
    }

    pub(super) fn prefetch_upcoming_track(&self) {
        self.prepare_playback_boundary();
        let Some(player) = &self.live_player else {
            return;
        };
        if !queue_preparation_ready(&self.playback, player.play_pending)
            || self.stations.broadcast_track().is_some()
        {
            return;
        }
        let len = self.playback_order.len();
        if len <= 1 {
            return;
        }
        let Some(index) = self.queue_index() else {
            return;
        };
        let wrap = self.playback.repeat == RepeatMode::All;
        let current_id = self.playback.current_track_id.as_deref();
        let mut scheduled = Vec::with_capacity(4);
        for &offset in self.skip_momentum.prefetch_offsets(Instant::now()) {
            let target = index as isize + offset;
            let resolved = if target >= 0 && (target as usize) < len {
                Some(target as usize)
            } else if wrap {
                Some(target.rem_euclid(len as isize) as usize)
            } else {
                None
            };
            let Some(next) = resolved.and_then(|idx| self.playback_order.get(idx)) else {
                continue;
            };
            if current_id == Some(next.id.as_str()) || scheduled.contains(&next.id.as_str()) {
                continue;
            }
            scheduled.push(next.id.as_str());
            let _ = player
                .commands
                .send(PlayerCommand::Prefetch(next.id.clone()));
        }
    }

    fn waiting_on_playlist(&self) -> bool {
        self.playlist_queue_progress == Some(PlaylistQueueProgress::Waiting)
    }

    pub(super) fn toggle_transport(&mut self, cx: &mut Context<Self>) {
        if self.cancel_autoplay_waiting() {
            cx.notify();
            return;
        }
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
        if !self.playback.is_playing
            && self.skips_explicit()
            && self.current_track().is_some_and(|song| song.explicit)
        {
            self.report_explicit(cx);
            return;
        }
        self.queue_stopped = false;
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
                self.playback.position = self.playback_playhead();
            }
            self.playback.is_playing = !self.playback.is_playing;
            if self.playback.is_playing {
                self.record_playback_history();
                self.prepare_autoplay(cx);
            }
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
        let notice = self.playback_error.as_ref()?;
        let message = match notice {
            PlaybackNotice::SignIn => crate::labels::sign_in::ACCESS_DENIED.text().to_owned(),
            PlaybackNotice::Message(message) => message.clone(),
        };
        Some(
            div()
                .absolute()
                .block_mouse_except_scroll()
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
                .child(
                    div()
                        .id("player-error-message")
                        .role(Role::Status)
                        .aria_label(message.clone())
                        .flex_1()
                        .min_w_0()
                        .child(message),
                )
                .when(
                    matches!(notice, PlaybackNotice::SignIn)
                        && self.supports_account_action(AccountAction::Reconnect),
                    |row| {
                        let label = crate::labels::sign_in::SIGN_IN.text();
                        row.child(
                            gpui_kit::base::Link::new("sign-in-player-error")
                                .accessibility_label(label)
                                .child(label)
                                .text_color(theme.accent_text)
                                .on_activate(cx.listener(|app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.leave_account(AccountAction::Reconnect, cx);
                                })),
                        )
                    },
                )
                .child(
                    gpui_kit::base::Link::new("dismiss-player-error")
                        .accessibility_label(crate::labels::DISMISS.text())
                        .child(crate::labels::DISMISS.text())
                        .text_color(theme.accent_text)
                        .on_activate(cx.listener(|app, _, _, cx| {
                            cx.stop_propagation();
                            app.playback_error = None;
                            cx.notify();
                        })),
                )
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod skip_momentum_tests {
    use super::{SkipDirection, SkipMomentum};
    use std::time::{Duration, Instant};

    #[test]
    fn ramps_speculative_depth_in_the_active_skip_direction_and_decays() {
        let mut momentum = SkipMomentum::default();
        let start = Instant::now();
        assert_eq!(momentum.prefetch_offsets(start), &[1, -1]);

        momentum.record(SkipDirection::Forward, start);
        assert_eq!(
            momentum.prefetch_offsets(start + Duration::from_secs(1)),
            &[1, 2, -1]
        );

        momentum.record(SkipDirection::Forward, start + Duration::from_secs(2));
        assert_eq!(
            momentum.prefetch_offsets(start + Duration::from_secs(3)),
            &[1, 2, 3, -1]
        );

        momentum.record(SkipDirection::Backward, start + Duration::from_secs(4));
        assert_eq!(
            momentum.prefetch_offsets(start + Duration::from_secs(5)),
            &[-1, -2, 1]
        );

        momentum.record(SkipDirection::Backward, start + Duration::from_secs(6));
        assert_eq!(
            momentum.prefetch_offsets(start + Duration::from_secs(7)),
            &[-1, -2, -3, 1]
        );

        assert_eq!(
            momentum.prefetch_offsets(start + Duration::from_secs(20)),
            &[1, -1]
        );
    }
}

#[cfg(test)]
mod queue_preparation_tests {
    use super::{Duration, PlaybackState, queue_preparation_ready};

    #[test]
    fn foreground_load_owns_the_connection_until_output_is_ready() {
        let mut state = PlaybackState {
            current_track_id: Some("current".into()),
            duration: Duration::from_secs(120),
            is_playing: true,
            ..Default::default()
        };
        assert!(queue_preparation_ready(&state, 0));
        // A skip has been sent but the queue cursor still points at the old song.
        assert!(!queue_preparation_ready(&state, 1));
        state.is_buffering = true;
        assert!(!queue_preparation_ready(&state, 0));
        state.is_buffering = false;
        assert!(queue_preparation_ready(&state, 0));
        state.is_playing = false;
        state.duration = Duration::ZERO;
        assert!(!queue_preparation_ready(&state, 0));
        state.duration = Duration::from_secs(120);
        assert!(queue_preparation_ready(&state, 0));
    }
}

#[cfg(test)]
mod playback_notice_tests {
    use super::PlaybackNotice;
    use cortland_core::CoreError;

    #[test]
    fn only_typed_authentication_failures_prompt_for_sign_in() {
        let error = CoreError::AuthRequired("private helper details".into());
        let similar = CoreError::Playback(error.to_string());
        assert!(matches!(
            PlaybackNotice::from(error),
            PlaybackNotice::SignIn
        ));
        for error in [
            similar,
            CoreError::DeveloperAccessDenied(401),
            CoreError::Network("offline".into()),
            CoreError::PlaybackSwitch("format".into()),
        ] {
            let text = error.to_string();
            assert!(
                matches!(PlaybackNotice::from(error), PlaybackNotice::Message(message) if message == text)
            );
        }
    }
}
