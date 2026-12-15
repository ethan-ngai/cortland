//! A second presentation of the same player. Only the main window owns playback.
use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        explicit_badge::title_with_explicit_badge,
        glass::{SpringIconButton, cover_image, format_duration},
        lyrics_panel::render_companion_content,
        now_playing_dock::{
            TransportSize, fade_detail, scrub_slider, transport_controls, volume_controls,
        },
    },
    labels,
    theme::{
        DOCK_ARTIST_LINE_HEIGHT, DOCK_ARTIST_SIZE, DOCK_COVER_RADIUS, DOCK_TITLE_LINE_HEIGHT,
        DOCK_TITLE_SIZE, tabular_sans_font,
    },
};

const WIDTH: Pixels = px(376.);
const HEIGHT: Pixels = px(120.);
const LYRICS_HEIGHT: Pixels = px(316.);
const COVER: Pixels = px(58.);

fn size_for(lyrics: bool) -> Size<Pixels> {
    size(
        WIDTH,
        if lyrics {
            HEIGHT + LYRICS_HEIGHT
        } else {
            HEIGHT
        },
    )
}

pub(super) struct MiniPlayerHandle {
    window: AnyWindowHandle,
    lyrics: bool,
}

struct MiniPlayer {
    owner: WeakEntity<CortlandApp>,
    main: AnyWindowHandle,
    focus: FocusHandle,
    tooltips: Rc<Tooltips>,
    gradient: Option<AmbientGradient>,
}

impl CortlandApp {
    pub(super) fn mini_lyrics_open(&self) -> bool {
        self.mini_player.as_ref().is_some_and(|mini| mini.lyrics)
    }

    pub(super) fn open_mini_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let main = window.window_handle();
        let owner = cx.weak_entity();
        let display = window.display(cx).map(|display| display.id());
        // The first draw reads the owner, so wait until the originating action has returned.
        cx.defer(move |cx| {
            let Some(app) = owner.upgrade() else { return };
            let existing = app.read(cx).mini_player.as_ref().map(|mini| mini.window);
            if let Some(handle) = existing
                && handle
                    .update(cx, |_, window, _| window.activate_window())
                    .is_ok()
            {
                return;
            }
            let options = WindowOptions {
                kind: if cfg!(target_os = "macos") {
                    WindowKind::Normal
                } else if cfg!(target_os = "windows") {
                    // GPUI's WS_EX_TOOLWINDOW | WS_EX_TOPMOST window.
                    WindowKind::PopUp
                } else {
                    WindowKind::Floating
                },
                window_bounds: Some(WindowBounds::centered(display, size_for(false), cx)),
                display_id: display,
                titlebar: None,
                app_owns_titlebar_drag: true,
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            };
            let result = open_window(options, cx, |window, cx| {
                window.set_window_title(labels::MINI_PLAYER.text());
                #[cfg(target_os = "macos")]
                cortland_platform::macos_window::float_window(window);
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    let initial = focus.clone();
                    window.defer(cx, move |window, cx| initial.focus(window, cx));
                    cx.observe(&app, |_, _, cx| cx.notify()).detach();
                    cx.observe_release_in(&app, window, |_, _, window, _| window.remove_window())
                        .detach();
                    let id = window.window_handle().window_id();
                    cx.on_release(move |view: &mut MiniPlayer, cx| {
                        let _ = view.owner.update(cx, |app, _| {
                            if app
                                .mini_player
                                .as_ref()
                                .is_some_and(|mini| mini.window.window_id() == id)
                            {
                                app.mini_player = None;
                            }
                        });
                    })
                    .detach();
                    MiniPlayer {
                        owner,
                        main,
                        focus,
                        tooltips: Rc::new(Tooltips::new(cx)),
                        gradient: None,
                    }
                })
            });
            app.update(cx, |app, cx| match result {
                Ok((window, _)) => {
                    app.mini_player = Some(MiniPlayerHandle {
                        window,
                        lyrics: false,
                    })
                }
                Err(_) => {
                    app.playback_error =
                        Some(cortland_core::CoreError::Unavailable("Mini Player").into());
                    cx.notify();
                }
            });
        });
    }

    fn toggle_mini_lyrics(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(mini) = &mut self.mini_player else {
            return;
        };
        mini.lyrics = !mini.lyrics;
        window.resize(size_for(mini.lyrics));
        if mini.lyrics {
            self.load_playing_lyrics(true, cx);
        }
        window.refresh();
    }
}

impl MiniPlayer {
    fn return_to_main(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        action: Option<Box<dyn Action>>,
    ) {
        let main = self.main;
        window.remove_window();
        cx.defer(move |cx| {
            let _ = main.update(cx, |_, window, cx| {
                window.activate_window();
                if let Some(action) = action {
                    window.dispatch_action(action, cx);
                }
            });
        });
    }

    fn backdrop(&mut self, app: &CortlandApp, window: &mut Window, cx: &mut App) -> CanvasGradient {
        let theme = app.theme();
        let stops = app.current_track().map_or([theme.background; 2], |track| {
            let colors = app.track_cover_art(track).waveform_gradient;
            theme.fullscreen_ambient([colors[0].0, colors[5].1])
        });
        let gradient = self
            .gradient
            .get_or_insert_with(|| AmbientGradient::new(stops));
        gradient.retarget(stops);
        let position = spring(
            "mini-ambient",
            gradient.epoch as f32,
            BACKDROP_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        );
        CanvasGradient {
            stops: gradient.sample(position),
            artwork_field: false,
        }
    }
}

impl Render for MiniPlayer {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(owner) = self.owner.upgrade() else {
            return div().into_any_element();
        };
        self.tooltips.bind_window(window, cx);
        let theme = owner.read(cx).theme();
        let back = SpringIconButton::new(
            "mini-return",
            CortlandIcon::Maximize,
            28.,
            15.,
            false,
            theme.text_secondary,
            theme.accent_soft,
            theme.row_hover,
            cx.listener(|this, _, window, cx| this.return_to_main(window, cx, None)),
        )
        .tooltip(labels::SHOW_MAIN_WINDOW.text(), theme);
        let close = SpringIconButton::new(
            "mini-close",
            CortlandIcon::Close,
            28.,
            15.,
            false,
            theme.text_secondary,
            theme.accent_soft,
            theme.row_hover,
            |_, window, _| window.remove_window(),
        )
        .tooltip(labels::CLOSE_WINDOW.text(), theme);
        let root = div()
            .id("mini-player")
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &app_menu::MiniPlayer, window, cx| {
                this.return_to_main(window, cx, None)
            }))
            .on_action(cx.listener(|this, _: &app_menu::Queue, window, cx| {
                let visible = this.owner.upgrade().is_some_and(|app| {
                    app.read(cx).visible_companion() == Some(CompanionTab::Queue)
                });
                this.return_to_main(
                    window,
                    cx,
                    (!visible).then(|| Box::new(app_menu::Queue) as Box<dyn Action>),
                )
            }))
            .on_action(
                cx.listener(|this, _: &app_menu::FullscreenPlayer, window, cx| {
                    let visible = this
                        .owner
                        .upgrade()
                        .is_some_and(|app| app.read(cx).fullscreen_player.is_open());
                    this.return_to_main(
                        window,
                        cx,
                        (!visible).then(|| Box::new(app_menu::FullscreenPlayer) as Box<dyn Action>),
                    )
                }),
            )
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.return_to_main(window, cx, None);
                } else {
                    let _ = this
                        .owner
                        .update(cx, |app, cx| app.handle_playback_key(event, window, cx));
                }
            }));
        owner.update(cx, |app, cx| {
            app.sync_sliders(window, cx);
            let background = self.backdrop(app, window, cx);
            let lyrics = app.mini_lyrics_open();
            let controls = transport_controls(app, &theme, TransportSize::Dock, window, cx);
            let toggle = SpringIconButton::new(
                "mini-lyrics",
                CortlandIcon::LyricsOutline,
                30.,
                18.,
                lyrics,
                theme.text_secondary,
                theme.accent_soft,
                theme.row_hover,
                cx.listener(|app, _, window, cx| app.toggle_mini_lyrics(window, cx)),
            )
            .active_glyph(CortlandIcon::LyricsFilled, theme.accent_text)
            .tooltip(labels::TOGGLE_LYRICS.text(), theme);
            let header = div()
                .flex_none()
                .h(HEIGHT)
                .px_3()
                .flex()
                .flex_col()
                .justify_center()
                .gap_1p5()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(details(app, theme, window, cx))
                        .child(div().flex().items_center().child(back).child(close)),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(controls)
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(toggle)
                                .when(app.can_adjust_volume(), |row| {
                                    row.child(volume_controls(app, &theme, px(64.), cx))
                                }),
                        ),
                );
            let root = app
                .transport_actions(root, cx)
                .on_action(cx.listener(|app, _: &app_menu::Lyrics, window, cx| {
                    app.toggle_mini_lyrics(window, cx)
                }))
                .font(ui_font())
                .text_color(theme.text_primary)
                .bg(background.background())
                .flex()
                .flex_col()
                .child(header);
            let opacity = spring(
                "mini-lyrics-opacity",
                f32::from(lyrics),
                Spring::new(Duration::from_millis(200))
                    .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
                window,
                cx,
            );
            root.when(lyrics, |root| {
                root.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .opacity(opacity.clamp(0., 1.))
                        .child(render_companion_content(
                            app,
                            CompanionTab::Lyrics,
                            window.viewport_size().width.into(),
                            background.into(),
                            None,
                            window,
                            cx,
                        )),
                )
            })
            .child(self.tooltips.overlay.clone())
            .into_any_element()
        })
    }
}

fn details(
    app: &CortlandApp,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let travel = !theme.reduce_motion && !cx.reduce_motion();
    let track = app.current_track();
    let cover = fade_detail(
        "mini-cover",
        app.playing_cover(),
        PartialEq::eq,
        travel,
        window,
        cx,
        |cover, _, _, _| cover_image(cover.clone(), COVER, DOCK_COVER_RADIUS, &theme, false),
    );
    let title = track.map_or(("Cortland", false), |t| (t.title.as_str(), t.explicit));
    let title = fade_detail(
        "mini-title",
        (SharedString::from(title.0), title.1),
        PartialEq::eq,
        travel,
        window,
        cx,
        |(title, explicit), _, _, _| {
            title_with_explicit_badge(
                div()
                    .truncate()
                    .text_size(DOCK_TITLE_SIZE)
                    .line_height(DOCK_TITLE_LINE_HEIGHT)
                    .font_weight(FontWeight::MEDIUM)
                    .child(title.clone()),
                *explicit,
                theme,
            )
        },
    );
    let artist = fade_detail(
        "mini-artist",
        SharedString::from(track.map_or(labels::MINI_PLAYER.text(), |t| &t.artist)),
        PartialEq::eq,
        travel,
        window,
        cx,
        |artist, _, _, _| {
            div()
                .truncate()
                .text_size(DOCK_ARTIST_SIZE)
                .line_height(DOCK_ARTIST_LINE_HEIGHT)
                .text_color(theme.text_secondary)
                .child(artist.clone())
        },
    );
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .items_center()
        .gap_3()
        .child(
            cover
                .flex_none()
                .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move()),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .justify_center()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .on_mouse_down(MouseButton::Left, |_, window, _| window.start_window_move())
                        .child(title)
                        .child(artist),
                )
                .when(app.can_seek(), |row| {
                    row.child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(div().flex_1().child(scrub_slider(
                                "mini-scrub",
                                px(14.),
                                window,
                                cx,
                            )))
                            .child(
                                div()
                                    .font(tabular_sans_font())
                                    .text_size(rems(0.6875))
                                    .line_height(px(14.))
                                    .text_color(theme.dock_metadata)
                                    .child(format_duration(
                                        app.playback_state().position.as_secs(),
                                    )),
                            ),
                    )
                }),
        )
}
