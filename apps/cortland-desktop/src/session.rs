mod changes;

use crate::{
    playhead::Playhead,
    preferences::{self, FileStamp},
};
use changes::{Changes, Edit, PlaybackChanges, apply, changed_rows, history_edits, queue_edit};
use cortland_core::{
    CoreResult, PlaybackSession, QueuedTrack, Track,
    model::{HISTORY_LIMIT, HistoryEntry},
};
use cortland_ui::{CortlandApp, SavedPage, app::PlaybackCheckpoint};
use gpui_kit::Context;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    future, iter, mem,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};
use uuid::Uuid;

const CHECKPOINT_COALESCE_WINDOW: Duration = Duration::from_millis(100);
const POSITION_INTERVAL: Duration = Duration::from_secs(1);
/// Late catalog details reach the next save after this long, or at quit.
const TRACK_REVIEW_INTERVAL: Duration = Duration::from_secs(30);
/// Updates may grow to this size plus a share of the snapshot before a full
/// save replaces both.
const CHANGES_FLOOR: u64 = 64 * 1024;
const CHANGES_SHARE: u64 = 32;

#[derive(Deserialize, Serialize)]
struct CurrentSession {
    page: SavedPage,
    playback: Option<PlaybackSession>,
    #[serde(default)]
    revision: Option<Uuid>,
}

#[derive(Serialize)]
#[cfg_attr(test, derive(Deserialize))]
#[serde(untagged)]
enum Session {
    Current(CurrentSession),
    PlaybackOnly(PlaybackSession),
}

impl Session {
    // Trying both schemas against the same bytes avoids buffering the full
    // queue as an intermediate serde tree on every launch.
    fn decode(bytes: &[u8]) -> serde_json::Result<Self> {
        serde_json::from_slice(bytes)
            .map(Self::Current)
            .or_else(|current_error| {
                serde_json::from_slice(bytes)
                    .map(Self::PlaybackOnly)
                    .map_err(|_| current_error)
            })
    }

    #[cfg(test)]
    fn playback(&self) -> Option<&PlaybackSession> {
        match self {
            Self::Current(session) => session.playback.as_ref(),
            Self::PlaybackOnly(playback) => Some(playback),
        }
    }
}

#[derive(Deserialize)]
struct LegacyPositionCheckpoint {
    revision: Uuid,
    position: Duration,
}

fn sanitize_playback(playback: &mut PlaybackSession) -> bool {
    let mut changed = false;
    for track in playback
        .tracks
        .iter_mut()
        .chain(playback.history.iter_mut().map(|entry| &mut entry.track))
    {
        changed |= sanitize_track(track);
    }
    changed
}

fn sanitize_track(track: &mut Track) -> bool {
    let mut changed = false;
    if track
        .artwork_url
        .as_deref()
        .is_some_and(|url| !cortland_apple::AppleCatalog::can_persist_artwork(url))
    {
        track.artwork_url = None;
        changed = true;
    }
    changed | cortland_core::MusicLink::sanitize_saved_url(&mut track.web_url)
}

fn sanitized(track: &Track) -> Track {
    let mut track = track.clone();
    sanitize_track(&mut track);
    track
}

/// Playback details as the player holds them. Links can still carry signatures,
/// so everything written to disk passes through `sanitize_playback`.
struct Playback {
    /// Everything except the queue, history and track lists.
    state: PlaybackSession,
    queue: Arc<Vec<QueuedTrack>>,
    history: Arc<Vec<HistoryEntry>>,
    tracks: HashMap<String, Track>,
}

impl Playback {
    fn new(mut session: PlaybackSession) -> Self {
        Self {
            queue: Arc::new(mem::take(&mut session.queue)),
            history: Arc::new(mem::take(&mut session.history)),
            tracks: mem::take(&mut session.tracks)
                .into_iter()
                .map(|track| (track.id.clone(), track))
                .collect(),
            state: session,
        }
    }

    /// The saved form, with one track for each ID the session refers to.
    fn session(&self) -> PlaybackSession {
        let mut seen = HashSet::new();
        PlaybackSession {
            queue: self.queue.to_vec(),
            history: self.history.to_vec(),
            tracks: iter::once(&self.state.track_id)
                .chain(self.queue.iter().map(|row| &row.id))
                .filter(|id| seen.insert(id.as_str()))
                .filter_map(|id| self.tracks.get(id).cloned())
                .collect(),
            ..self.state.clone()
        }
    }

    /// Ignores the position, which has its own checkpoint.
    fn same_session(&self, next: &Snapshot) -> bool {
        self.queue == next.queue
            && self.history == next.history
            && PlaybackSession {
                position: next.state.position,
                ..self.state.clone()
            } == next.state
    }
}

/// The player's current session, with details only for tracks that changed.
struct Snapshot {
    state: PlaybackSession,
    queue: Arc<Vec<QueuedTrack>>,
    history: Arc<Vec<HistoryEntry>>,
    tracks: Vec<Track>,
}

/// The full snapshot on disk that smaller updates refer to.
struct Base {
    revision: Uuid,
    stamp: FileStamp,
    queue_len: usize,
    /// Everything that changed in the lists since the snapshot.
    queue: Vec<Edit<QueuedTrack>>,
    history: Vec<Edit<HistoryEntry>>,
    changed: BTreeSet<String>,
}

impl Base {
    fn new(revision: Uuid, stamp: FileStamp, playback: Option<&Playback>) -> Self {
        Self {
            revision,
            stamp,
            queue_len: playback.map_or(0, |last| last.queue.len()),
            queue: Vec::new(),
            history: Vec::new(),
            changed: BTreeSet::new(),
        }
    }

    fn record(
        &mut self,
        old_queue: &Arc<Vec<QueuedTrack>>,
        queue: &Arc<Vec<QueuedTrack>>,
        old_history: &Arc<Vec<HistoryEntry>>,
        history: &Arc<Vec<HistoryEntry>>,
    ) {
        self.queue.extend(queue_edit(old_queue, queue));
        let mut edits = history_edits(old_history, history);
        for entry in edits.iter_mut().flat_map(|edit| &mut edit.insert) {
            sanitize_track(&mut entry.track);
        }
        self.history.append(&mut edits);
    }
}

struct Checkpoints {
    path: Arc<Path>,
    changes_path: PathBuf,
    playhead: Playhead,
    page: Option<SavedPage>,
    playback: Option<Playback>,
    /// Identifies the last complete save, which the playhead belongs to.
    revision: Option<Uuid>,
    base: Option<Base>,
    /// The state above has not reached the disk.
    unsaved: bool,
    needs_rewrite: bool,
    closed: bool,
}

impl Checkpoints {
    fn open(path: Arc<Path>) -> Self {
        let playhead = Playhead::new(path.with_extension("playhead-v1"));
        let changes_path = path.with_extension("changes.json");
        // Stamp the file before reading it. A concurrent replacement then looks
        // like a mismatch and forces a full save.
        let stamp = FileStamp::read(&path);
        let (mut page, mut playback, base_revision) = match read(&path, Session::decode) {
            Some(Session::Current(session)) => {
                (Some(session.page), session.playback, session.revision)
            }
            Some(Session::PlaybackOnly(playback)) => (None, Some(playback), None),
            None => (None, None, None),
        };
        // Never restore expired signatures from older snapshots. Keep their
        // playhead revision usable until a normal (non-private) save succeeds.
        let mut needs_rewrite = false;
        if let Some(page) = &mut page {
            needs_rewrite |= page.sanitize_links();
        }
        if let Some(playback) = &mut playback {
            needs_rewrite |= sanitize_playback(playback);
        }
        let mut checkpoints = Self {
            base: None,
            changes_path,
            playhead,
            page,
            playback: playback.map(Playback::new),
            revision: base_revision,
            unsaved: false,
            needs_rewrite,
            closed: false,
            path,
        };
        if let Some(revision) = base_revision {
            checkpoints.base =
                stamp.map(|stamp| Base::new(revision, stamp, checkpoints.playback.as_ref()));
            checkpoints.restore_changes();
            checkpoints.restore_position(revision);
        }
        checkpoints
    }

    fn restore_changes(&mut self) {
        let Some(base) = &mut self.base else { return };
        let Some(mut changes) = read(&self.changes_path, |bytes| {
            serde_json::from_slice::<Changes>(bytes)
        })
        .filter(|changes| changes.base == base.revision) else {
            return;
        };
        if let Some(mut next) = changes.playback.take() {
            let (mut queue, mut history, mut tracks) = match self.playback.take() {
                // Nothing else holds these lists while the session loads.
                Some(last) => (
                    Arc::unwrap_or_clone(last.queue),
                    Arc::unwrap_or_clone(last.history),
                    last.tracks,
                ),
                None => Default::default(),
            };
            for track in next.tracks.iter_mut().chain(
                next.history
                    .iter_mut()
                    .flat_map(|edit| edit.insert.iter_mut().map(|entry| &mut entry.track)),
            ) {
                self.needs_rewrite |= sanitize_track(track);
            }
            base.changed = next.tracks.iter().map(|track| track.id.clone()).collect();
            tracks.extend(
                next.tracks
                    .into_iter()
                    .map(|track| (track.id.clone(), track)),
            );
            // Only a damaged file can fail here, since the revision matches.
            if apply(&next.queue, &mut queue)
                .and(apply(&next.history, &mut history))
                .is_none()
            {
                eprintln!("Cortland could not apply every change from the last session.");
                self.needs_rewrite = true;
            }
            base.queue = next.queue;
            base.history = next.history;
            self.playback = Some(Playback {
                state: next.state,
                queue: Arc::new(queue),
                history: Arc::new(history),
                tracks,
            });
        }
        self.needs_rewrite |= changes.page.sanitize_links();
        self.page = Some(changes.page);
        self.revision = Some(changes.revision);
    }

    fn restore_position(&mut self, base: Uuid) {
        let (Some(revision), Some(playback)) = (self.revision, &mut self.playback) else {
            return;
        };
        let position = match self.playhead.load(revision) {
            Ok(position) => position,
            Err(error) => {
                eprintln!("Cortland could not read the last playhead: {error}");
                None
            }
        };
        // Keep the prior JSON checkpoint readable until a new record is available.
        if let Some(position) = position.or_else(|| {
            if revision != base {
                return None;
            }
            let legacy = read(&self.path.with_extension("position.json"), |bytes| {
                serde_json::from_slice::<LegacyPositionCheckpoint>(bytes)
            })?;
            (legacy.revision == revision).then_some(legacy.position)
        }) {
            playback.state.position = position;
        }
    }

    /// Copies only the details that differ from the last saved ones.
    fn changed_tracks<'a>(&self, tracks: impl Iterator<Item = &'a Track>) -> Vec<Track> {
        let saved = self.playback.as_ref().map(|playback| &playback.tracks);
        tracks
            .filter(|track| saved.and_then(|saved| saved.get(&track.id)) != Some(track))
            .cloned()
            .collect()
    }

    fn save_session(&mut self, mut page: SavedPage, next: Option<Snapshot>) -> CoreResult<()> {
        page.sanitize_links();
        let mut changed = self.page.as_ref() != Some(&page);
        // Cleared searches and history must also leave the older snapshot.
        self.needs_rewrite |= self
            .page
            .as_ref()
            .is_some_and(|last| page.forgets_searches(last));
        // Pending playback and live radio can lack a resumable track.
        let position = next.as_ref().map(|next| next.state.position);
        if let Some(next) = next {
            let saved = match &mut self.playback {
                Some(saved) => {
                    changed |= !saved.same_session(&next);
                    // Playback only drops entries from a full history.
                    let (old, new) = (&saved.history, &next.history);
                    self.needs_rewrite |= !Arc::ptr_eq(old, new)
                        && (new.len() < old.len()
                            || old.len() < HISTORY_LIMIT && !new.starts_with(old));
                    if let Some(base) = &mut self.base {
                        base.record(&saved.queue, &next.queue, &saved.history, &next.history);
                    }
                    saved.queue = next.queue;
                    saved.history = next.history;
                    let previous = mem::replace(&mut saved.state, next.state).position;
                    saved.state.position = previous;
                    saved
                }
                empty => {
                    changed = true;
                    if let Some(base) = &mut self.base {
                        let (queue, history) = Default::default();
                        base.record(&queue, &next.queue, &history, &next.history);
                    }
                    empty.insert(Playback {
                        state: next.state,
                        queue: next.queue,
                        history: next.history,
                        tracks: HashMap::new(),
                    })
                }
            };
            for track in next.tracks {
                // A renewed signature alone leaves the saved form unchanged.
                if saved
                    .tracks
                    .get(&track.id)
                    .is_none_or(|old| sanitized(old) != sanitized(&track))
                {
                    changed = true;
                    if let Some(base) = &mut self.base {
                        base.changed.insert(track.id.clone());
                    }
                }
                saved.tracks.insert(track.id.clone(), track);
            }
        }
        self.unsaved |= changed || self.needs_rewrite || self.revision.is_none();
        if !self.unsaved {
            match position.map_or(Ok(()), |position| self.save_position(position, true)) {
                Ok(()) => return Ok(()),
                // The session file can still record it.
                Err(error) => eprintln!("{error}"),
            }
            self.unsaved = true;
        }
        self.page = Some(page);
        if let (Some(playback), Some(position)) = (&mut self.playback, position) {
            playback.state.position = position;
        }
        if !self.save_changes()? {
            self.save_base()?;
        }
        self.unsaved = false;
        Ok(())
    }

    /// Returns false when the change calls for a new full snapshot.
    fn save_changes(&mut self) -> CoreResult<bool> {
        let (Some(base), Some(page), false) = (&self.base, &self.page, self.needs_rewrite) else {
            return Ok(false);
        };
        // Another window or a profile renewal can replace the snapshot.
        if FileStamp::read(&self.path) != Some(base.stamp) {
            return Ok(false);
        }
        let revision = Uuid::new_v4();
        let playback = self.playback.as_ref();
        // Drop a long queue from disk once a much shorter one replaces it.
        if playback.is_some_and(|last| base.queue_len > 2 * last.queue.len() + 64) {
            return Ok(false);
        }
        let changes = Changes {
            base: base.revision,
            revision,
            page: page.clone(),
            playback: playback.map(|last| PlaybackChanges {
                state: last.state.clone(),
                queue: base.queue.clone(),
                history: base.history.clone(),
                tracks: base
                    .changed
                    .iter()
                    .filter_map(|id| last.tracks.get(id))
                    .map(sanitized)
                    .collect(),
            }),
        };
        let bytes = serde_json::to_vec(&changes)
            .map_err(|error| preferences::io_error("save", &self.changes_path, error))?;
        if bytes.len() as u64 > CHANGES_FLOOR + base.stamp.len() / CHANGES_SHARE {
            return Ok(false);
        }
        preferences::save_bytes(&self.changes_path, &bytes)?;
        self.revision = Some(revision);
        Ok(true)
    }

    fn save_base(&mut self) -> CoreResult<()> {
        let revision = Uuid::new_v4();
        let mut playback = self.playback.as_ref().map(Playback::session);
        if let Some(playback) = &mut playback {
            sanitize_playback(playback);
        }
        let session = CurrentSession {
            page: self.page.clone().expect("a save sets the page"),
            playback,
            revision: Some(revision),
        };
        let metadata = preferences::save_compact(&self.path, &session)?;
        // Updates for the previous snapshot no longer apply. Remove them so that
        // no link the snapshot just dropped stays on disk.
        let _ = std::fs::remove_file(&self.changes_path);
        self.revision = Some(revision);
        self.needs_rewrite = false;
        if let (Some(last), Some(saved)) = (&mut self.playback, session.playback) {
            let used = saved
                .tracks
                .into_iter()
                .map(|track| track.id)
                .collect::<HashSet<_>>();
            last.tracks.retain(|id, _| used.contains(id));
        }
        self.base = Some(Base::new(
            revision,
            FileStamp::new(&metadata),
            self.playback.as_ref(),
        ));
        Ok(())
    }

    fn save_position(&mut self, position: Duration, flush: bool) -> CoreResult<()> {
        let (Some(revision), Some(playback)) = (self.revision, &mut self.playback) else {
            return Ok(());
        };
        let now = Instant::now();
        if playback.state.position != position {
            self.playhead
                .write(revision, position, flush, now)
                .map_err(|error| preferences::io_error("save", &self.playhead.path, error))?;
            playback.state.position = position;
        } else if flush {
            self.sync_playhead()?;
        }
        Ok(())
    }

    fn sync_playhead(&mut self) -> CoreResult<()> {
        self.playhead
            .sync(Instant::now())
            .map_err(|error| preferences::io_error("save", &self.playhead.path, error))
    }

    fn write(&mut self, page: SavedPage, update: Update) -> CoreResult<()> {
        if self.closed {
            return Ok(());
        }
        match update {
            Update::Session(next) => self.save_session(page, next.map(|next| *next)),
            Update::Position { position, flush } => self.save_position(position, flush),
        }
    }

    fn close(&mut self, page: SavedPage, next: Option<Snapshot>) -> CoreResult<()> {
        if !self.closed {
            self.save_session(page, next)?;
            self.sync_playhead()?;
            self.closed = true;
        }
        Ok(())
    }
}

fn read<T>(path: &Path, decode: impl FnOnce(&[u8]) -> serde_json::Result<T>) -> Option<T> {
    match preferences::load_with(path, decode) {
        Ok(saved) => saved,
        Err(error) => {
            eprintln!("Cortland could not read the previous session: {error}");
            None
        }
    }
}

enum Update {
    Session(Option<Box<Snapshot>>),
    Position { position: Duration, flush: bool },
}

#[derive(Default)]
struct SavedCheckpoint {
    page: Option<SavedPage>,
    playback: Option<PlaybackCheckpoint>,
    written_at: Option<Instant>,
    reviewed_at: Option<Instant>,
}

impl SavedCheckpoint {
    fn update(
        &mut self,
        app: &CortlandApp,
        page: &SavedPage,
        playback: Option<&PlaybackCheckpoint>,
        saved: &Mutex<Checkpoints>,
    ) -> Option<Update> {
        if self.page.as_ref() != Some(page)
            || playback.is_some_and(|current| {
                self.playback
                    .as_ref()
                    .is_none_or(|last| !last.same_session(current))
            })
        {
            return Some(Update::Session(playback.map(|current| {
                let queue = current.queue();
                // Most changes leave the queue alone. Compare every row only on
                // the first save and then occasionally for late details.
                let last = self.playback.as_ref().filter(|_| {
                    self.reviewed_at
                        .is_some_and(|at| at.elapsed() < TRACK_REVIEW_INTERVAL)
                });
                let rows = match last {
                    Some(last) => changed_rows(last.queue(), queue).1,
                    None => {
                        self.reviewed_at = Some(Instant::now());
                        0..queue.len()
                    }
                };
                // Saves finish before the next update, so this never waits for one.
                let saved = saved.lock().unwrap();
                Box::new(snapshot(app, current, &queue[rows], &saved))
            })));
        }
        let (current, last) = (playback?, self.playback.as_ref()?);
        let transport_changed =
            current.position_epoch != last.position_epoch || (!current.playing && last.playing);
        let flush = !current.playing || transport_changed;
        let progress_due = self
            .written_at
            .is_none_or(|last| last.elapsed() >= POSITION_INTERVAL);
        (transport_changed || (current.position != last.position && (flush || progress_due)))
            .then_some(Update::Position {
                position: current.position,
                flush,
            })
    }
}

fn snapshot(
    app: &CortlandApp,
    current: &PlaybackCheckpoint,
    rows: &[QueuedTrack],
    saved: &Checkpoints,
) -> Snapshot {
    Snapshot {
        state: current.state(),
        queue: current.queue().clone(),
        history: current.history().clone(),
        tracks: saved.changed_tracks(app.playback_tracks(rows)),
    }
}

/// A saved session that loads while the app and its window start.
pub(super) struct Opening(thread::JoinHandle<Opened>);

struct Opened {
    checkpoints: Checkpoints,
    playback: Option<PlaybackSession>,
}

impl Opening {
    pub(super) fn start(path: Arc<Path>, restore: bool) -> Self {
        Self(thread::spawn(move || {
            let checkpoints = Checkpoints::open(path);
            let playback = checkpoints
                .playback
                .as_ref()
                .filter(|_| restore)
                .map(Playback::session);
            Opened {
                checkpoints,
                playback,
            }
        }))
    }
}

pub(super) fn attach(
    app: &mut CortlandApp,
    session: Opening,
    restore: bool,
    cx: &mut Context<CortlandApp>,
) {
    let Opened {
        checkpoints,
        playback,
    } = session.0.join().expect("session reader");
    if let Some(page) = &checkpoints.page {
        app.restore_recent_searches(page);
    }
    if restore {
        if let Some(playback) = playback {
            app.restore_playback(playback, cx);
        }
        if let Some(page) = &checkpoints.page {
            app.restore_page(page.clone(), cx);
        }
    }

    let writer = Arc::new(Mutex::new(checkpoints));
    let (changed, changes) = async_channel::bounded(1);
    cx.observe_self(move |_, _| {
        let _ = changed.try_send(());
    })
    .detach();
    let checkpoint = writer.clone();
    cx.spawn(async move |this, cx| {
        let mut last = SavedCheckpoint::default();
        while changes.recv().await.is_ok() {
            let Ok(next) = this.update(cx, |app, _| {
                if app.private_session() {
                    return None;
                }
                let page = app.saved_page();
                let playback = app.playback_checkpoint();
                let update = last.update(app, &page, playback.as_ref(), &checkpoint);
                Some((page, playback, update))
            }) else {
                break;
            };
            let Some((page, playback, update)) = next else {
                continue;
            };
            let Some(update) = update else {
                continue;
            };
            let checkpoint = checkpoint.clone();
            let saved_page = page.clone();
            // The bounded wake channel coalesces changes during an checkpoint write.
            let result = cx
                .background_executor()
                .spawn(async move { checkpoint.lock().unwrap().write(saved_page, update) })
                .await;
            let delay = match result {
                Ok(()) => {
                    last.page = Some(page);
                    if playback.is_some() {
                        last.playback = playback;
                    }
                    last.written_at = Some(Instant::now());
                    CHECKPOINT_COALESCE_WINDOW
                }
                Err(error) => {
                    eprintln!("Cortland could not save the session: {error}");
                    POSITION_INTERVAL
                }
            };
            // Merge bursts of scrubs and volume changes into the next snapshot.
            cx.background_executor().timer(delay).await;
        }
    })
    .detach();

    // Quit and window release can race a previously captured checkpoint.
    let save_on_close = move |app: &CortlandApp| {
        if app.private_session() {
            return;
        }
        let page = app.saved_page();
        let mut writer = writer.lock().unwrap();
        let playback = app
            .playback_checkpoint()
            .map(|current| snapshot(app, &current, current.queue(), &writer));
        if let Err(error) = writer.close(page, playback) {
            eprintln!("Cortland could not save the session: {error}");
        }
    };
    let save_on_quit = save_on_close.clone();
    cx.on_app_quit(move |app, _| {
        save_on_quit(app);
        future::ready(())
    })
    .detach();
    cx.on_release(move |app, _| save_on_close(app)).detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::RepeatMode;

    impl From<PlaybackSession> for Snapshot {
        fn from(mut session: PlaybackSession) -> Self {
            Self {
                queue: mem::take(&mut session.queue).into(),
                history: mem::take(&mut session.history).into(),
                tracks: mem::take(&mut session.tracks),
                state: session,
            }
        }
    }

    impl Checkpoints {
        fn restored(&self) -> Option<PlaybackSession> {
            self.playback.as_ref().map(Playback::session)
        }
    }

    fn playback() -> PlaybackSession {
        PlaybackSession {
            history: Vec::new(),
            history_cursor: None,
            track_id: "track-1".into(),
            position: Duration::from_secs(37),
            volume: 80,
            last_nonzero_volume: 80,
            shuffle: false,
            repeat: RepeatMode::Off,
            queue: Vec::new(),
            cursor: None,
            collection: None,
            loading_playlist_queue: false,
            playlist_queue_loaded: None,
            queue_pins: Vec::new(),
            queue_stopped: false,
            autoplay_cleared: false,
            queue_collection: None,
            queue_list: None,
            station_id: None,
            tracks: Vec::new(),
        }
    }

    #[test]
    fn upload_restore_preserves_duplicate_selection_and_skips_catalog_entries() {
        use cortland_core::{QueuePlacement, QueuedTrack, TrackPlayback, model::HistoryEntry};
        let catalog = cortland_core::sample_library().collections()[0].tracks[0].clone();
        let mut upload = catalog.clone();
        upload.id = "i.saved".into();
        upload.cloud_upload = true;
        let mut session = playback();
        session.track_id = upload.id.clone();
        session.tracks = vec![catalog.clone(), upload.clone()];
        for (i, track) in [&upload, &catalog, &upload, &upload]
            .into_iter()
            .enumerate()
        {
            session.queue.push(QueuedTrack {
                id: track.id.clone(),
                source_index: i,
                placement: (i == 3).then_some(QueuePlacement::Next),
            });
            session.history.push(HistoryEntry {
                track: track.clone(),
                collection: None,
            });
        }
        session.cursor = Some(2);
        session.history_cursor = Some(2);
        session.queue_pins = vec![1, 2];
        session.playlist_queue_loaded = Some(9);
        let mut rejected = session.clone();
        rejected.track_id = catalog.id;
        rejected.cursor = Some(1);
        TrackPlayback::UploadsOnly.filter_session(&mut rejected);
        assert!(rejected.track_id.is_empty());
        assert_eq!(rejected.position, Duration::ZERO);
        assert_eq!(rejected.cursor, Some(0));
        assert!(rejected.history_cursor.is_none());
        TrackPlayback::UploadsOnly.filter_session(&mut session);
        assert_eq!(session.cursor, Some(1));
        assert_eq!(session.history_cursor, Some(1));
        assert_eq!(session.track_id, upload.id);
        assert_eq!(session.position, Duration::from_secs(37));
        assert_eq!(session.queue.len(), 3);
        assert_eq!(session.queue[1].source_index, 2);
        assert_eq!(session.queue[2].placement, Some(QueuePlacement::Next));
        assert_eq!(session.queue_pins, [2]);
        assert_eq!(session.playlist_queue_loaded, Some(9));
    }

    fn page() -> SavedPage {
        serde_json::from_value(serde_json::json!({
            "destination": {
                "stage": "collection",
                "collection_id": "",
                "artist_id": "",
                "nav": "collection"
            }
        }))
        .unwrap()
    }

    fn private_links() -> (SavedPage, PlaybackSession) {
        let mut page_data = serde_json::to_value(page()).unwrap();
        page_data["search_query"] =
            "https://music.apple.com/gb/album/sample/42?i=7&token=fixture-private".into();
        page_data["recent_searches"] =
            serde_json::json!(["recent", "https://example.test/?token=fixture-private"]);
        let mut played = playback();
        let mut track = cortland_core::sample_library().collections()[0].tracks[0].clone();
        track.id = played.track_id.clone();
        track.artwork_url =
            Some("https://store-035.blobstore.apple.com/cover?signature=fixture-private".into());
        track.web_url =
            Some("https://music.apple.com/us/album/song/42?i=7&secret=fixture-private".into());
        played.tracks.push(track.clone());
        track.artwork_url = Some("https://is1.mzstatic.com/cover.jpg?key=fixture-private".into());
        track.web_url = Some("https://fixture-private@music.apple.com/song/42".into());
        played.history.push(cortland_core::model::HistoryEntry {
            track: track.clone(),
            collection: None,
        });
        track.id = "other".into();
        track.artwork_url = Some("https://is1.mzstatic.com/public.jpg".into());
        track.web_url = None;
        played.queue = vec![QueuedTrack {
            id: track.id.clone(),
            source_index: 0,
            placement: None,
        }];
        played.tracks.push(track);
        (serde_json::from_value(page_data).unwrap(), played)
    }

    #[test]
    fn saved_session_excludes_signed_queue_history_and_search_urls() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let mut writer = Checkpoints::open(path.clone());
        let (page, played) = private_links();
        writer
            .save_session(page.clone(), Some(played.clone().into()))
            .unwrap();
        let bytes = std::fs::read_to_string(&path).unwrap();
        assert!(!bytes.contains("fixture-private"));
        let Session::Current(snapshot) = Session::decode(bytes.as_bytes()).unwrap() else {
            panic!()
        };
        let saved_page = serde_json::to_value(&snapshot.page).unwrap();
        assert_eq!(saved_page["recent_searches"], serde_json::json!(["recent"]));
        let link = "https://music.apple.com/album/42?i=7";
        assert_eq!(saved_page["search_query"], link);
        let saved = snapshot.playback.unwrap();
        assert_eq!(saved.tracks[0].web_url.as_deref(), Some(link));
        assert!(saved.tracks[0].artwork_url.is_none());
        assert!(saved.history[0].track.artwork_url.is_none());
        assert!(saved.history[0].track.web_url.is_none());
        assert_eq!(saved.tracks[1], played.tracks[1]);
        assert_eq!(saved.track_id, played.track_id);
        // A second save with the same live URLs must not rotate the revision.
        writer.save_session(page, Some(played.into())).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), bytes);
    }

    #[test]
    fn old_signed_links_are_ignored_before_restore_and_replaced_on_next_snapshot() {
        for legacy in [true, false] {
            let directory = tempfile::tempdir().unwrap();
            let path: Arc<Path> = directory.path().join("session.json").into();
            let (page, played) = private_links();
            let revision = Uuid::new_v4();
            let expected = if legacy {
                preferences::save(&path, &played).unwrap();
                played.position
            } else {
                preferences::save(
                    &path,
                    &CurrentSession {
                        page: page.clone(),
                        playback: Some(played),
                        revision: Some(revision),
                    },
                )
                .unwrap();
                let position = Duration::from_secs(81);
                Playhead::new(path.with_extension("playhead-v1"))
                    .write(revision, position, true, Instant::now())
                    .unwrap();
                position
            };
            let mut writer = Checkpoints::open(path.clone());
            assert!(writer.needs_rewrite);
            let restored = writer.restored().unwrap();
            assert_eq!(restored.position, expected);
            assert!(restored.tracks[0].artwork_url.is_none());
            assert!(
                std::fs::read_to_string(&path)
                    .unwrap()
                    .contains("fixture-private")
            );
            writer.close(page, None).unwrap();
            assert!(
                !std::fs::read_to_string(&path)
                    .unwrap()
                    .contains("fixture-private")
            );
            let reopened = Checkpoints::open(path);
            assert!(!reopened.needs_rewrite);
            assert_eq!(reopened.restored().unwrap().position, expected);
        }
    }

    #[test]
    fn restart_preserves_manual_placements_duplicates_repeat_and_history() {
        use cortland_core::{QueuePlacement, QueuedTrack, model::HistoryEntry};
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let track = cortland_core::sample_library().collections()[0].tracks[0].clone();
        let mut saved = playback();
        saved.track_id = track.id.clone();
        saved.queue = [
            None,
            Some(QueuePlacement::Next),
            Some(QueuePlacement::Append),
            None,
            Some(QueuePlacement::AfterSource),
        ]
        .into_iter()
        .enumerate()
        .map(|(source_index, placement)| QueuedTrack {
            id: track.id.clone(),
            source_index,
            placement,
        })
        .collect();
        saved.cursor = Some(3);
        saved.queue_pins = vec![1, 2];
        saved.shuffle = true;
        saved.history = vec![
            HistoryEntry {
                track,
                collection: None
            };
            2
        ];
        saved.history_cursor = Some(0);
        for repeat in [RepeatMode::All, RepeatMode::One, RepeatMode::Off] {
            saved.repeat = repeat;
            Checkpoints::open(path.clone())
                .close(page(), Some(saved.clone().into()))
                .unwrap();
            let restored = Checkpoints::open(path.clone()).restored();
            assert_eq!(restored.as_ref(), Some(&saved));
        }
    }

    #[test]
    fn named_song_list_survives_session_restore() {
        let mut saved = playback();
        saved.queue_list = Some(cortland_core::PlaybackList {
            id: "artist:42".into(),
            title: "Artist · Top Songs".into(),
        });
        let Session::PlaybackOnly(restored) =
            Session::decode(&serde_json::to_vec(&saved).unwrap()).unwrap()
        else {
            panic!("expected playback-only session")
        };
        assert_eq!(restored, saved);
    }

    #[test]
    fn reads_legacy_playback_only_sessions() {
        let playback = playback();
        let mut json = serde_json::to_value(&playback).unwrap();
        let fields = json.as_object_mut().unwrap();
        fields.remove("loading_playlist_queue");
        fields.insert("playing".into(), true.into());
        let Session::PlaybackOnly(restored) =
            Session::decode(&serde_json::to_vec(&json).unwrap()).unwrap()
        else {
            panic!("expected playback-only session");
        };
        assert_eq!(restored, playback);
        assert!(
            serde_json::to_value(restored)
                .unwrap()
                .get("playing")
                .is_none()
        );
    }

    fn large_session() -> PlaybackSession {
        let mut saved = playback();
        let sample = cortland_core::sample_library();
        let song = &sample.default_collection().tracks[0];
        for i in 0..10_000 {
            let mut track = song.clone();
            track.id = i.to_string();
            saved.queue.push(cortland_core::QueuedTrack {
                id: track.id.clone(),
                source_index: i,
                placement: None,
            });
            saved.tracks.push(track);
        }
        saved
    }

    #[test]
    fn large_queue_and_latest_playhead_recover_without_clean_shutdown() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let mut saved = large_session();
        let mut writer = Checkpoints::open(path.clone());
        writer
            .save_session(page(), Some(saved.clone().into()))
            .unwrap();
        saved.position = Duration::from_secs(93);
        writer.save_position(saved.position, false).unwrap();
        drop(writer);
        assert_eq!(Checkpoints::open(path).restored(), Some(saved));
    }

    #[test]
    #[ignore = "paired session decoding benchmark"]
    fn compare_session_decoding() {
        let saved = large_session();
        let bytes = serde_json::to_vec_pretty(&CurrentSession {
            page: page(),
            playback: Some(saved.clone()),
            revision: Some(Uuid::new_v4()),
        })
        .unwrap();
        for i in 0..10 {
            for direct in [i % 2 == 0, i % 2 != 0] {
                let start = Instant::now();
                let decoded: Session = if direct {
                    Session::decode(&bytes)
                } else {
                    serde_json::from_slice(&bytes)
                }
                .unwrap();
                let elapsed = start.elapsed();
                assert_eq!(decoded.playback(), Some(&saved));
                eprintln!("direct={direct} {elapsed:?}");
            }
        }
    }

    fn row(source_index: usize) -> QueuedTrack {
        QueuedTrack {
            id: source_index.to_string(),
            source_index,
            placement: None,
        }
    }

    #[test]
    fn small_changes_leave_the_snapshot_alone_and_restore_exactly() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let mut saved = large_session();
        saved.track_id = "0".into();
        let mut writer = Checkpoints::open(path.clone());
        writer
            .save_session(page(), Some(saved.clone().into()))
            .unwrap();
        let snapshot = std::fs::read(&path).unwrap();
        let mut save = |saved: &PlaybackSession, tracks: Vec<Track>| {
            let mut next = Snapshot::from(saved.clone());
            next.tracks = tracks;
            writer.save_session(page(), Some(next)).unwrap();
            let restored = Checkpoints::open(path.clone()).restored();
            assert!(restored.as_ref() == Some(saved));
        };

        saved.volume = 12;
        save(&saved, Vec::new());
        let mut added = saved.tracks[0].clone();
        added.id = "added".into();
        for i in 1..=3 {
            let track = saved.tracks[i - 1].clone();
            saved.history.push(HistoryEntry {
                track,
                collection: None,
            });
        }
        saved.queue.insert(
            1,
            QueuedTrack {
                id: added.id.clone(),
                ..row(0)
            },
        );
        saved.tracks.insert(1, added.clone());
        save(&saved, vec![added]);
        saved.queue.remove(5_000);
        saved.tracks.remove(5_000);
        saved.tracks[3].title = "Corrected".into();
        save(&saved, vec![saved.tracks[3].clone()]);
        saved.position = Duration::from_secs(99);
        save(&saved, Vec::new());
        assert!(std::fs::read(&path).unwrap() == snapshot);
        let changes = std::fs::metadata(path.with_extension("changes.json")).unwrap();
        assert!(changes.len() < 16 * 1024, "{}", changes.len());

        // A reopened session keeps extending the same snapshot.
        let mut writer = Checkpoints::open(path.clone());
        saved.repeat = RepeatMode::All;
        let mut next = Snapshot::from(saved.clone());
        next.tracks.clear();
        writer.close(page(), Some(next)).unwrap();
        assert!(std::fs::read(&path).unwrap() == snapshot);
        assert!(Checkpoints::open(path).restored() == Some(saved));
    }

    #[test]
    fn large_or_much_shorter_queues_replace_the_snapshot_and_its_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let changes = path.with_extension("changes.json");
        let mut saved = large_session();
        saved.track_id = "0".into();
        let mut writer = Checkpoints::open(path.clone());
        for step in 0..3 {
            match step {
                0 => {}
                1 => {
                    saved.queue[1..].reverse();
                    saved.tracks[1..].reverse();
                }
                _ => {
                    saved.queue.truncate(12);
                    saved.tracks.truncate(12);
                }
            }
            writer
                .save_session(page(), Some(saved.clone().into()))
                .unwrap();
            assert!(!changes.exists());
            assert!(Checkpoints::open(path.clone()).restored().as_ref() == Some(&saved));
            saved.volume -= 1;
            writer
                .save_session(page(), Some(saved.clone().into()))
                .unwrap();
            assert!(changes.exists());
        }
        assert!(std::fs::metadata(&path).unwrap().len() < 32 * 1024);
        assert_eq!(writer.playback.unwrap().tracks.len(), 12);
    }

    #[test]
    fn changes_for_another_snapshot_or_a_damaged_file_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let changes = path.with_extension("changes.json");
        let first = playback();
        let mut writer = Checkpoints::open(path.clone());
        writer
            .save_session(page(), Some(first.clone().into()))
            .unwrap();
        let quiet = PlaybackSession {
            volume: 5,
            ..first.clone()
        };
        writer
            .save_session(page(), Some(quiet.clone().into()))
            .unwrap();
        let bytes = std::fs::read(&changes).unwrap();
        std::fs::write(&changes, &bytes[..bytes.len() / 2]).unwrap();
        assert_eq!(
            Checkpoints::open(path.clone()).restored(),
            Some(first.clone())
        );
        std::fs::write(&changes, &bytes).unwrap();
        assert_eq!(Checkpoints::open(path.clone()).restored(), Some(quiet));

        // Another window or a renewed profile replaces the snapshot.
        let other = PlaybackSession {
            volume: 60,
            ..first.clone()
        };
        let session = CurrentSession {
            page: page(),
            playback: Some(other.clone()),
            revision: Some(Uuid::new_v4()),
        };
        preferences::save(&path, &session).unwrap();
        assert_eq!(Checkpoints::open(path.clone()).restored(), Some(other));
        let last = PlaybackSession { volume: 7, ..first };
        writer
            .save_session(page(), Some(last.clone().into()))
            .unwrap();
        assert!(!changes.exists());
        assert_eq!(Checkpoints::open(path).restored(), Some(last));
    }

    #[test]
    fn changes_never_store_signed_links_or_rewrite_for_a_new_signature() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let changes = path.with_extension("changes.json");
        let mut writer = Checkpoints::open(path.clone());
        writer
            .save_session(page(), Some(playback().into()))
            .unwrap();
        let (page, mut played) = private_links();
        writer
            .save_session(page.clone(), Some(played.clone().into()))
            .unwrap();
        let bytes = std::fs::read_to_string(&changes).unwrap();
        assert!(!bytes.contains("fixture-private"));
        played.tracks[0].artwork_url =
            Some("https://store-035.blobstore.apple.com/cover?signature=renewed".into());
        writer
            .save_session(page, Some(played.clone().into()))
            .unwrap();
        assert_eq!(std::fs::read_to_string(&changes).unwrap(), bytes);
        let saved = &writer.playback.unwrap().tracks[&played.track_id];
        assert_eq!(saved.artwork_url, played.tracks[0].artwork_url);
    }

    #[test]
    fn cleared_history_and_searches_leave_every_file() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let searched = |searches: serde_json::Value| -> SavedPage {
            let mut data = serde_json::to_value(page()).unwrap();
            data["recent_searches"] = searches;
            serde_json::from_value(data).unwrap()
        };
        let mut track = cortland_core::sample_library().collections()[0].tracks[0].clone();
        track.title = "Forgotten song".into();
        let mut played = playback();
        played.history = vec![HistoryEntry {
            track,
            collection: None,
        }];
        let mut writer = Checkpoints::open(path.clone());
        let both = searched(serde_json::json!(["kept", "forgotten search"]));
        writer
            .save_session(both.clone(), Some(played.clone().into()))
            .unwrap();
        played.history.clear();
        writer.save_session(both, Some(played.into())).unwrap();
        let stored = || {
            std::fs::read_dir(dir.path())
                .unwrap()
                .map(|file| std::fs::read_to_string(file.unwrap().path()).unwrap())
                .collect::<String>()
        };
        assert!(!stored().contains("Forgotten song"));
        writer
            .save_session(searched(serde_json::json!(["kept"])), None)
            .unwrap();
        assert!(!stored().contains("forgotten search"));
        assert!(stored().contains("kept"));
    }

    #[test]
    fn a_failed_save_is_retried_without_new_changes() {
        let dir = tempfile::tempdir().unwrap();
        let path: Arc<Path> = dir.path().join("session.json").into();
        let changes = path.with_extension("changes.json");
        let mut writer = Checkpoints::open(path.clone());
        let mut saved = large_session();
        saved.track_id = "0".into();
        writer
            .save_session(page(), Some(saved.clone().into()))
            .unwrap();
        std::fs::create_dir(&changes).unwrap();
        saved.volume = 3;
        saved.tracks[4].title = "Corrected".into();
        let mut next = Snapshot::from(saved.clone());
        next.tracks = vec![saved.tracks[4].clone()];
        assert!(writer.save_session(page(), Some(next)).is_err());
        std::fs::remove_dir(&changes).unwrap();
        let mut next = Snapshot::from(saved.clone());
        next.tracks.clear();
        writer.save_session(page(), Some(next)).unwrap();
        assert!(Checkpoints::open(path).restored() == Some(saved));
    }

    #[test]
    fn existing_session_can_checkpoint_its_position_without_other_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let playback = playback();
        let legacy = serde_json::json!({ "page": page(), "playback": playback });
        preferences::save(&path, &legacy).unwrap();

        let mut writer = Checkpoints::open(path.clone());
        writer
            .write(page(), Update::Session(Some(Box::new(playback.into()))))
            .unwrap();
        writer
            .write(
                page(),
                Update::Position {
                    position: Duration::from_secs(5),
                    flush: false,
                },
            )
            .unwrap();
        let recovered = Checkpoints::open(path).restored().unwrap();
        assert_eq!(recovered.position, Duration::from_secs(5));
    }

    #[test]
    fn reads_the_previous_json_position_checkpoint() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let playback = playback();
        let revision = Uuid::new_v4();
        preferences::save(
            &path,
            &Session::Current(CurrentSession {
                page: page(),
                playback: Some(playback),
                revision: Some(revision),
            }),
        )
        .unwrap();
        let previous_position = Duration::from_secs(51);
        let json = serde_json::json!({ "revision": revision, "position": previous_position });
        preferences::save(&path.with_extension("position.json"), &json).unwrap();

        let mut writer = Checkpoints::open(path.clone());
        assert_eq!(writer.restored().unwrap().position, previous_position);
        let new_position = Duration::from_secs(52);
        writer.save_position(new_position, false).unwrap();
        let recovered = Checkpoints::open(path).restored().unwrap();
        assert_eq!(recovered.position, new_position);
    }

    #[test]
    fn checkpoint_survives_without_close_and_cannot_overwrite_final_save() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let mut writer = Checkpoints::open(path.clone());
        let playback = playback();
        writer
            .write(
                page(),
                Update::Session(Some(Box::new(playback.clone().into()))),
            )
            .unwrap();
        writer
            .write(
                page(),
                Update::Position {
                    position: Duration::from_secs(41),
                    flush: false,
                },
            )
            .unwrap();
        let saved: Session = preferences::load(&path).unwrap().unwrap();
        assert_eq!(saved.playback(), Some(&playback));
        let recovered = Checkpoints::open(path.clone()).restored().unwrap();
        assert_eq!(recovered.position, Duration::from_secs(41));

        let final_playback = PlaybackSession {
            position: Duration::from_secs(42),
            ..playback
        };
        writer
            .close(page(), Some(final_playback.clone().into()))
            .unwrap();
        writer
            .write(
                page(),
                Update::Position {
                    position: Duration::from_secs(40),
                    flush: false,
                },
            )
            .unwrap();
        let recovered = Checkpoints::open(path).restored().unwrap();
        assert_eq!(recovered, final_playback);
    }
}

#[cfg(all(test, feature = "sign-in-tests"))]
mod cost {
    //! `cargo test --release -p cortland-desktop --features sign-in-tests session_costs -- --ignored --nocapture`
    use super::*;
    use cortland_core::{
        ArtistCredit, PlaybackCollection, QueuedTrack, RepeatMode, Track,
        media_session::MediaCommand, model::HistoryEntry,
    };
    use gpui_kit::{AppContext, TestAppContext};

    pub(super) fn track(i: usize) -> Track {
        let mut track = cortland_core::sample_library().collections()[0].tracks[0].clone();
        track.id = (1_440_000_000 + i).to_string();
        track.title = format!("Song number {i}");
        track.album = format!("Album number {}", i / 12);
        track.album_id = Some((1_530_000_000 + i / 12).to_string());
        track.isrc = Some(format!("USABC26{i:05}"));
        track.web_url = Some(format!(
            "https://music.apple.com/album/{}?i={}",
            1_530_000_000 + i / 12,
            track.id
        ));
        track.artwork_url = Some(format!(
            "https://is1-ssl.mzstatic.com/image/thumb/Music{}/v4/a1/b2/c3/a1b2c3d4-e5f6-7890-abcd-ef0123456789/{i}.rgb.jpg/{{w}}x{{h}}bb.jpg",
            i % 200
        ));
        track.artist_credits = vec![ArtistCredit {
            id: (i / 40).to_string(),
            name: track.artist.clone(),
        }];
        track
    }

    fn session(size: usize) -> PlaybackSession {
        let source = PlaybackCollection {
            id: "pl.fixture".into(),
            kind: cortland_core::CollectionKind::Playlist,
            personal: false,
        };
        let tracks = (0..size).map(track).collect::<Vec<_>>();
        PlaybackSession {
            history: (0..200)
                .map(|i| HistoryEntry {
                    track: track(size + i),
                    collection: Some((source.clone(), i)),
                })
                .collect(),
            history_cursor: None,
            track_id: tracks[0].id.clone(),
            position: Duration::from_secs(1),
            volume: 80,
            last_nonzero_volume: 80,
            shuffle: false,
            repeat: RepeatMode::Off,
            queue: tracks
                .iter()
                .enumerate()
                .map(|(source_index, track)| QueuedTrack {
                    id: track.id.clone(),
                    source_index,
                    placement: None,
                })
                .collect(),
            cursor: Some(0),
            collection: Some(source.clone()),
            loading_playlist_queue: false,
            playlist_queue_loaded: Some(size),
            queue_pins: Vec::new(),
            queue_stopped: false,
            autoplay_cleared: false,
            queue_collection: Some(source),
            queue_list: None,
            station_id: None,
            tracks,
        }
    }

    fn median(mut runs: Vec<Duration>) -> Duration {
        runs.sort_unstable();
        runs[runs.len() / 2]
    }

    #[gpui_kit::test]
    #[ignore = "session checkpoint benchmark"]
    fn session_costs(cx: &mut TestAppContext) {
        cx.update(gpui_kit::init);
        for size in [12, 10_000] {
            let directory = tempfile::tempdir().unwrap();
            let path: Arc<Path> = directory.path().join("session.json").into();
            let saved = session(size);
            let app =
                cx.new(|cx| CortlandApp::with_demo_settings(Default::default(), |_| Ok(()), cx));
            app.update(cx, |app, cx| {
                app.restore_playback(saved, cx);
                app.toggle_play_pause(cx);
            });
            let writer = Mutex::new(Checkpoints::open(path.clone()));
            let mut last = SavedCheckpoint::default();
            for step in ["first", "volume", "page", "skip"] {
                let mut runs = (Vec::new(), Vec::new(), Vec::new());
                for i in 0..if step == "first" { 1 } else { 21 } {
                    app.update(cx, |app, cx| match step {
                        "volume" => app.handle_media_command(MediaCommand::SetVolume(20 + i), cx),
                        "page" => {
                            let id = app.library().collections()[1 + usize::from(i) % 2]
                                .id
                                .clone();
                            app.select_collection(&id, cx);
                        }
                        "skip" => app.next_track(cx),
                        _ => {}
                    });
                    let start = Instant::now();
                    let (page, playback, update) = app.update(cx, |app, _| {
                        let page = app.saved_page();
                        let playback = app.playback_checkpoint();
                        let update = last.update(app, &page, playback.as_ref(), &writer);
                        (page, playback, update.unwrap())
                    });
                    runs.0.push(start.elapsed());
                    let before = sizes(directory.path());
                    let start = Instant::now();
                    writer.lock().unwrap().write(page.clone(), update).unwrap();
                    runs.1.push(start.elapsed());
                    let after = sizes(directory.path());
                    runs.2.push(
                        after
                            .iter()
                            .filter(|file| !before.contains(file))
                            .map(|file| file.1)
                            .sum::<u64>(),
                    );
                    last.page = Some(page);
                    last.playback = playback;
                }
                runs.2.sort_unstable();
                let bytes = runs.2[runs.2.len() / 2];
                eprintln!(
                    "{size} {step}: ui {:?} write {:?} bytes {bytes} total {}",
                    median(runs.0),
                    median(runs.1),
                    runs.2.iter().sum::<u64>()
                );
            }
            let mut opens = Vec::new();
            let mut closes = Vec::new();
            for i in 0..11 {
                let start = Instant::now();
                let mut writer = Checkpoints::open(path.clone());
                opens.push(start.elapsed());
                app.update(cx, |app, cx| {
                    app.seek_to(Duration::from_secs(20 + i), cx);
                    let start = Instant::now();
                    let playback = app.playback_checkpoint().unwrap();
                    let next = snapshot(app, &playback, playback.queue(), &writer);
                    writer.close(app.saved_page(), Some(next)).unwrap();
                    closes.push(start.elapsed());
                });
            }
            eprintln!("{size} open {:?} close {:?}", median(opens), median(closes));
        }
    }

    fn sizes(directory: &Path) -> Vec<(std::path::PathBuf, u64, std::time::SystemTime)> {
        std::fs::read_dir(directory)
            .unwrap()
            .map(|entry| {
                let entry = entry.unwrap();
                let meta = entry.metadata().unwrap();
                (entry.path(), meta.len(), meta.modified().unwrap())
            })
            .collect()
    }
}
