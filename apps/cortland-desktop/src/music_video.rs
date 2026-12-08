use cortland_apple::AppleCatalog;
use cortland_core::{CoreError, CoreResult, DiscoveryLink};
use cortland_platform::music_video::MusicVideoPlayer;
use cortland_ui::{
    CortlandTheme, MusicVideoHost, MusicVideoPlayback, MusicVideoSource, loading_indicator,
    theme::ui_font,
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::{
    cell::Cell,
    sync::Arc,
    time::{Duration, Instant},
};

actions!(music_video, [CloseMusicVideo]);

const VIDEO_CONTEXT: &str = "CortlandMusicVideo";

pub(super) struct NativeMusicVideos {
    catalog: Arc<AppleCatalog>,
    window: Cell<Option<WindowHandle<VideoWindow>>>,
}

impl NativeMusicVideos {
    pub(super) fn new(catalog: Arc<AppleCatalog>, cx: &mut App) -> Self {
        cx.bind_keys([KeyBinding::new(
            "cmd-w",
            CloseMusicVideo,
            Some(VIDEO_CONTEXT),
        )]);
        Self {
            catalog,
            window: Cell::default(),
        }
    }
}

impl MusicVideoHost for NativeMusicVideos {
    fn open(
        &self,
        video: DiscoveryLink,
        source: MusicVideoSource,
        theme: CortlandTheme,
        volume: u8,
        playback: Entity<MusicVideoPlayback>,
        cx: &mut App,
    ) -> CoreResult<()> {
        self.close(cx);
        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some(video.title.clone().into()),
                ..Default::default()
            }),
            window_bounds: Some(WindowBounds::centered(None, size(px(960.), px(540.)), cx)),
            window_min_size: Some(size(px(420.), px(260.))),
            ..Default::default()
        };
        let catalog = self.catalog.clone();
        let handle = cx
            .open_window(options, move |window, cx| {
                cx.new(|cx| {
                    VideoWindow::new(
                        (&video.id, source),
                        theme,
                        volume,
                        catalog,
                        playback,
                        window,
                        cx,
                    )
                })
            })
            .map_err(|_| CoreError::Unavailable("Music video window"))?;
        self.window.set(Some(handle));
        Ok(())
    }

    fn toggle(&self, cx: &mut App) -> bool {
        self.window.get().is_some_and(|handle| {
            handle
                .update(cx, |view, window, cx| {
                    if view.error.is_some() {
                        return false;
                    }
                    if view.player.as_ref().is_none_or(MusicVideoPlayer::toggle) {
                        window.activate_window();
                    }
                    view.publish_playback(cx);
                    true
                })
                .unwrap_or(false)
        })
    }

    fn close(&self, cx: &mut App) {
        if let Some(handle) = self.window.take() {
            let _ = handle.update(cx, |view, window, cx| {
                view.close(window, cx);
            });
        }
    }
}

struct VideoWindow {
    theme: CortlandTheme,
    focus: FocusHandle,
    native_view: Option<NativeView>,
    player: Option<MusicVideoPlayer>,
    error: Option<CoreError>,
    playback: Entity<MusicVideoPlayback>,
    _playback: Task<()>,
}

impl VideoWindow {
    fn new(
        (id, source): (&str, MusicVideoSource),
        theme: CortlandTheme,
        volume: u8,
        catalog: Arc<AppleCatalog>,
        playback: Entity<MusicVideoPlayback>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = id.to_owned();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        cx.on_release(|view, cx| view.set_playback(MusicVideoPlayback::Closed, cx))
            .detach();
        let load = cx.background_executor().spawn(async move {
            match source {
                MusicVideoSource::Video => catalog.open_music_video(&id),
                MusicVideoSource::Station => catalog.open_station(&id),
            }
        });
        let playback_task = cx.spawn_in(window, async move |this, cx| {
            let asset = load.await;
            let started = this
                .update_in(cx, |view, window, cx| {
                    let player = asset.and_then(|asset| {
                        let asset = Arc::new(asset);
                        let license = asset.clone();
                        let player = MusicVideoPlayer::new(
                            asset.stream_url(),
                            asset.certificate(),
                            asset.has_video(),
                            volume,
                            move |uri, challenge, renewal| license.license(uri, challenge, renewal),
                        )?;
                        let native = attach_player_view(&player, window, cx)?;
                        native.set_background(view.theme.background, cx);
                        native.reserve_action::<CloseMusicVideo>();
                        native.focus_handle(cx).focus(window, cx);
                        Ok((player, native))
                    });
                    match player {
                        Ok((player, native)) => {
                            player.play();
                            view.native_view = Some(native);
                            view.player = Some(player);
                            view.publish_playback(cx);
                            cx.notify();
                            true
                        }
                        Err(error) => {
                            view.fail(error, cx);
                            false
                        }
                    }
                })
                .unwrap_or(false);
            if !started {
                return;
            }

            let start = Instant::now();
            let mut displayed = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_watching = this
                    .update_in(cx, |view, _, cx| {
                        let Some(player) = &view.player else {
                            return false;
                        };
                        match player.ready() {
                            Ok(true) => displayed = true,
                            Ok(false)
                                if !displayed && start.elapsed() > Duration::from_secs(20) =>
                            {
                                view.fail(
                                    CoreError::Playback("Playback did not start in time.".into()),
                                    cx,
                                );
                                return false;
                            }
                            Ok(false) => {}
                            Err(error) => {
                                view.fail(error, cx);
                                return false;
                            }
                        }
                        view.publish_playback(cx);
                        true
                    })
                    .unwrap_or(false);
                if !keep_watching {
                    return;
                }
            }
        });
        Self {
            theme,
            focus,
            native_view: None,
            player: None,
            error: None,
            playback,
            _playback: playback_task,
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut App) {
        self.native_view.take();
        self.player.take();
        self.set_playback(MusicVideoPlayback::Closed, cx);
        window.remove_window();
    }

    fn fail(&mut self, error: CoreError, cx: &mut Context<Self>) {
        self.native_view.take();
        self.player.take();
        self.error = Some(error);
        self.set_playback(MusicVideoPlayback::Closed, cx);
        cx.notify();
    }

    fn publish_playback(&self, cx: &mut App) {
        let playing = self
            .player
            .as_ref()
            .is_some_and(MusicVideoPlayer::is_playing);
        self.set_playback(
            if playing {
                MusicVideoPlayback::Playing
            } else {
                MusicVideoPlayback::Paused
            },
            cx,
        );
    }

    fn set_playback(&self, state: MusicVideoPlayback, cx: &mut App) {
        if *self.playback.read(cx) != state {
            self.playback.update(cx, |playback, cx| {
                *playback = state;
                cx.notify();
            });
        }
    }
}

#[allow(unsafe_code)]
fn attach_player_view(
    player: &MusicVideoPlayer,
    window: &mut Window,
    cx: &mut App,
) -> CoreResult<NativeView> {
    // SAFETY: This is the player's live, detached AVPlayerView. GPUI owns its only attachment.
    unsafe { NativeView::new(player.native_view(), window, cx) }
        .map_err(|_| CoreError::Unavailable("Native music video surface"))
}

impl Render for VideoWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = div()
            .id("music-video-window")
            .size_full()
            .track_focus(&self.focus)
            .key_context(VIDEO_CONTEXT)
            .on_action(cx.listener(|view, _: &CloseMusicVideo, window, cx| view.close(window, cx)));
        if let Some(view) = &self.native_view {
            return root.child(view.clone()).into_any_element();
        }
        let theme = self.theme;
        root.bg(theme.background)
            .text_color(theme.text_primary)
            .font(ui_font())
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap_3()
            .p_6()
            .when_some(self.error.as_ref(), |el, error| el.child(error.to_string()))
            .when(self.error.is_none(), |el| {
                el.child(
                    div()
                        .id("video-loading")
                        .role(Role::Status)
                        .aria_label("Loading stream")
                        .child(loading_indicator(&theme, theme.text_secondary)),
                )
            })
            .into_any_element()
    }
}
