#[path = "fullscreen_player/layout.rs"]
mod layout;

use self::layout::FullscreenLayout;
use super::CortlandApp;
use crate::components::fullscreen_backdrop::FullscreenEdgeColors;
use crate::{
    artwork::{FullscreenCover, control_scrim},
    assets::CortlandIcon,
    components::{
        audio_quality_badge::AudioQualityBadge,
        explicit_badge::fading_explicit_badge,
        fullscreen_backdrop::{artwork_handoff, backdrop_field, fullscreen_cover},
        glass::{SpringIconButton, cover_image, format_duration},
        item_menu::MenuTarget,
        liquid_glass::{GlassKind, LiquidGlass},
        lyrics_panel::{CompanionTab, FullscreenCompanion, render_companion_content},
        motion_artwork::{MotionArtwork, MotionArtworkShape},
        now_playing_dock::{
            VOLUME_BUTTON_SIZE, fade_detail, favorite_button, repeat_button,
            scrub_slider_with_target, shuffle_button, transport_controls, volume_controls,
            volume_controls_with_target,
        },
        scroll_edge_blur::ScrollEdgeSurface,
    },
    theme::{
        AUDIO_QUALITY_LINE_HEIGHT, EXPLICIT_BADGE_GAP, FULLSCREEN_ARTIST_SIZE,
        FULLSCREEN_CHROME_BUTTON, FULLSCREEN_CHROME_INSET, FULLSCREEN_COMPACT_ARTIST_SIZE,
        FULLSCREEN_COMPACT_COVER_SIZE, FULLSCREEN_COMPACT_TITLE_SIZE, FULLSCREEN_PORTRAIT_TARGET,
        FULLSCREEN_TIME_SIZE, FULLSCREEN_TITLE_SIZE, tabular_sans_font,
    },
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{rc::Rc, time::Duration};

const SCENE_SPRING: Spring = Spring::new(Duration::from_millis(250)).with_damping(0.95);

#[derive(Default, PartialEq, Eq)]
enum NativeFullscreen {
    #[default]
    Windowed,
    Borrowed,
    Entering,
    Owned,
    Leaving,
}

#[derive(Clone, PartialEq, Eq)]
pub(super) enum FullscreenArtwork {
    Bundled(String),
    Remote(String),
}

pub(super) struct FullscreenPlayer {
    open: bool,
    tab: Option<CompanionTab>,
    last_tab: CompanionTab,
    native: NativeFullscreen,
    scene_epoch: u32,
    pub(super) artwork_source: Option<FullscreenArtwork>,
    pub(super) artwork: Option<FullscreenCover>,
}

impl Default for FullscreenPlayer {
    fn default() -> Self {
        Self {
            open: false,
            tab: Some(CompanionTab::Lyrics),
            last_tab: CompanionTab::Lyrics,
            native: NativeFullscreen::Windowed,
            scene_epoch: 0,
            artwork_source: None,
            artwork: None,
        }
    }
}

impl FullscreenPlayer {
    pub(super) fn is_open(&self) -> bool {
        self.open
    }

    fn set_open(&mut self, open: bool) {
        self.open = open;
        self.scene_epoch += 1;
    }

    // A second shortcut during a native transition updates the desired scene immediately.
    // Issue the opposite native toggle only once the platform reports the first change.
    fn sync_native(&mut self, fullscreen: bool) -> bool {
        use NativeFullscreen::*;
        match (&self.native, fullscreen) {
            (Windowed, true) if self.open => self.native = Borrowed,
            (Windowed, false) if self.open => {
                self.native = Entering;
                return true;
            }
            (Entering, true) if self.open => self.native = Owned,
            (Entering | Owned, true) if !self.open => {
                self.native = Leaving;
                return true;
            }
            (Owned | Borrowed, false) => {
                if self.open {
                    self.set_open(false);
                }
                self.native = Windowed;
            }
            (Borrowed, true) if !self.open => self.native = Windowed,
            (Leaving, false) if self.open => {
                self.native = Entering;
                return true;
            }
            (Leaving, false) => self.native = Windowed,
            _ => {}
        }
        false
    }
}

impl CortlandApp {
    pub(super) fn visible_companion(&self) -> Option<CompanionTab> {
        if self.fullscreen_player.open {
            self.fullscreen_player.tab
        } else {
            self.companion_open.then_some(self.companion_tab)
        }
    }

    pub(crate) fn toggle_fullscreen_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let open = !self.fullscreen_player.open;
        self.tooltips.dismiss(cx);
        self.close_item_menu(window, cx);
        if self.settings_open() {
            self.close_settings(window, cx);
        }
        self.dismiss_search_preview(cx);
        self.focus_handle.focus(window, cx);
        self.fullscreen_player.set_open(open);
        if open {
            self.load_playing_artwork(cx);
        }
        self.load_playing_lyrics(open, cx);
        self.sync_fullscreen_player(window, cx);
        cx.notify();
    }

    pub(super) fn sync_fullscreen_player(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was_open = self.fullscreen_player.open;
        let fullscreen =
            window.is_fullscreen() || cfg!(target_os = "macos") && window.is_simple_fullscreen();
        #[cfg(target_os = "macos")]
        if !fullscreen && matches!(self.fullscreen_player.native, NativeFullscreen::Leaving) {
            // AppKit can lose mouse tracking when the window's titled style is restored.
            window.on_next_frame(|window, _| {
                cortland_platform::macos_window::enable_mouse_move_events(window);
            });
        }
        if self.fullscreen_player.sync_native(fullscreen) {
            window.defer(cx, |window, _| {
                #[cfg(target_os = "macos")]
                window.toggle_simple_fullscreen();
                #[cfg(not(target_os = "macos"))]
                window.toggle_fullscreen();
            });
        }
        if was_open && !self.fullscreen_player.open {
            self.tooltips.dismiss(cx);
            self.close_item_menu(window, cx);
            self.focus_handle.focus(window, cx);
            self.load_playing_lyrics(false, cx);
        }
    }

    pub(super) fn toggle_fullscreen_companion(
        &mut self,
        tab: CompanionTab,
        cx: &mut Context<Self>,
    ) {
        let player = &mut self.fullscreen_player;
        player.tab = (player.tab != Some(tab)).then_some(tab);
        player.last_tab = tab;
        self.load_playing_lyrics(true, cx);
        cx.notify();
    }

    pub(super) fn fullscreen_scene_opacity(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        let target = self.fullscreen_player.scene_epoch as f32;
        let progress = spring(
            "fullscreen-scene",
            target,
            SCENE_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        );
        0.25 + 0.75 * (progress - target + 1.).clamp(0., 1.)
    }

    pub(super) fn render_fullscreen_player(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Div, Option<Bounds<Pixels>>) {
        window.with_id("fullscreen-player", |window| {
            let theme = self.theme;
            let ambient = self.app_settings().appearance.ambient_backdrop;
            let panel_t = spring(
                "fullscreen-companion",
                if self.fullscreen_player.tab.is_some() {
                    1.
                } else {
                    0.
                },
                SCENE_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
                window,
                cx,
            )
            .clamp(0., 1.);
            let safe_area = window.insets().safe_area;
            let viewport = window.viewport_size();
            let layout = FullscreenLayout::new(
                viewport,
                window.rem_size(),
                &safe_area,
                panel_t,
                self.app_settings().lyrics.text_size,
                self.can_adjust_volume(),
            );
            let viewport_extension = if layout.portrait {
                px(0.)
            } else {
                layout.panel.top()
            };
            let companion_bounds = (panel_t > 0.01).then(|| {
                Bounds::new(
                    point(layout.panel.left(), layout.panel.top() - viewport_extension),
                    size(
                        layout.panel.size.width,
                        layout.panel.size.height + viewport_extension * 2.,
                    ),
                )
            });
            let artwork_size = layout.artwork.size.width;
            let motion = self
                .current_track()
                .filter(|_| layout.artwork_opacity > 0. || ambient)
                .and_then(|track| self.track_album_id(track))
                .and_then(|album| self.album_motion_source(album, cx))
                .map(|(provider, url)| {
                    let presented = window.use_keyed_state(
                        (
                            ElementId::from("fullscreen-presented-frame"),
                            SharedString::from(url),
                        ),
                        cx,
                        |_, _| None::<FullscreenCover>,
                    );
                    let viewport = MotionArtwork::in_viewport(
                        "fullscreen-motion".into(),
                        provider,
                        url.to_owned(),
                        MotionArtworkShape::Fullscreen(presented.clone()),
                        0.5,
                        window,
                        cx,
                    );
                    (viewport, presented.read(cx).clone())
                });
            // Render the foreground and atmosphere from the same presented frame.
            let live_frame = motion.as_ref().and_then(|(_, frame)| frame.as_ref());
            let travel = !theme.reduce_motion && !cx.reduce_motion();
            let (motion_cover, motion_opacity, still_opacity) =
                artwork_handoff("fullscreen", live_frame, travel, window, cx);
            let still = self.fullscreen_player.artwork.as_ref();
            let still_field = window.use_keyed_state("fullscreen-still-field", cx, |_, _| None);
            let still_field = still_field.update(cx, |field, _| {
                if let Some(cover) = still {
                    *field = Some(cover.backdrop.clone());
                } else if self.fullscreen_player.artwork_source.is_none() {
                    *field = None;
                }
                field.clone()
            });
            let motion_field = motion_cover.as_ref().map(|cover| cover.backdrop.clone());
            let companion_surface = ScrollEdgeSurface::Fullscreen(Rc::new(FullscreenEdgeColors {
                still: still_field.clone().filter(|_| ambient),
                motion: motion_field.clone().filter(|_| ambient),
                artwork: layout.artwork,
                motion_opacity,
                window_edge: 0.,
                theme,
            }));
            let backdrop = fade_detail(
                "fullscreen-field",
                still_field.filter(|_| ambient),
                PartialEq::eq,
                travel,
                window,
                cx,
                |field, _, _, _| {
                    div().size_full().children(
                        field
                            .as_ref()
                            .map(|field| backdrop_field(field, layout.artwork, theme)),
                    )
                },
            )
            .absolute()
            .inset_0();
            let artwork = fade_detail(
                "fullscreen-artwork",
                still.cloned(),
                |a, b| a.as_ref().map(|cover| &cover.image) == b.as_ref().map(|cover| &cover.image),
                travel,
                window,
                cx,
                |artwork, _, _, _| {
                    div().size(artwork_size).children(
                        artwork
                            .as_ref()
                            .map(|cover| fullscreen_cover(cover, artwork_size, layout.portrait)),
                    )
                },
            );
            let cover_bounds = || {
                div()
                    .absolute()
                    .top(layout.artwork.top())
                    .left(layout.artwork.left())
                    .size(artwork_size)
                    .opacity(layout.artwork_opacity)
            };

            let scene = div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .bg(theme.background)
                .child(backdrop)
                .when(ambient, |scene| {
                    scene.children(motion_field.map(|field| {
                        backdrop_field(&field, layout.artwork, theme)
                            .absolute()
                            .inset_0()
                            .opacity(motion_opacity)
                    }))
                })
                .child(
                    cover_bounds()
                        .child(artwork.opacity(still_opacity))
                        .children(motion_cover.map(|cover| {
                            fullscreen_cover(&cover, artwork_size, layout.portrait)
                                .absolute()
                                .top_0()
                                .left_0()
                                .opacity(motion_opacity)
                        })),
                )
                .children(motion.map(|(viewport, _)| viewport))
                .when(
                    !layout.portrait
                        && layout.artwork.right() > layout.track.left()
                        && layout.artwork.bottom() > layout.track.top(),
                    |scene| {
                        // Follow the animated overlap, including during a companion transition.
                        let width = layout.track.size.width;
                        let height = layout.controls.bottom() - layout.track.top();
                        let overlap = ((layout.artwork.right() - layout.track.left())
                            / (width * 0.2))
                            .min(
                                (layout.artwork.bottom() - layout.track.top())
                                    / layout.track.size.height,
                            )
                            .min(1.);
                        let color = theme.fullscreen_control_scrim();
                        let mask =
                            window.use_keyed_state("fullscreen-control-scrim", cx, |_, _| {
                                (color, control_scrim(color))
                            });
                        if mask.read(cx).0 != color {
                            mask.update(cx, |mask, _| *mask = (color, control_scrim(color)));
                        }
                        scene.child(
                            img(mask.read(cx).1.clone())
                                .absolute()
                                .left(layout.track.left() - width * 0.125)
                                .top(layout.track.top() - height * 0.5)
                                .w(width * 1.25)
                                .h(height * 2.)
                                .object_fit(ObjectFit::Fill)
                                .opacity(overlap * layout.artwork_opacity),
                        )
                    },
                )
                .child(
                    div()
                        .absolute()
                        .left(layout.track.left())
                        .top(layout.track.top())
                        .w(layout.track.size.width)
                        .h(layout.track.size.height)
                        .child(self.render_fullscreen_metadata(&layout, window, cx)),
                )
                .child(
                    div()
                        .absolute()
                        .left(layout.controls.left())
                        .top(layout.controls.top())
                        .w(layout.controls.size.width)
                        .child(self.render_fullscreen_controls(&layout, window, cx)),
                )
                .when_some(companion_bounds, |scene, bounds| {
                    let padding = if layout.compact {
                        (layout.panel.size.height * 0.055).min(px(30.))
                    } else {
                        (layout.panel.size.height * 0.12).min(px(108.))
                    };
                    scene.child(
                        div()
                            .absolute()
                            .left(bounds.left())
                            .top(bounds.top())
                            .h(bounds.size.height)
                            .w(bounds.size.width)
                            .overflow_hidden()
                            .opacity(panel_t.powi(2))
                            .child(render_companion_content(
                                self,
                                self.fullscreen_player.last_tab,
                                f32::from(layout.panel.size.width),
                                companion_surface,
                                Some(FullscreenCompanion {
                                    padding,
                                    text_scale: layout.text_scale,
                                    follow_anchor: layout.lyric_anchor,
                                    viewport_extension,
                                }),
                                window,
                                cx,
                            )),
                    )
                })
                .when(!layout.compact, |scene| {
                    scene.child(
                        self.render_fullscreen_tabs(FULLSCREEN_CHROME_BUTTON, cx)
                            .absolute()
                            .right(window.viewport_size().width - layout.controls.right())
                            .top(layout.tabs_top),
                    )
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_end()
                        .pr(rems(1.25))
                        .pt(FULLSCREEN_CHROME_INSET)
                        .when(layout.portrait, |exit| {
                            exit.pr(safe_area.right + rems(1.25).to_pixels(window.rem_size()))
                                .pt(safe_area.top
                                    + FULLSCREEN_CHROME_INSET.to_pixels(window.rem_size()))
                        })
                        .child(
                            LiquidGlass::new("fullscreen-exit-glass", GlassKind::Pill, theme)
                                .flex_none()
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(
                                    SpringIconButton::new(
                                        "exit-fullscreen-player",
                                        CortlandIcon::Minimize,
                                        f32::from(if layout.portrait {
                                            FULLSCREEN_PORTRAIT_TARGET
                                        } else {
                                            FULLSCREEN_CHROME_BUTTON
                                        }),
                                        19.,
                                        false,
                                        theme.text_primary,
                                        theme.accent_soft,
                                        theme.row_hover,
                                        cx.listener(|app, _, window, cx| {
                                            app.toggle_fullscreen_player(window, cx)
                                        }),
                                    )
                                    .tooltip("Exit Fullscreen Player", theme),
                                ),
                        ),
                )
                .children(self.render_playback_error(window, cx));
            (scene, companion_bounds)
        })
    }

    fn render_fullscreen_metadata(
        &self,
        layout: &FullscreenLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme.fullscreen_controls();
        let track = self.current_track();
        let rem = window.rem_size();
        let title_size = if layout.compact {
            FULLSCREEN_COMPACT_TITLE_SIZE
        } else {
            FULLSCREEN_TITLE_SIZE
        };
        let artist_size = if layout.compact {
            FULLSCREEN_COMPACT_ARTIST_SIZE
        } else {
            FULLSCREEN_ARTIST_SIZE
        };
        let text_scale = layout.text_scale
            * if layout.portrait {
                1. + 0.24 * layout.artwork_opacity
            } else {
                1.
            };
        let cover_size = FULLSCREEN_COMPACT_COVER_SIZE
            .to_pixels(rem)
            .min(layout.track.size.height);
        let thumbnail = fade_detail(
            "fullscreen-thumbnail",
            track
                .filter(|_| layout.artwork_in_track > 0.)
                .map(|_| self.playing_cover()),
            PartialEq::eq,
            !theme.reduce_motion && !cx.reduce_motion(),
            window,
            cx,
            |art, _, _, _| {
                div().children(
                    art.clone()
                        .map(|art| cover_image(art, cover_size, px(0.), &theme, false)),
                )
            },
        );
        let metadata = fade_detail(
            "fullscreen-track",
            track.map(|track| (track.title.clone(), track.artist.clone(), track.explicit)),
            PartialEq::eq,
            !theme.reduce_motion,
            window,
            cx,
            |track, active, _, _| {
                let (title, artist, explicit) = track.as_ref().map_or(
                    ("Nothing Playing", "Select a song", false),
                    |(title, artist, explicit)| (title.as_str(), artist.as_str(), *explicit),
                );
                div()
                    .flex()
                    .flex_col()
                    .min_w_0()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(EXPLICIT_BADGE_GAP)
                            .child(
                                div()
                                    .min_w_0()
                                    .when(layout.portrait, |title| {
                                        title.line_clamp(2).line_height(relative(1.1))
                                    })
                                    .when(!layout.portrait, |title| title.truncate())
                                    .text_size(title_size.to_pixels(rem) * text_scale)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title.to_owned()),
                            )
                            .when(explicit, |el| {
                                el.child(fading_explicit_badge(theme, active))
                            }),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(artist_size.to_pixels(rem) * text_scale)
                            .when(layout.portrait, |artist| artist.line_height(relative(1.1)))
                            .text_color(theme.text_secondary)
                            .child(artist.to_owned()),
                    )
            },
        );
        let menu = track.map(|track| {
            let target = MenuTarget::playing_song(&track.id);
            SpringIconButton::new(
                "fullscreen-track-menu",
                CortlandIcon::Ellipsis,
                28.,
                18.,
                false,
                theme.text_secondary,
                theme.accent_soft,
                theme.row_hover,
                cx.listener(move |app, event: &ClickEvent, window, cx| {
                    app.open_item_menu(target.clone(), event.position(), window, cx);
                }),
            )
            .tooltip("Song Actions", theme)
        });
        div()
            .size_full()
            .flex()
            .items_center()
            .gap_2()
            .when(layout.artwork_in_track > 0. && track.is_some(), |row| {
                row.child(
                    thumbnail
                        .flex_none()
                        .w(cover_size * layout.artwork_in_track)
                        .h(cover_size)
                        .overflow_hidden()
                        .opacity(layout.artwork_in_track),
                )
            })
            .child(metadata.flex_1().min_w_0())
            .children(favorite_button(self, theme.into(), true, window, cx))
            .children(menu)
    }

    fn render_fullscreen_controls(
        &self,
        layout: &FullscreenLayout,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme.fullscreen_controls();
        let playback = self.playback_state();
        let quality = fade_detail(
            "fullscreen-quality",
            playback
                .active_quality
                .and_then(AudioQualityBadge::for_quality),
            PartialEq::eq,
            !theme.reduce_motion && !cx.reduce_motion(),
            window,
            cx,
            |badge, _, _, _| {
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .children(badge.map(|badge| badge.wordmark(theme)))
            },
        );
        let timestamp = |seconds| div().child(format_duration(seconds));
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(layout.controls_gap)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(scrub_slider_with_target(
                        "fullscreen-scrub",
                        layout.scrub_height,
                        if layout.portrait { 5. } else { 3. },
                        Some(theme.scrubber_track),
                        window,
                        cx,
                    ))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_h(
                                AUDIO_QUALITY_LINE_HEIGHT.to_pixels(window.rem_size())
                                    * layout.text_scale,
                            )
                            .font(tabular_sans_font())
                            .text_size(
                                FULLSCREEN_TIME_SIZE.to_pixels(window.rem_size())
                                    * layout.text_scale,
                            )
                            .text_color(theme.text_secondary)
                            .child(timestamp(playback.position.as_secs()))
                            .child(timestamp(playback.duration.as_secs()))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .child(quality.w_full().h(AUDIO_QUALITY_LINE_HEIGHT)),
                            ),
                    ),
            )
            .child(
                transport_controls(self, &theme, layout.transport, window, cx).when(
                    layout.portrait,
                    |transport| {
                        transport
                            .w((layout.controls.size.width * 0.78)
                                .max(layout.transport.width(window.rem_size())))
                            .max_w_full()
                            .mx_auto()
                    },
                ),
            )
            .when(layout.portrait && self.can_adjust_volume(), |player| {
                player.child(volume_controls_with_target(
                    self,
                    &theme,
                    (layout.controls.size.width - FULLSCREEN_PORTRAIT_TARGET).max(px(0.)),
                    FULLSCREEN_PORTRAIT_TARGET,
                    layout.scrub_height,
                    cx,
                ))
            })
            .when(layout.portrait, |player| {
                let target = FULLSCREEN_PORTRAIT_TARGET;
                player.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(shuffle_button(self, &theme, target, 18., cx))
                        .child(self.fullscreen_tab_button(CompanionTab::Lyrics, target, cx))
                        .child(self.fullscreen_tab_button(CompanionTab::Queue, target, cx))
                        .child(repeat_button(self, &theme, target, 18., cx)),
                )
            })
            .when(layout.compact && !layout.portrait, |player| {
                let tabs_width =
                    FULLSCREEN_CHROME_BUTTON * 2. + rems(1.).to_pixels(window.rem_size());
                let volume_width =
                    (layout.controls.size.width - tabs_width - VOLUME_BUTTON_SIZE).max(px(0.));
                player.child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .when(self.can_adjust_volume(), |row| {
                            row.child(volume_controls(self, &theme, volume_width, cx))
                        })
                        .child(
                            self.render_fullscreen_tabs(FULLSCREEN_CHROME_BUTTON, cx)
                                .ml_auto(),
                        ),
                )
            })
            .when(!layout.compact && self.can_adjust_volume(), |el| {
                el.child(volume_controls(
                    self,
                    &theme,
                    (layout.controls.size.width - VOLUME_BUTTON_SIZE).max(px(0.)),
                    cx,
                ))
            })
    }

    fn render_fullscreen_tabs(&self, size: Pixels, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .flex_none()
            .gap_2()
            .child(self.fullscreen_tab_button(CompanionTab::Lyrics, size, cx))
            .child(self.fullscreen_tab_button(CompanionTab::Queue, size, cx))
    }

    fn fullscreen_tab_button(
        &self,
        tab: CompanionTab,
        size: Pixels,
        cx: &mut Context<Self>,
    ) -> SpringIconButton {
        let theme = self.theme;
        let active = self.fullscreen_player.tab == Some(tab);
        let (id, icon, label) = match tab {
            CompanionTab::Lyrics => (
                "fullscreen-lyrics",
                CortlandIcon::LyricsOutline,
                crate::labels::LYRICS.text(),
            ),
            CompanionTab::Queue => ("fullscreen-queue", CortlandIcon::QueueList, "Playing Next"),
        };
        let button = SpringIconButton::new(
            id,
            icon,
            f32::from(size),
            20.,
            active,
            if active {
                theme.accent_text
            } else {
                theme.text_secondary
            },
            theme.accent_soft,
            theme.row_hover,
            cx.listener(move |app, _, _, cx| app.toggle_companion(tab, cx)),
        )
        .tooltip(label, theme);
        if tab == CompanionTab::Lyrics {
            button.active_glyph(CortlandIcon::LyricsFilled, theme.accent_text)
        } else {
            button
        }
    }
}

#[cfg(test)]
mod tests {
    use super::FullscreenPlayer;

    #[test]
    fn closing_during_native_entry_reverses_once_fullscreen_is_observed() {
        let mut player = FullscreenPlayer::default();
        player.set_open(true);
        assert!(player.sync_native(false));
        player.set_open(false);
        assert!(!player.sync_native(false));
        assert!(player.sync_native(true));
        assert!(!player.sync_native(true));
        assert!(!player.sync_native(false));
    }

    #[test]
    fn closing_inside_an_existing_fullscreen_window_preserves_fullscreen() {
        let mut player = FullscreenPlayer::default();
        player.set_open(true);
        assert!(!player.sync_native(true));
        player.set_open(false);
        assert!(!player.sync_native(true));
    }

    #[test]
    fn leaving_fullscreen_via_the_window_restores_browsing() {
        let mut player = FullscreenPlayer::default();
        player.set_open(true);
        assert!(player.sync_native(false));
        assert!(!player.sync_native(true));
        assert!(!player.sync_native(false));
        assert!(!player.is_open());
    }
}
