use crate::preferences;
use cortland_core::PlaybackSession;
use cortland_ui::{CortlandApp, SavedPage};
use gpui_kit::Context;
use serde::{Deserialize, Serialize};
use std::{cell::Cell, future, path::Path, rc::Rc, sync::Arc};

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Session {
    Current {
        page: SavedPage,
        playback: Option<PlaybackSession>,
    },
    PlaybackOnly(PlaybackSession),
}

pub(super) fn attach(
    app: &mut CortlandApp,
    path: Arc<Path>,
    restore: bool,
    cx: &mut Context<CortlandApp>,
) {
    let (page, previous_playback) = match preferences::load(&path) {
        Ok(Some(Session::Current { page, playback })) => (Some(page), playback),
        Ok(Some(Session::PlaybackOnly(playback))) => (None, Some(playback)),
        Ok(None) => (None, None),
        Err(error) => {
            eprintln!("Cortland could not read the previous session: {error}");
            (None, None)
        }
    };
    if restore {
        if let Some(playback) = previous_playback.clone() {
            app.restore_playback(playback, cx);
        }
        if let Some(page) = page {
            app.restore_page(page, cx);
        }
    }

    // A window can close while Cortland is still running, especially on macOS.
    let saved = Cell::new(false);
    let save = Rc::new(move |app: &CortlandApp| {
        if !saved.get() {
            let session = Session::Current {
                page: app.saved_page(),
                playback: app.playback_session().or_else(|| previous_playback.clone()),
            };
            match preferences::save(&path, &session) {
                Ok(()) => saved.set(true),
                Err(error) => eprintln!("Cortland could not save the session: {error}"),
            }
        }
    });
    let save_on_quit = save.clone();
    cx.on_app_quit(move |app, _| {
        save_on_quit(app);
        future::ready(())
    })
    .detach();
    cx.on_release(move |app, _| save(app)).detach();
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::RepeatMode;
    use std::time::Duration;

    #[test]
    fn reads_legacy_playback_only_sessions() {
        let playback = PlaybackSession {
            track_id: "track-1".into(),
            position: Duration::from_secs(37),
            playing: false,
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
        };
        let mut json = serde_json::to_value(&playback).unwrap();
        json.as_object_mut()
            .unwrap()
            .remove("loading_playlist_queue");
        let Session::PlaybackOnly(restored) = serde_json::from_value(json).unwrap() else {
            panic!("expected playback-only session");
        };
        assert_eq!(restored, playback);
    }
}
