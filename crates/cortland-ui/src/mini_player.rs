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
const MIN_WIDTH: Pixels = px(360.);
const MAX_WIDTH: Pixels = px(520.);
const MAX_COMPACT: Pixels = px(180.);

const MIN_PANEL: Pixels = px(192.);

// Remember user dimensions only at rest. Intermediate native resize events
// must never become the destination of a reversed transition.
struct PanelLayout {
    compact: Pixels,
    panel_height: Pixels,
    content: Option<CompanionTab>,
    open: bool,
    moving: bool,
}

impl Default for PanelLayout {
    fn default() -> Self {
        Self {
            compact: HEIGHT,
            panel_height: PANEL_HEIGHT,
            content: None,
            open: false,
            moving: false,
        }
    }
}

impl PanelLayout {
    fn height_limits(&self) -> (Pixels, Pixels) {
        if self.moving {
            (self.compact, Pixels::MAX)
        } else if self.open {
            (self.compact + MIN_PANEL, Pixels::MAX)
        } else {
            (HEIGHT, MAX_COMPACT)
        }
    }

    fn update(
        &mut self,
        tab: Option<CompanionTab>,
        height: Pixels,
        progress: f32,
    ) -> Option<Pixels> {
        if !self.moving {
            if self.open {
                self.panel_height = (height - self.compact).max(MIN_PANEL);
            } else {
                self.compact = height.clamp(HEIGHT, MAX_COMPACT);
            }
        }
        self.content = tab.or(self.content);
        if self.open != tab.is_some() {
            self.open = tab.is_some();
            self.moving = true;
        }
        if !self.moving {
            return None;
        }
        if progress == f32::from(self.open) {
            self.moving = false;
            self.content = tab;
        }
        Some((self.compact + self.panel_height * progress).round())
    }
}

pub(super) struct MiniPlayerHandle {
    window: AnyWindowHandle,
    panel: Option<CompanionTab>,
}

fn toggle_panel(current: Option<CompanionTab>, tab: CompanionTab) -> Option<CompanionTab> {
    (current != Some(tab)).then_some(tab)
}

enum Visibility {
    Opening,
    Visible,
    Closing,
    Returning(Option<Box<dyn Action>>),
}

struct MiniPlayer {
    owner: WeakEntity<CortlandApp>,
    main: AnyWindowHandle,
    focus: FocusHandle,
    tooltips: Rc<Tooltips>,
    gradient: Option<AmbientGradient>,
    pinned: Option<bool>,
    layout: PanelLayout,
    visibility: Visibility,
    #[cfg(target_os = "macos")]
    limits: Option<(Pixels, Pixels)>,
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
                // The mini player stays visible while another app has focus.
                // Let requested lyric frames follow the display in either state.
                inactive_frame_interval: None,
                is_movable: true,
                window_bounds: Some(WindowBounds::centered(display, size(WIDTH, HEIGHT), cx)),
                display_id: display,
                // GPUI only gives AppKit a resizable frame with a title bar.
                // Hide the native controls after creation to keep our own header.
                titlebar: cfg!(target_os = "macos").then_some(TitlebarOptions {
                    title: None,
                    appears_transparent: true,
                    traffic_light_position: None,
                }),
                app_owns_titlebar_drag: true,
                is_resizable: true,
                window_min_size: Some(size(MIN_WIDTH, HEIGHT)),
                is_minimizable: false,
                ..Default::default()
            };
            let result = open_window(options, cx, |window, cx| {
                window.set_window_title(labels::MINI_PLAYER.text());
                #[cfg(target_os = "macos")]
                {
                    window.set_native_titlebar_visibility(false);
                    cortland_platform::macos_window::anchor_resize_to_top_left(window);
                    cortland_platform::macos_window::set_window_alpha(window, 0.);
                }
                let pinned =
                    cortland_platform::window_level::set_pinned(window, true).then_some(true);
                cx.new(|cx| {
                    let weak = cx.weak_entity();
                    window.on_window_should_close(cx, move |_, cx| {
                        weak.update(cx, |view: &mut MiniPlayer, cx| view.close(cx))
                            .is_err()
                    });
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
                        layout: PanelLayout::default(),
                        visibility: Visibility::Opening,
                        #[cfg(target_os = "macos")]
                        limits: None,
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
        mini.panel = toggle_panel(mini.panel, tab);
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

    fn close(&mut self, cx: &mut Context<Self>) {
        self.visibility = Visibility::Closing;
        cx.notify();
    }

    fn window_transition(
        &mut self,
        reduce_motion: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        let opening = matches!(self.visibility, Visibility::Opening);
        let visible = matches!(self.visibility, Visibility::Visible);
        let opacity = spring(
            "mini-window",
            f32::from(visible || (opening && reduce_motion)),
            Spring::new(Duration::from_millis(190))
                .with_damping(1.)
                .with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        if opening {
            self.visibility = Visibility::Visible;
            window.on_next_frame(|window, _| window.refresh());
        } else if !visible && opacity < 0.01 {
            window.remove_window();
            if let Visibility::Returning(action) = &mut self.visibility {
                let main = self.main;
                let action = action.take();
                cx.defer(move |cx| {
                    let _ = main.update(cx, |_, window, cx| {
                        window.activate_window();
                        if let Some(action) = action {
                            window.dispatch_action(action, cx);
                        }
                    });
                });
            }
        }
        #[cfg(target_os = "macos")]
        {
            cortland_platform::macos_window::set_window_alpha(window, opacity);
            1.
        }
        #[cfg(not(target_os = "macos"))]
        opacity
    }

    fn resize(&mut self, panel: Option<CompanionTab>, progress: f32, window: &mut Window) {
        let viewport = window.viewport_size();
        let target = self.layout.update(panel, viewport.height, progress);
        let (min, max) = self.layout.height_limits();
        #[cfg(target_os = "macos")]
        if self.limits != Some((min, max)) {
            let points = |value: Pixels| f64::from(f32::from(value));
            cortland_platform::macos_window::set_content_limits(
                window,
                (points(MIN_WIDTH), points(min)),
                (points(MAX_WIDTH), points(max)),
            );
            self.limits = Some((min, max));
        }
        let width = viewport.width.clamp(MIN_WIDTH, MAX_WIDTH);
        let height = target.unwrap_or(viewport.height).clamp(min, max);
        if size(width, height) != viewport {
            #[cfg(target_os = "macos")]
            if height > viewport.height {
                cortland_platform::macos_window::make_room_below(
                    window,
                    f32::from(height - viewport.height).into(),
                );
            }
            window.resize(size(width, height));
        }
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
        let opacity = self.window_transition(theme.reduce_motion || cx.reduce_motion(), window, cx);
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
        let close = SpringIconButton::new(
            "mini-close",
            CortlandIcon::Close,
            28.,
            15.,
            false,
            theme.text_secondary,
            theme.accent_soft,
            theme.row_hover,
            cx.listener(|this, _, _, cx| this.close(cx)),
        )
        .tooltip(labels::CLOSE_WINDOW.text(), theme);
        let root = div()
            .id("mini-player")
            .opacity(opacity)
            .on_action(cx.listener(|this, _: &app_menu::CloseWindow, _, cx| this.close(cx)))
            .size_full()
            .overflow_hidden()
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &app_menu::MiniPlayer, _, cx| {
                this.visibility = Visibility::Returning(None);
                cx.notify()
            }))
            .on_action(cx.listener(|this, _: &app_menu::FullscreenPlayer, _, cx| {
                let visible = this
                    .owner
                    .upgrade()
                    .is_some_and(|app| app.read(cx).fullscreen_player.is_open());
                this.visibility = Visibility::Returning(
                    (!visible).then(|| Box::new(app_menu::FullscreenPlayer) as Box<dyn Action>),
                );
                cx.notify()
            }))
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" {
                    this.visibility = Visibility::Returning(None);
                    cx.notify();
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
            let progress = spring(
                "mini-panel",
                f32::from(panel.is_some()),
                Spring::new(Duration::from_millis(310))
                    .with_damping(1.)
                    .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
                window,
                cx,
            )
            .clamp(0., 1.);
            self.resize(panel, progress, window);
            let header_height = self.layout.compact;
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
                .h(header_height)
                .flex()
                .flex_col()
                .child(
                    div()
                        .flex()
                        .items_start()
                        .pr_2()
                        .child(self.draggable(details(
                            app,
                            theme,
                            header_height - HEIGHT,
                            window,
                            cx,
                        )))
                        .child(div().flex().flex_none().pt_2().child(pin).child(close)),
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
                        .when_some(timeline_duration(app), |row, duration| {
                            row.child(timeline(app, duration, theme, window, cx))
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
            root.when_some(self.layout.content, |root, tab| {
                // Reveal a fixed viewport so resizing doesn't retarget lyric auto-follow.
                let content = render_companion_content(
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
                );
                root.child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .overflow_hidden()
                        .opacity(progress)
                        .when(panel.is_none(), |panel| panel.block_mouse_except_scroll())
                        .child(content.h(self.layout.panel_height)),
                )
            })
            .child(self.tooltips.overlay.clone())
            .into_any_element()
        })
    }
}

fn metadata_scale(width: Pixels, extra: Pixels) -> f32 {
    let horizontal = (width - WIDTH) / (MAX_WIDTH - WIDTH);
    let vertical = extra / (MAX_COMPACT - HEIGHT);
    1. + 0.2 * (horizontal.clamp(0., 1.) + vertical.clamp(0., 1.))
}

fn details(
    app: &CortlandApp,
    theme: CortlandTheme,
    extra: Pixels,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let travel = !theme.reduce_motion && !cx.reduce_motion();
    let track = app.current_track();
    let side = COVER + extra;
    let scale = metadata_scale(window.viewport_size().width, extra);
    // Request a single sharp rendition for the full resize range. A drag
    // shouldn't have to wait for successive thumbnail downloads.
    let artwork = track.and_then(|track| {
        let width = COVER + (MAX_COMPACT - HEIGHT);
        if track.artwork_url.is_none()
            && let Some(album) = app
                .playing_album()
                .or_else(|| app.canonical_album_for_track(track))
            && let Some(url) = album.artwork_url.as_deref()
        {
            return app.demand_cover(&album.id, Some(url), width, cx);
        }
        app.demand_track_cover(track, width, cx.weak_entity())
    });
    let cover = fade_detail(
        "mini-cover",
        app.playing_cover(),
        PartialEq::eq,
        travel,
        window,
        cx,
        |cover, _, _, _| cover_image(cover.clone(), side, DOCK_COVER_RADIUS, &theme, false),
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
                    .text_size(DOCK_TITLE_SIZE * scale)
                    .line_height(DOCK_TITLE_LINE_HEIGHT * scale)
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
                .text_size(DOCK_ARTIST_SIZE * scale)
                .line_height(DOCK_ARTIST_LINE_HEIGHT * scale)
                .text_color(theme.text_secondary)
                .child(artist.clone())
        },
    );
    // One continuous drag surface, including the margins and space between
    // artwork and text. Buttons and sliders live outside this hit region.
    div()
        .flex_1()
        .min_w_0()
        .h(px(66.) + extra)
        .pl_3()
        .pr_2()
        .flex()
        .items_center()
        .gap_3()
        .children(artwork)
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

// A pending play command temporarily disables seeking. Keep the row mounted
// for songs, using catalog timing until the engine reports its duration.
fn timeline_duration(app: &CortlandApp) -> Option<Duration> {
    let state = app.playback_state();
    if !state.duration.is_zero() {
        return Some(state.duration);
    }
    if app.stations.broadcast_track().is_some() {
        return None;
    }
    app.current_track().map(|track| track.duration)
}

fn timeline(
    app: &CortlandApp,
    duration: Duration,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let state = app.playback_state();
    let elapsed = state.position.as_secs();
    let total = duration.as_secs();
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
                .child(scrub_slider("mini-scrub", px(16.), window, cx))
                .when(!app.can_seek(), |slider| {
                    slider.child(div().absolute().inset_0().occlude())
                }),
        )
        .child(format_duration(total))
}

#[cfg(test)]
mod tests {
    use super::{CompanionTab, PanelLayout, Pixels, metadata_scale, px, toggle_panel};

    #[test]
    fn metadata_grows_with_both_dimensions_but_stays_bounded() {
        assert_eq!(metadata_scale(px(360.), px(0.)), 1.);
        assert_eq!(metadata_scale(px(376.), px(48.)), 1.2);
        assert_eq!(metadata_scale(px(520.), px(0.)), 1.2);
        assert_eq!(metadata_scale(px(720.), px(120.)), 1.4);
    }

    #[test]
    fn resize_limits_reserve_the_panel_and_release_it_for_collapse() {
        let mut layout = PanelLayout::default();
        layout.update(None, px(400.), 0.);
        assert_eq!(layout.compact, px(180.));
        for tab in [CompanionTab::Queue, CompanionTab::Lyrics] {
            layout.update(Some(tab), px(180.), 1.);
            layout.update(Some(tab), px(132.), 1.);
            assert_eq!(layout.height_limits(), (px(372.), Pixels::MAX));
            assert_eq!(layout.update(None, px(372.), 0.5), Some(px(276.)));
            assert_eq!(layout.height_limits(), (px(180.), Pixels::MAX));
            layout.update(None, px(276.), 0.);
            assert_eq!(layout.height_limits(), (px(132.), px(180.)));
        }
    }

    #[test]
    fn switching_panels_keeps_the_window_expanded_until_the_active_tab_is_toggled() {
        let queue = toggle_panel(None, CompanionTab::Queue);
        assert_eq!(queue, Some(CompanionTab::Queue));
        let lyrics = toggle_panel(queue, CompanionTab::Lyrics);
        assert_eq!(lyrics, Some(CompanionTab::Lyrics));
        assert_eq!(toggle_panel(lyrics, CompanionTab::Lyrics), None);
        assert_eq!(toggle_panel(queue, CompanionTab::Queue), None);
    }

    #[test]
    fn panel_retains_content_through_close_and_reversal() {
        let mut layout = PanelLayout::default();
        let tab = Some(CompanionTab::Lyrics);
        assert_eq!(layout.update(tab, px(160.), 0.5), Some(px(318.)));
        assert_eq!(layout.update(None, px(318.), 0.25), Some(px(239.)));
        assert_eq!(layout.content, tab);
        assert_eq!(layout.update(tab, px(239.), 1.), Some(px(476.)));
        assert_eq!(layout.update(None, px(476.), 0.), Some(px(160.)));
        assert_eq!(layout.content, None);
    }

    #[test]
    fn resized_panel_survives_switching_and_reopening() {
        let mut layout = PanelLayout::default();
        let queue = Some(CompanionTab::Queue);
        layout.update(queue, px(132.), 1.);
        assert_eq!(
            layout.update(Some(CompanionTab::Lyrics), px(960.), 1.),
            None
        );
        assert_eq!(layout.update(None, px(960.), 0.), Some(px(132.)));
        assert_eq!(layout.update(queue, px(132.), 1.), Some(px(960.)));
    }
}
