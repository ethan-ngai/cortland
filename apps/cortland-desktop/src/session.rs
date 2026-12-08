use crate::preferences;
use cortland_core::PlaybackSession;
use cortland_ui::{CortlandApp, SavedPage};
use gpui_kit::Context;
use serde::{Deserialize, Serialize};
use std::{
    future,
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

const CHECKPOINT_INTERVAL: Duration = Duration::from_secs(2);

#[derive(PartialEq, Eq, Deserialize, Serialize)]
#[serde(untagged)]
enum Session {
    Current {
        page: SavedPage,
        playback: Option<PlaybackSession>,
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

struct Checkpoints {
    path: Arc<Path>,
    last_saved: Option<Session>,
    closed: bool,
}

impl Checkpoints {
    fn save(&mut self, page: SavedPage, playback: Option<PlaybackSession>, closing: bool) {
        if self.closed {
            return;
        }
        // Pending playback and live radio can lack a resumable track.
        let playback = playback.or_else(|| self.last_saved.as_ref()?.playback().cloned());
        let session = Session::Current { page, playback };
        if self.last_saved.as_ref() != Some(&session) {
            if let Err(error) = preferences::save(&self.path, &session) {
                eprintln!("Cortland could not save the session: {error}");
                return;
            }
            self.last_saved = Some(session);
        }
        self.closed = closing;
    }
}

pub(super) fn attach(
    app: &mut CortlandApp,
    path: Arc<Path>,
    restore: bool,
    cx: &mut Context<CortlandApp>,
) {
    let saved: Option<Session> = match preferences::load(&path) {
        Ok(saved) => saved,
        Err(error) => {
            eprintln!("Cortland could not read the previous session: {error}");
            None
        }
    };
    if restore {
        if let Some(playback) = saved.as_ref().and_then(Session::playback).cloned() {
            app.restore_playback(playback, cx);
        }
        if let Some(Session::Current { page, .. }) = &saved {
            app.restore_page(page.clone(), cx);
        }
    }

    let writer = Arc::new(Mutex::new(Checkpoints {
        path,
        last_saved: saved,
        closed: false,
    }));
    let (changed, changes) = async_channel::bounded(1);
    cx.observe_self(move |_, _| {
        let _ = changed.try_send(());
    })
    .detach();
    let checkpoint = writer.clone();
    cx.spawn(async move |this, cx| {
        while changes.recv().await.is_ok() {
            let Ok((page, playback)) =
                this.update(cx, |app, _| (app.saved_page(), app.playback_session()))
            else {
                break;
            };
            let checkpoint = checkpoint.clone();
            cx.background_executor()
                .spawn(async move {
                    checkpoint.lock().unwrap().save(page, playback, false);
                })
                .await;
            // Coalesce player ticks and UI changes while a checkpoint is in flight.
            cx.background_executor().timer(CHECKPOINT_INTERVAL).await;
        }
    })
    .detach();

    // Quit and window release can race a previously captured checkpoint.
    let save_on_close = move |app: &CortlandApp| {
        let page = app.saved_page();
        let playback = app.playback_session();
        writer.lock().unwrap().save(page, playback, true);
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
    fn checkpoint_survives_without_close_and_cannot_overwrite_final_save() {
        let directory = tempfile::tempdir().unwrap();
        let mut writer = Checkpoints {
            path: directory.path().join("session.json").into(),
            last_saved: None,
            closed: false,
        };
        let playback = playback();
        writer.save(page(), Some(playback.clone()), false);
        let saved: Session = preferences::load(&writer.path).unwrap().unwrap();
        assert_eq!(saved.playback(), Some(&playback));

        let final_playback = PlaybackSession {
            position: Duration::from_secs(42),
            ..playback.clone()
        };
        writer.save(page(), Some(final_playback.clone()), true);
        writer.save(page(), Some(playback), false);
        let saved: Session = preferences::load(&writer.path).unwrap().unwrap();
        assert_eq!(saved.playback(), Some(&final_playback));
    }
}
