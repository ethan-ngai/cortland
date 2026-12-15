//! A second presentation of the same player. Only the main window owns playback.
use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        explicit_badge::title_with_explicit_badge,
        glass::{SpringIconButton, cover_image, format_duration},
        lyrics_panel::{FullscreenCompanion, render_companion_content},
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
const HEIGHT: Pixels = px(132.);
const PANEL_HEIGHT: Pixels = px(316.);
const COVER: Pixels = px(48.);

fn size_for(panel: Option<CompanionTab>) -> Size<Pixels> {
    size(
        WIDTH,
        if panel.is_some() {
            HEIGHT + PANEL_HEIGHT
        } else {
            HEIGHT
        },
    )
}

pub(super) struct MiniPlayerHandle {
    window: AnyWindowHandle,
    panel: Option<CompanionTab>,
}

fn toggle_panel(current: Option<CompanionTab>, tab: CompanionTab) -> Option<CompanionTab> {
    (current != Some(tab)).then_some(tab)
}

struct MiniPlayer {
    owner: WeakEntity<CortlandApp>,
    main: AnyWindowHandle,
    focus: FocusHandle,
    tooltips: Rc<Tooltips>,
    gradient: Option<AmbientGradient>,
    pinned: Option<bool>,
    #[cfg(target_os = "macos")]
    grab: Rc<Cell<Option<Point<Pixels>>>>,
}

impl CortlandApp {
    pub(super) fn mini_lyrics_open(&self) -> bool {
        self.mini_player.as_ref().and_then(|mini| mini.panel) == Some(CompanionTab::Lyrics)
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
                kind: WindowKind::Normal,
                is_movable: true,
                window_bounds: Some(WindowBounds::centered(display, size_for(None), cx)),
                display_id: display,
                titlebar: None,
                app_owns_titlebar_drag: true,
                is_resizable: false,
                is_minimizable: false,
                ..Default::default()
            };
            let result = open_window(options, cx, |window, cx| {
                window.set_window_title(labels::MINI_PLAYER.text());
                let pinned =
                    cortland_platform::window_level::set_pinned(window, true).then_some(true);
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
                        pinned,
                        #[cfg(target_os = "macos")]
                        grab: Rc::default(),
                    }
                })
            });
            app.update(cx, |app, cx| match result {
                Ok((window, _)) => {
                    app.mini_player = Some(MiniPlayerHandle {
                        window,
                        panel: None,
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

    fn toggle_mini_panel(
        &mut self,
        tab: CompanionTab,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(mini) = &mut self.mini_player else {
            return;
        };
        let old_size = size_for(mini.panel);
        mini.panel = toggle_panel(mini.panel, tab);
        let new_size = size_for(mini.panel);
        if old_size != new_size {
            #[cfg(target_os = "macos")]
            if new_size.height > old_size.height {
                cortland_platform::macos_window::make_room_below(
                    window,
                    f32::from(new_size.height - old_size.height) as f64,
                );
            }
            window.resize(new_size);
        }
        if mini.panel == Some(CompanionTab::Lyrics) {
            self.load_playing_lyrics(true, cx);
        }
        window.refresh();
    }
}

impl MiniPlayer {
    #[cfg(not(target_os = "macos"))]
    fn draggable(&self, header: Div) -> Div {
        header
            .window_control_area(WindowControlArea::Drag)
            .on_mouse_down(MouseButton::Left, |_, window, cx| {
                cx.stop_propagation();
                window.start_window_move();
            })
    }

    // AppKit's performWindowDragWithEvent can stop accepting moves after
    // rapid resizes. Keep the grab local to this window and reset on release.
    #[cfg(target_os = "macos")]
    fn draggable(&self, header: Div) -> Div {
        let down = self.grab.clone();
        let drag = down.clone();
        let up = down.clone();
        header
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                down.set(Some(event.position));
                cx.stop_propagation();
            })
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if !phase.capture() {
                                return;
                            }
                            let Some(point) = drag.get() else { return };
                            if event.pressed_button != Some(MouseButton::Left) {
                                drag.set(None);
                                return;
                            }
                            cortland_platform::macos_window::move_under_pointer(
                                window,
                                f32::from(point.x).into(),
                                f32::from(point.y).into(),
                            );
                            cx.stop_propagation();
                        });
                        window.on_mouse_event(move |event: &MouseUpEvent, phase, _, _| {
                            if phase.capture() && event.button == MouseButton::Left {
                                up.set(None);
                            }
                        });
                    },
                )
                .absolute()
                .size_full(),
            )
    }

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
        let pinned = self.pinned == Some(true);
        let pin = SpringIconButton::new(
            "mini-pin",
            CortlandIcon::Pin,
            28.,
            15.,
            pinned,
            theme.text_secondary,
            theme.accent_soft,
            theme.row_hover,
            cx.listener(|this, _, window, cx| {
                if let Some(old) = this.pinned
                    && cortland_platform::window_level::set_pinned(window, !old)
                {
                    this.pinned = Some(!old);
                    cx.notify();
                }
            }),
        )
        .active_glyph(CortlandIcon::Pin, theme.accent_text)
        .disabled(self.pinned.is_none())
        .tooltip(
            match self.pinned {
                Some(true) => labels::UNPIN_WINDOW,
                Some(false) => labels::PIN_WINDOW,
                None => labels::PIN_UNAVAILABLE,
            }
            .text(),
            theme,
        );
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
            let panel = app.mini_player.as_ref().and_then(|mini| mini.panel);
            let controls = transport_controls(app, &theme, TransportSize::Dock, window, cx);
            let button = |tab, id: &'static str, glyph, active, label: &'static str| {
                SpringIconButton::new(
                    id,
                    glyph,
                    30.,
                    17.,
                    panel == Some(tab),
                    theme.text_secondary,
                    theme.accent_soft,
                    theme.row_hover,
                    cx.listener(move |app, _, window, cx| app.toggle_mini_panel(tab, window, cx)),
                )
                .active_glyph(active, theme.accent_text)
                .tooltip(label, theme)
            };
            let lyrics = button(
                CompanionTab::Lyrics,
                "mini-lyrics",
                CortlandIcon::LyricsOutline,
                CortlandIcon::LyricsFilled,
                labels::TOGGLE_LYRICS.text(),
            );
            let queue = button(
                CompanionTab::Queue,
                "mini-queue",
                CortlandIcon::QueueList,
                CortlandIcon::QueueList,
                labels::TOGGLE_QUEUE.text(),
            );
            let header = div()
                .flex_none()
                .h(HEIGHT)
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .pr_2()
                        .child(self.draggable(details(app, theme, window, cx)))
                        .child(pin)
                        .child(back)
                        .child(close),
                )
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .justify_center()
                        .px_3()
                        .pb_1()
                        .gap_1()
                        .when(app.can_seek(), |row| {
                            row.child(timeline(app, theme, window, cx))
                        })
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .items_center()
                                        .when(app.can_adjust_volume(), |row| {
                                            row.child(volume_controls(app, &theme, px(54.), cx))
                                        }),
                                )
                                .child(controls.flex_none())
                                .child(
                                    div()
                                        .flex_1()
                                        .flex()
                                        .justify_end()
                                        .items_center()
                                        .gap_1()
                                        .child(lyrics)
                                        .child(queue),
                                ),
                        ),
                );
            let root = app
                .transport_actions(root, cx)
                .on_action(cx.listener(|app, _: &app_menu::Lyrics, window, cx| {
                    app.toggle_mini_panel(CompanionTab::Lyrics, window, cx)
                }))
                .on_action(cx.listener(|app, _: &app_menu::Queue, window, cx| {
                    app.toggle_mini_panel(CompanionTab::Queue, window, cx)
                }))
                .font(ui_font())
                .text_color(theme.text_primary)
                .bg(background.background())
                .flex()
                .flex_col()
                .child(header);
            let opacity = spring(
                "mini-panel-opacity",
                f32::from(panel.is_some()),
                Spring::new(Duration::from_millis(200))
                    .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
                window,
                cx,
            );
            root.when_some(panel, |root, tab| {
                root.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .opacity(opacity.clamp(0., 1.))
                        .child(render_companion_content(
                            app,
                            tab,
                            window.viewport_size().width.into(),
                            background.into(),
                            Some(FullscreenCompanion {
                                padding: rems(0.875).to_pixels(window.rem_size()),
                                text_scale: 1.,
                                follow_anchor: None,
                                viewport_extension: px(0.),
                            }),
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
    // One continuous drag surface, including the margins and space between
    // artwork and text. Buttons and sliders live outside this hit region.
    div()
        .flex_1()
        .min_w_0()
        .h(px(66.))
        .pl_3()
        .pr_2()
        .flex()
        .items_center()
        .gap_3()
        .child(cover.flex_none())
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(title)
                .child(artist),
        )
}

fn timeline(
    app: &CortlandApp,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let state = app.playback_state();
    let elapsed = state.position.as_secs();
    let remaining = state.duration.as_secs().saturating_sub(elapsed);
    div()
        .flex()
        .items_center()
        .gap_2()
        .font(tabular_sans_font())
        .text_size(rems(0.6875))
        .line_height(px(14.))
        .text_color(theme.dock_metadata)
        .child(format_duration(elapsed))
        .child(
            div()
                .flex_1()
                .child(scrub_slider("mini-scrub", px(16.), window, cx)),
        )
        .child(format!("−{}", format_duration(remaining)))
}

#[cfg(test)]
mod tests {
    use super::{CompanionTab, size_for, toggle_panel};

    #[test]
    fn switching_panels_keeps_the_window_expanded_until_the_active_tab_is_toggled() {
        let queue = toggle_panel(None, CompanionTab::Queue);
        assert_eq!(queue, Some(CompanionTab::Queue));
        assert!(size_for(queue).height > size_for(None).height);
        let lyrics = toggle_panel(queue, CompanionTab::Lyrics);
        assert_eq!(lyrics, Some(CompanionTab::Lyrics));
        assert_eq!(size_for(lyrics), size_for(queue));
        assert_eq!(toggle_panel(lyrics, CompanionTab::Lyrics), None);
        assert_eq!(toggle_panel(queue, CompanionTab::Queue), None);
    }
}
