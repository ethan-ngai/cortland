#[path = "integrations.rs"]
mod integrations;
#[path = "notifications.rs"]
mod notifications;

use std::{cell::RefCell, rc::Rc, sync::Arc, time::Duration};

use cortland_core::{
    CatalogProvider, CoreError,
    media_session::{MediaCommand, MediaSessionState},
};
use cortland_platform::media_session::{MediaArtwork, MediaSession};
use cortland_ui::CortlandApp;
use gpui_kit::*;

const ARTWORK_RETRY_DELAY: Duration = Duration::from_millis(300);

struct ArtworkRequest {
    provider: Arc<dyn CatalogProvider>,
    url: String,
}

impl ArtworkRequest {
    fn matches(&self, provider: &Arc<dyn CatalogProvider>, url: &str) -> bool {
        Arc::ptr_eq(&self.provider, provider) && self.url == url
    }
}

struct MediaBridge {
    session: MediaSession,
    artwork_request: Option<Arc<ArtworkRequest>>,
    artwork: Option<MediaArtwork>,
    artwork_attempts: u8,
    artwork_retry: Option<Task<()>>,
    reported_error: bool,
}

impl MediaBridge {
    fn update(&mut self, app: &CortlandApp, work: &async_channel::Sender<()>) {
        let state = app.media_session_state();
        let desired = app.media_artwork_provider().zip(state.artwork_url);
        let unchanged = match (&self.artwork_request, desired) {
            (Some(request), Some((provider, url))) => request.matches(provider, url),
            (None, None) => true,
            _ => false,
        };
        if !unchanged {
            self.artwork_request = desired.map(|(provider, url)| {
                Arc::new(ArtworkRequest {
                    provider: provider.clone(),
                    url: url.to_owned(),
                })
            });
            self.artwork = None;
            self.artwork_attempts = 0;
            self.artwork_retry = None;
            if self.artwork_request.is_some() {
                // One wake-up is enough to pick up whichever track is current.
                let _ = work.try_send(());
            }
        }
        self.publish(state);
    }

    fn publish(&mut self, state: MediaSessionState<'_>) {
        match self.session.publish(state, self.artwork.as_ref()) {
            Ok(()) => self.reported_error = false,
            Err(error) if !self.reported_error => {
                eprintln!("Cortland could not update system media controls: {error}");
                self.reported_error = true;
            }
            Err(_) => {}
        }
    }
}

pub(super) fn attach(app: &Entity<CortlandApp>, window: &mut Window, cx: &mut App) {
    notifications::attach(app, window, cx);
    integrations::attach(app, cx);
    // Power management remains available if the system media session fails.
    app.update(cx, |app, cx| {
        let mut power = cortland_platform::activity::PlaybackActivity::default();
        let mut update = move |app: &CortlandApp| {
            let state = app.playback_state();
            power.update(
                app.general_settings().prevent_sleep_while_playing
                    && state.is_playing
                    && !state.is_buffering,
            );
        };
        update(app);
        cx.observe_self(move |app, _| update(app)).detach();
    });
    let (commands, receiver) = async_channel::unbounded();
    let session = MediaSession::new(
        #[cfg(target_os = "windows")]
        window,
        move |command| {
            // Native callbacks may run off the GPUI thread.
            let _ = commands.try_send(command);
        },
    );
    let session = match session {
        Ok(session) => session,
        Err(error) => {
            eprintln!("Cortland could not register system media controls: {error}");
            return;
        }
    };
    let window = window.window_handle();
    app.update(cx, |app, cx| {
        let (work, artwork_wakeups) = async_channel::bounded(1);
        let bridge = Rc::new(RefCell::new(MediaBridge {
            session,
            artwork_request: None,
            artwork: None,
            artwork_attempts: 0,
            artwork_retry: None,
            reported_error: false,
        }));
        bridge.borrow_mut().update(app, &work);
        let observer = Rc::clone(&bridge);
        let progress = Rc::clone(&bridge);
        let retry_work = work.downgrade();
        cx.observe_self(move |app, _| observer.borrow_mut().update(app, &work))
            .detach();
        // System players also follow samples that leave the rest of the app unchanged.
        cx.observe(&app.playback_progress().clone(), move |app, _, _| {
            progress.borrow_mut().publish(app.media_session_state());
        })
        .detach();
        cx.spawn(async move |app, cx| {
            while artwork_wakeups.recv().await.is_ok() {
                // Work follows the latest generation, even when several changes queued one wake.
                while artwork_wakeups.try_recv().is_ok() {}
                let (request, attempt) = {
                    let mut bridge = bridge.borrow_mut();
                    let Some(request) = bridge.artwork_request.clone() else {
                        continue;
                    };
                    if bridge.artwork_attempts == 2 {
                        continue;
                    }
                    bridge.artwork_attempts += 1;
                    (request, bridge.artwork_attempts)
                };
                let pending = request.clone();
                let result = cx
                    .background_executor()
                    .spawn(async move {
                        pending
                            .provider
                            .artwork_exact(&pending.url)
                            .map(MediaArtwork::from_bytes)
                    })
                    .await;
                if app
                    .update(cx, |app, cx| {
                        let state = app.media_session_state();
                        let current = app.media_artwork_provider().zip(state.artwork_url);
                        let mut bridge = bridge.borrow_mut();
                        if !current.is_some_and(|(provider, url)| request.matches(provider, url))
                            || !bridge
                                .artwork_request
                                .as_ref()
                                .is_some_and(|current| Arc::ptr_eq(current, &request))
                        {
                            return;
                        }
                        match result {
                            Ok(Ok(artwork)) => {
                                bridge.artwork = Some(artwork);
                                bridge.publish(state);
                            }
                            Err(CoreError::Network(_)) if attempt == 1 => {
                                let retry_work = retry_work.clone();
                                bridge.artwork_retry = Some(cx.spawn(async move |_, cx| {
                                    cx.background_executor().timer(ARTWORK_RETRY_DELAY).await;
                                    if let Some(work) = retry_work.upgrade() {
                                        let _ = work.try_send(());
                                    }
                                }));
                            }
                            Err(_) => eprintln!("Cortland could not fetch system media artwork"),
                            Ok(Err(_)) => {
                                eprintln!("Cortland could not prepare system media artwork")
                            }
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
        cx.spawn(async move |app, cx| {
            while let Ok(command) = receiver.recv().await {
                let result = match command {
                    MediaCommand::Raise => window.update(cx, |_, window, cx| {
                        cx.activate(true);
                        window.activate_window();
                    }),
                    MediaCommand::Quit => window.update(cx, |_, _, cx| cx.quit()),
                    command => app.update(cx, |app, cx| app.handle_media_command(command, cx)),
                };
                if result.is_err() {
                    break;
                }
            }
        })
        .detach();
    });
}
