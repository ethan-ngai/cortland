use crate::{playhead::Playhead, preferences};
use cortland_core::{CoreResult, PlaybackSession};
use cortland_ui::{CortlandApp, SavedPage, app::PlaybackCheckpoint};
use gpui_kit::Context;
use serde::{Deserialize, Serialize};
use std::{
    future,
    path::Path,
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

const CHECKPOINT_COALESCE_WINDOW: Duration = Duration::from_millis(100);
const POSITION_INTERVAL: Duration = Duration::from_secs(1);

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
        if track
            .artwork_url
            .as_deref()
            .is_some_and(|url| !cortland_apple::AppleCatalog::can_persist_artwork(url))
        {
            track.artwork_url = None;
            changed = true;
        }
        changed |= cortland_core::MusicLink::sanitize_saved_url(&mut track.web_url);
    }
    changed
}

struct Checkpoints {
    path: Arc<Path>,
    playhead: Playhead,
    last_saved: Option<Session>,
    needs_rewrite: bool,
    closed: bool,
}

impl Checkpoints {
    fn open(path: Arc<Path>) -> Self {
        let playhead = Playhead::new(path.with_extension("playhead-v1"));
        let mut last_saved = read(&path, Session::decode);
        if let Some(Session::Current(CurrentSession {
            revision: Some(revision),
            playback: Some(playback),
            ..
        })) = &mut last_saved
        {
            let position = match playhead.load(*revision) {
                Ok(position) => position,
                Err(error) => {
                    eprintln!("Cortland could not read the last playhead: {error}");
                    None
                }
            };
            // Keep the prior JSON checkpoint readable until a new record is available.
            if let Some(position) = position.or_else(|| {
                let legacy = read(&path.with_extension("position.json"), |bytes| {
                    serde_json::from_slice::<LegacyPositionCheckpoint>(bytes)
                })?;
                (legacy.revision == *revision).then_some(legacy.position)
            }) {
                playback.position = position;
            }
        }
        // Never restore expired signatures from older snapshots. Keep their
        // playhead revision usable until a normal (non-private) save succeeds.
        let mut needs_rewrite = false;
        match &mut last_saved {
            Some(Session::Current(session)) => {
                needs_rewrite |= session.page.sanitize_links();
                if let Some(playback) = &mut session.playback {
                    needs_rewrite |= sanitize_playback(playback);
                }
            }
            Some(Session::PlaybackOnly(playback)) => needs_rewrite = sanitize_playback(playback),
            None => {}
        }
        Self {
            path,
            playhead,
            last_saved,
            needs_rewrite,
            closed: false,
        }
    }

    fn save_session(
        &mut self,
        mut page: SavedPage,
        mut playback: Option<PlaybackSession>,
    ) -> CoreResult<()> {
        page.sanitize_links();
        if let Some(playback) = &mut playback {
            sanitize_playback(playback);
        }
        // Pending playback and live radio can lack a resumable track.
        if let Some(Session::Current(CurrentSession {
            page: previous_page,
            playback: previous_playback,
            revision: Some(_),
        })) = &self.last_saved
            && !self.needs_rewrite
            && *previous_page == page
            && playback
                .as_ref()
                .is_none_or(|next| previous_playback.as_ref() == Some(next))
        {
            return Ok(());
        }
        let session = Session::Current(CurrentSession {
            page,
            playback: playback.or_else(|| self.last_saved.as_ref()?.playback().cloned()),
            revision: Some(Uuid::new_v4()),
        });
        preferences::save(&self.path, &session)?;
        self.last_saved = Some(session);
        self.needs_rewrite = false;
        Ok(())
    }

    fn save_position(&mut self, position: Duration, flush: bool) -> CoreResult<()> {
        let Some(Session::Current(CurrentSession {
            revision: Some(revision),
            playback: Some(playback),
            ..
        })) = &mut self.last_saved
        else {
            return Ok(());
        };
        let now = Instant::now();
        if playback.position != position {
            self.playhead
                .write(*revision, position, flush, now)
                .map_err(|error| preferences::io_error("save", &self.playhead.path, error))?;
            playback.position = position;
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
            Update::Session(playback) => self.save_session(page, playback.map(|session| *session)),
            Update::Position { position, flush } => self.save_position(position, flush),
        }
    }

    fn close(&mut self, page: SavedPage, playback: Option<PlaybackSession>) -> CoreResult<()> {
        if !self.closed {
            self.save_session(page, playback)?;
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
    Session(Option<Box<PlaybackSession>>),
    Position { position: Duration, flush: bool },
}

#[derive(Default)]
struct SavedCheckpoint {
    page: Option<SavedPage>,
    playback: Option<PlaybackCheckpoint>,
    written_at: Option<Instant>,
}

impl SavedCheckpoint {
    fn update(
        &self,
        app: &CortlandApp,
        page: &SavedPage,
        playback: Option<&PlaybackCheckpoint>,
    ) -> Option<Update> {
        if self.page.as_ref() != Some(page)
            || playback.is_some_and(|current| {
                self.playback
                    .as_ref()
                    .is_none_or(|last| !last.same_session(current))
            })
        {
            return Some(Update::Session(app.playback_session().map(Box::new)));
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

pub(super) fn attach(
    app: &mut CortlandApp,
    path: Arc<Path>,
    restore: bool,
    cx: &mut Context<CortlandApp>,
) {
    let checkpoints = Checkpoints::open(path);
    if let Some(Session::Current(session)) = &checkpoints.last_saved {
        app.restore_recent_searches(&session.page);
    }
    if restore {
        if let Some(playback) = checkpoints
            .last_saved
            .as_ref()
            .and_then(Session::playback)
            .cloned()
        {
            app.restore_playback(playback, cx);
        }
        if let Some(Session::Current(CurrentSession { page, .. })) = &checkpoints.last_saved {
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
                let update = last.update(app, &page, playback.as_ref());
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
        let playback = app.playback_session();
        if let Err(error) = writer.lock().unwrap().close(page, playback) {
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
            .save_session(page.clone(), Some(played.clone()))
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
        writer.save_session(page, Some(played)).unwrap();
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
            let restored = writer.last_saved.as_ref().unwrap().playback().unwrap();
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
            assert_eq!(
                reopened.last_saved.unwrap().playback().unwrap().position,
                expected
            );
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
                .close(page(), Some(saved.clone()))
                .unwrap();
            let restored = Checkpoints::open(path.clone()).last_saved.unwrap();
            assert_eq!(restored.playback(), Some(&saved));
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
        writer.save_session(page(), Some(saved.clone())).unwrap();
        saved.position = Duration::from_secs(93);
        writer.save_position(saved.position, false).unwrap();
        drop(writer);
        let reopened = Checkpoints::open(path).last_saved.unwrap();
        assert_eq!(reopened.playback(), Some(&saved));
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

    #[test]
    fn existing_session_can_checkpoint_its_position_without_other_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let playback = playback();
        let legacy = serde_json::json!({ "page": page(), "playback": playback });
        preferences::save(&path, &legacy).unwrap();

        let mut writer = Checkpoints::open(path.clone());
        writer
            .write(page(), Update::Session(Some(Box::new(playback))))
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
        let recovered = Checkpoints::open(path).last_saved.unwrap();
        assert_eq!(
            recovered.playback().unwrap().position,
            Duration::from_secs(5)
        );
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
        assert_eq!(
            writer
                .last_saved
                .as_ref()
                .unwrap()
                .playback()
                .unwrap()
                .position,
            previous_position
        );
        let new_position = Duration::from_secs(52);
        writer.save_position(new_position, false).unwrap();
        let recovered = Checkpoints::open(path).last_saved.unwrap();
        assert_eq!(recovered.playback().unwrap().position, new_position);
    }

    #[test]
    fn checkpoint_survives_without_close_and_cannot_overwrite_final_save() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let mut writer = Checkpoints::open(path.clone());
        let playback = playback();
        writer
            .write(page(), Update::Session(Some(Box::new(playback.clone()))))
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
        let recovered = Checkpoints::open(path.clone()).last_saved.unwrap();
        assert_eq!(
            recovered.playback().unwrap().position,
            Duration::from_secs(41)
        );

        let final_playback = PlaybackSession {
            position: Duration::from_secs(42),
            ..playback
        };
        writer.close(page(), Some(final_playback.clone())).unwrap();
        writer
            .write(
                page(),
                Update::Position {
                    position: Duration::from_secs(40),
                    flush: false,
                },
            )
            .unwrap();
        let recovered = Checkpoints::open(path).last_saved.unwrap();
        assert_eq!(recovered.playback(), Some(&final_playback));
    }
}
