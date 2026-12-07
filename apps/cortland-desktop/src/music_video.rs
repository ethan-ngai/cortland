use cortland_apple::AppleCatalog;
use cortland_core::{CoreError, CoreResult, DiscoveryLink};
use cortland_platform::music_video::MusicVideoPlayer;
use cortland_ui::{CortlandTheme, MusicVideoHost, loading_indicator, theme::ui_font};
use gpui_kit::{base::Link, prelude::FluentBuilder as _, *};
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
        theme: CortlandTheme,
        volume: u8,
        cx: &mut App,
    ) -> CoreResult<()> {
        if let Some(window) = self.window.get()
            && window
                .update(cx, |view, window, _| {
                    if view.video.id == video.id && view.error.is_none() {
                        window.activate_window();
                        true
                    } else {
                        false
                    }
                })
                .unwrap_or(false)
        {
            return Ok(());
        }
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
                cx.new(|cx| VideoWindow::new(video, theme, volume, catalog, window, cx))
            })
            .map_err(|_| CoreError::Unavailable("Music video window"))?;
        self.window.set(Some(handle));
        Ok(())
    }

    fn close(&self, cx: &mut App) {
        if let Some(handle) = self.window.take() {
            let _ = handle.update(cx, |view, window, _| {
                view.close(window);
            });
        }
    }
}

struct VideoWindow {
    video: DiscoveryLink,
    theme: CortlandTheme,
    focus: FocusHandle,
    native_view: Option<NativeView>,
    player: Option<MusicVideoPlayer>,
    error: Option<CoreError>,
    _playback: Task<()>,
}

impl VideoWindow {
    fn new(
        video: DiscoveryLink,
        theme: CortlandTheme,
        volume: u8,
        catalog: Arc<AppleCatalog>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let id = video.id.clone();
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let load = cx
            .background_executor()
            .spawn(async move { catalog.open_music_video(&id) });
        let playback = cx.spawn_in(window, async move |this, cx| {
            let asset = load.await;
            let started = this
                .update_in(cx, |view, window, cx| {
                    let player = asset.and_then(|asset| {
                        let asset = Arc::new(asset);
                        let license = asset.clone();
                        let player = MusicVideoPlayer::new(
                            asset.stream_url(),
                            asset.certificate(),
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
                                    CoreError::Playback(
                                        "The music video did not start in time.".into(),
                                    ),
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
                        true
                    })
                    .unwrap_or(false);
                if !keep_watching {
                    return;
                }
            }
        });
        Self {
            video,
            theme,
            focus,
            native_view: None,
            player: None,
            error: None,
            _playback: playback,
        }
    }

    fn close(&mut self, window: &mut Window) {
        self.native_view.take();
        self.player.take();
        window.remove_window();
    }

    fn fail(&mut self, error: CoreError, cx: &mut Context<Self>) {
        self.native_view.take();
        self.player.take();
        self.error = Some(error);
        cx.notify();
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
            .on_action(cx.listener(|view, _: &CloseMusicVideo, window, _| view.close(window)));
        if let Some(view) = &self.native_view {
            return root.child(view.clone()).into_any_element();
        }
        let theme = self.theme;
        let url = self.video.url.clone();
        root.bg(theme.background)
            .text_color(theme.text_primary)
            .font(ui_font())
            .flex()
            .flex_col()
            .justify_center()
            .items_center()
            .gap_3()
            .p_6()
            .when_some(self.error.as_ref(), |el, error| {
                el.child(error.to_string()).child(
                    Link::new("open-video-in-apple-music")
                        .text_color(theme.accent_text)
                        .on_activate(move |_, _, cx| cx.open_url(&url))
                        .child("Open in Apple Music"),
                )
            })
            .when(self.error.is_none(), |el| {
                el.child(
                    div()
                        .id("video-loading")
                        .role(Role::Status)
                        .aria_label("Loading video")
                        .child(loading_indicator(&theme, theme.text_secondary)),
                )
            })
            .into_any_element()
    }
}
