use crate::preferences;
use cortland_core::{CoreResult, PlaybackSession};
use cortland_ui::{CortlandApp, SavedPage, app::PlaybackCheckpoint};
use gpui_kit::Context;
use serde::{Deserialize, Serialize};
use std::{
    future,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};
use uuid::Uuid;

const CHECKPOINT_COALESCE_WINDOW: Duration = Duration::from_millis(100);
const POSITION_INTERVAL: Duration = Duration::from_secs(1);

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Session {
    Current {
        page: SavedPage,
        playback: Option<PlaybackSession>,
        #[serde(default)]
        revision: Option<Uuid>,
    },
    PlaybackOnly(PlaybackSession),
}

impl Session {
    fn playback(&self) -> Option<&PlaybackSession> {
        match self {
            Self::Current { playback, .. } => playback.as_ref(),
            Self::PlaybackOnly(playback) => Some(playback),
        }
    }
}

#[derive(Deserialize, Serialize)]
struct PositionCheckpoint {
    revision: Uuid,
    position: Duration,
}

struct Checkpoints {
    path: Arc<Path>,
    position_path: PathBuf,
    last_saved: Option<Session>,
    closed: bool,
}

impl Checkpoints {
    fn open(path: Arc<Path>) -> Self {
        let position_path = path.with_extension("position.json");
        let mut last_saved = read(&path);
        if let Some(Session::Current {
            revision: Some(revision),
            playback: Some(playback),
            ..
        }) = &mut last_saved
            && let Some(position) = read::<PositionCheckpoint>(&position_path)
            && position.revision == *revision
        {
            // A track can recur in the queue, so pair positions with a specific session write.
            playback.position = position.position;
        }
        Self {
            path,
            position_path,
            last_saved,
            closed: false,
        }
    }

    fn save_session(
        &mut self,
        page: SavedPage,
        playback: Option<PlaybackSession>,
    ) -> CoreResult<()> {
        // Pending playback and live radio can lack a resumable track.
        let playback = playback.or_else(|| self.last_saved.as_ref()?.playback().cloned());
        if let Some(Session::Current {
            page: previous_page,
            playback: previous_playback,
            revision: Some(_),
        }) = &self.last_saved
            && *previous_page == page
            && *previous_playback == playback
        {
            return Ok(());
        }
        let session = Session::Current {
            page,
            playback,
            revision: Some(Uuid::new_v4()),
        };
        preferences::save(&self.path, &session)?;
        self.last_saved = Some(session);
        Ok(())
    }

    fn save_position(&mut self, position: Duration) -> CoreResult<()> {
        let Some(Session::Current {
            revision: Some(revision),
            playback: Some(playback),
            ..
        }) = &mut self.last_saved
        else {
            return Ok(());
        };
        if playback.position != position {
            preferences::save(
                &self.position_path,
                &PositionCheckpoint {
                    revision: *revision,
                    position,
                },
            )?;
            playback.position = position;
        }
        Ok(())
    }

    fn write(&mut self, page: SavedPage, update: Update) -> CoreResult<()> {
        if self.closed {
            return Ok(());
        }
        match update {
            Update::Session(playback) => self.save_session(page, playback),
            Update::Position(position) => self.save_position(position),
        }
    }

    fn close(&mut self, page: SavedPage, playback: Option<PlaybackSession>) -> CoreResult<()> {
        if !self.closed {
            self.save_session(page, playback)?;
            self.closed = true;
        }
        Ok(())
    }
}

fn read<T: serde::de::DeserializeOwned>(path: &Path) -> Option<T> {
    match preferences::load(path) {
        Ok(saved) => saved,
        Err(error) => {
            eprintln!("Cortland could not read the previous session: {error}");
            None
        }
    }
}

enum Update {
    Session(Option<PlaybackSession>),
    Position(Duration),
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
            return Some(Update::Session(app.playback_session()));
        }
        let (current, last) = (playback?, self.playback.as_ref()?);
        let position_settled = !current.playing || current.position_epoch != last.position_epoch;
        let progress_due = self
            .written_at
            .is_none_or(|last| last.elapsed() >= POSITION_INTERVAL);
        (current.position != last.position && (position_settled || progress_due))
            .then_some(Update::Position(current.position))
    }
}

pub(super) fn attach(
    app: &mut CortlandApp,
    path: Arc<Path>,
    restore: bool,
    cx: &mut Context<CortlandApp>,
) {
    let checkpoints = Checkpoints::open(path);
    if restore {
        if let Some(playback) = checkpoints
            .last_saved
            .as_ref()
            .and_then(Session::playback)
            .cloned()
        {
            app.restore_playback(playback, cx);
        }
        if let Some(Session::Current { page, .. }) = &checkpoints.last_saved {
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
                let page = app.saved_page();
                let playback = app.playback_checkpoint();
                let update = last.update(app, &page, playback.as_ref());
                (page, playback, update)
            }) else {
                break;
            };
            let (page, playback, update) = next;
            let Some(update) = update else {
                continue;
            };
            let checkpoint = checkpoint.clone();
            let saved_page = page.clone();
            // The bounded wake channel coalesces changes during an atomic disk write.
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
            queue_collection: None,
            station_id: None,
            tracks: Vec::new(),
        }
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

    #[test]
    fn reads_legacy_playback_only_sessions() {
        let playback = playback();
        let mut json = serde_json::to_value(&playback).unwrap();
        let fields = json.as_object_mut().unwrap();
        fields.remove("loading_playlist_queue");
        fields.insert("playing".into(), true.into());
        let Session::PlaybackOnly(restored) = serde_json::from_value(json).unwrap() else {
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

    #[test]
    fn existing_session_can_checkpoint_its_position_without_other_changes() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let playback = playback();
        let legacy = serde_json::json!({ "page": page(), "playback": playback });
        preferences::save(&path, &legacy).unwrap();

        let mut writer = Checkpoints::open(path.clone());
        writer
            .write(page(), Update::Session(Some(playback)))
            .unwrap();
        writer
            .write(page(), Update::Position(Duration::from_secs(5)))
            .unwrap();
        let recovered = Checkpoints::open(path).last_saved.unwrap();
        assert_eq!(
            recovered.playback().unwrap().position,
            Duration::from_secs(5)
        );
    }

    #[test]
    fn checkpoint_survives_without_close_and_cannot_overwrite_final_save() {
        let directory = tempfile::tempdir().unwrap();
        let path: Arc<Path> = directory.path().join("session.json").into();
        let mut writer = Checkpoints::open(path.clone());
        let playback = playback();
        writer
            .write(page(), Update::Session(Some(playback.clone())))
            .unwrap();
        writer
            .write(page(), Update::Position(Duration::from_secs(41)))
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
            .write(page(), Update::Position(Duration::from_secs(40)))
            .unwrap();
        let recovered = Checkpoints::open(path).last_saved.unwrap();
        assert_eq!(recovered.playback(), Some(&final_playback));
    }
}
