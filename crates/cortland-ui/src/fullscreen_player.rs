use super::{AmbientGradient, BACKDROP_SPRING, CortlandApp};
use crate::{
    artwork::FullscreenCover,
    assets::CortlandIcon,
    components::{
        audio_quality_badge::AudioQualityBadge,
        explicit_badge::explicit_badge,
        fullscreen_backdrop::{FullscreenBackdrop, artwork_spill},
        glass::{SpringIconButton, format_duration},
        item_menu::MenuTarget,
        liquid_glass::{GlassKind, LiquidGlass},
        lyrics_panel::{CompanionTab, render_companion_content},
        motion_artwork::{FullscreenMotion, MotionArtwork, MotionArtworkShape},
        now_playing_dock::{
            TransportSize, fade_detail, favorite_button, scrub_slider, transport_controls,
            volume_controls,
        },
        scroll_edge_blur::ScrollEdgeSurface,
    },
    theme::{
        AUDIO_QUALITY_LINE_HEIGHT, FULLSCREEN_ARTIST_SIZE, FULLSCREEN_CHROME_BUTTON,
        FULLSCREEN_CHROME_INSET, FULLSCREEN_TIME_SIZE, FULLSCREEN_TITLE_SIZE,
        fullscreen_chrome_height, tabular_sans_font,
    },
};
use gpui_kit::{
    base::{Placement, Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

const SCENE_SPRING: Spring = Spring::new(Duration::from_millis(250)).with_damping(0.95);
const MOTION_ARTWORK_GRACE: Duration = Duration::from_millis(750);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum ArtworkReveal {
    #[default]
    Waiting,
    Still,
    Motion,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MotionAvailability {
    Pending,
    Unavailable,
    Ready,
}

impl ArtworkReveal {
    fn resolve(&mut self, motion: MotionAvailability, elapsed: bool) {
        use MotionAvailability::*;
        *self = match (*self, motion) {
            (Self::Waiting, Ready) => Self::Motion,
            (Self::Waiting | Self::Motion, Unavailable) => Self::Still,
            (Self::Waiting, Pending) if elapsed => Self::Still,
            (choice, _) => choice,
        };
    }
}

struct ArtworkRevealState {
    choice: ArtworkReveal,
    elapsed: bool,
    _deadline: Task<()>,
}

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

pub(super) fn is_shortcut(key: &Keystroke) -> bool {
    let modifiers = key.modifiers;
    key.key.eq_ignore_ascii_case("f")
        && modifiers.platform
        && modifiers.shift
        && !modifiers.control
        && !modifiers.alt
        && !modifiers.function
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
    ) -> Div {
        window.with_id("fullscreen-player", |window| {
            let theme = self.theme;
            let viewport = window.viewport_size();
            let stage_width = f32::from(viewport.width).min(1680.);
            let panel_width = stage_width * 0.49;
            let panel_t = spring(
                "fullscreen-companion",
                if self.fullscreen_player.tab.is_some() {
                    1.
                } else {
                    0.
                },
                SCENE_SPRING.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0., 1.);
            let left_width = px(stage_width - panel_width * panel_t);
            let artwork_size = (viewport.width * (0.51 + 0.15 * (1. - panel_t)))
                .min(viewport.height * (0.79 + 0.21 * (1. - panel_t)));
            let still_surface = FullscreenBackdrop(self.fullscreen_surface(window, cx));
            let track = self.current_track();
            let album = track.and_then(|track| self.track_album_id(track));
            let track_key = SharedString::from(track.map_or("", |track| track.id.as_str()));
            let reveal = window.with_id(
                (
                    "fullscreen-artwork-entry",
                    self.fullscreen_player.scene_epoch as usize,
                ),
                |window| {
                    window.use_keyed_state(track_key, cx, |_, cx| ArtworkRevealState {
                        choice: ArtworkReveal::Waiting,
                        elapsed: false,
                        _deadline: cx.spawn(async move |this, cx| {
                            cx.background_executor().timer(MOTION_ARTWORK_GRACE).await;
                            let _ = this.update(cx, |state: &mut ArtworkRevealState, cx| {
                                if state.choice == ArtworkReveal::Waiting {
                                    state.elapsed = true;
                                    cx.notify();
                                }
                            });
                        }),
                    })
                },
            );
            let motion_enabled = self.is_live() && !theme.reduce_motion && !cx.reduce_motion();
            let source = album.and_then(|album| self.album_motion_source(album, cx));
            let motion_pending = motion_enabled
                && track.is_some()
                && album.is_none_or(|album| self.album_presentation_pending(album));
            let motion = source
                .filter(|_| reveal.read(cx).choice != ArtworkReveal::Still)
                .map(|(provider, url)| {
                    let backdrop = window.use_keyed_state(
                        (
                            ElementId::from("fullscreen-motion-surface"),
                            SharedString::from(url),
                        ),
                        cx,
                        |_, _| FullscreenMotion::default(),
                    );
                    let artwork = MotionArtwork::in_viewport(
                        "fullscreen-motion".into(),
                        provider,
                        url.to_owned(),
                        MotionArtworkShape::Fullscreen(backdrop.clone()),
                        0.5,
                        window,
                        cx,
                    );
                    (artwork, backdrop)
                });
            let motion_backdrop = motion.as_ref().map(|(_, backdrop)| backdrop.read(cx));
            let motion_atmosphere =
                motion_backdrop.and_then(|backdrop| backdrop.atmosphere.clone());
            let availability = if motion_atmosphere.is_some() {
                MotionAvailability::Ready
            } else if motion_backdrop.is_some_and(|backdrop| !backdrop.failed) || motion_pending {
                MotionAvailability::Pending
            } else {
                MotionAvailability::Unavailable
            };
            // Lock the first visible source so a late clip cannot replace the fallback cover.
            let choice = reveal.update(cx, |state, _| {
                state.choice.resolve(availability, state.elapsed);
                state.choice
            });
            let motion_opacity = spring(
                "fullscreen-motion-reveal",
                f32::from(choice == ArtworkReveal::Motion && motion_atmosphere.is_some()),
                SCENE_SPRING,
                window,
                cx,
            )
            .clamp(0., 1.);
            let surface = motion_atmosphere
                .as_ref()
                .map_or(still_surface, |atmosphere| {
                    let target = theme.fullscreen_ambient(atmosphere.tones);
                    FullscreenBackdrop(std::array::from_fn(|i| {
                        still_surface.0[i].blend(target[i].alpha(motion_opacity))
                    }))
                });
            let companion_surface = ScrollEdgeSurface::Fullscreen(surface);
            let backdrop = canvas(
                |_, _, _| (),
                move |bounds, (), window, _| surface.paint(bounds, window),
            )
            .absolute()
            .inset_0();
            let spill_opacity = theme.fullscreen_spill_opacity();
            let still = self
                .fullscreen_player
                .artwork
                .as_ref()
                .filter(|_| choice == ArtworkReveal::Still);
            let still_spill = fade_detail(
                "fullscreen-still-spill",
                still.map(|cover| cover.atmosphere.spill.clone()),
                PartialEq::eq,
                !theme.reduce_motion,
                window,
                cx,
                |spill, _, _, _| {
                    div().size(artwork_size).children(
                        spill
                            .clone()
                            .map(|image| artwork_spill(image, artwork_size)),
                    )
                },
            );
            let controls_width = (left_width * 0.84).min(px(640.));
            let controls_bottom = (viewport.height * 0.07).clamp(px(24.), px(72.))
                + fullscreen_chrome_height(window.rem_size());
            let controls_gap = (viewport.height * 0.016).clamp(px(8.), px(18.));
            let artwork = fade_detail(
                "fullscreen-artwork",
                still.map(|cover| cover.image.clone()),
                PartialEq::eq,
                !theme.reduce_motion,
                window,
                cx,
                |artwork, _, _, _| {
                    div()
                        .size(artwork_size)
                        .when_some(artwork.clone(), |frame, image| {
                            frame
                                .child(img(image).size(artwork_size).object_fit(ObjectFit::Contain))
                        })
                },
            );

            div()
                .size_full()
                .relative()
                .flex()
                .flex_col()
                .child(backdrop)
                .when(spill_opacity > 0., |stage| {
                    stage
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .left_0()
                                .opacity(spill_opacity)
                                .child(still_spill),
                        )
                        .children(motion_atmosphere.map(|atmosphere| {
                            artwork_spill(atmosphere.spill, artwork_size)
                                .opacity(spill_opacity * motion_opacity)
                        }))
                })
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .size(artwork_size)
                        .child(artwork)
                        .children(motion.map(|(artwork, _)| artwork.opacity(motion_opacity))),
                )
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w(px(stage_width))
                        .mx_auto()
                        .flex()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .items_center()
                                .justify_end()
                                .pb(controls_bottom)
                                .child(self.render_fullscreen_controls(
                                    controls_width,
                                    controls_gap,
                                    window,
                                    cx,
                                )),
                        )
                        .when(panel_t > 0.01, |stage| {
                            stage.child(
                                div()
                                    .flex_none()
                                    .w(px(panel_width * panel_t))
                                    .overflow_hidden()
                                    .opacity(panel_t)
                                    .child(render_companion_content(
                                        self,
                                        self.fullscreen_player.last_tab,
                                        panel_width,
                                        companion_surface,
                                        true,
                                        window,
                                        cx,
                                    )),
                            )
                        }),
                )
                .child(
                    div().absolute().left_0().right_0().bottom_0().child(
                        div()
                            .flex()
                            .justify_end()
                            .gap_2()
                            .w(px(stage_width))
                            .mx_auto()
                            .pr(px(stage_width * 0.10))
                            .pb(FULLSCREEN_CHROME_INSET)
                            .child(self.fullscreen_tab_button(CompanionTab::Lyrics, cx))
                            .child(self.fullscreen_tab_button(CompanionTab::Queue, cx)),
                    ),
                )
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left_0()
                        .right_0()
                        .flex()
                        .justify_end()
                        .px_5()
                        .pt(FULLSCREEN_CHROME_INSET)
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
                                        f32::from(FULLSCREEN_CHROME_BUTTON),
                                        19.,
                                        false,
                                        theme.text_primary,
                                        theme.accent_soft,
                                        theme.row_hover,
                                        cx.listener(|app, _, window, cx| {
                                            app.toggle_fullscreen_player(window, cx)
                                        }),
                                    )
                                    .tooltip(
                                        "Exit Fullscreen Player",
                                        theme,
                                        Placement::Bottom,
                                    ),
                                ),
                        ),
                )
                .children(self.render_playback_error(window, cx))
        })
    }

    fn fullscreen_surface(&self, window: &mut Window, cx: &mut Context<Self>) -> [Hsla; 2] {
        let neutral = [self.theme.background; 2];
        let target = self
            .fullscreen_player
            .artwork
            .as_ref()
            .map(|cover| self.theme.fullscreen_ambient(cover.atmosphere.tones));
        let ambient = window.use_keyed_state("fullscreen-ambient", cx, |_, _| {
            AmbientGradient::new(target.unwrap_or(neutral))
        });
        ambient.update(cx, |ambient, cx| {
            // Keep the previous tint visible while the next artwork is loading.
            if let Some(target) = target {
                ambient.retarget(target);
            } else if self.fullscreen_player.artwork_source.is_none() {
                ambient.retarget(neutral);
            }
            let progress = spring(
                "fullscreen-ambient-motion",
                ambient.epoch as f32,
                BACKDROP_SPRING.with_travel(!self.theme.reduce_motion),
                window,
                cx,
            );
            ambient.sample(progress)
        })
    }

    fn render_fullscreen_controls(
        &self,
        width: Pixels,
        gap: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let playback = self.playback_state();
        let track = self.current_track();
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
                            .gap_1()
                            .child(
                                div()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(FULLSCREEN_TITLE_SIZE)
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(title.to_owned()),
                            )
                            .when(explicit && active, |el| el.child(explicit_badge(theme))),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_size(FULLSCREEN_ARTIST_SIZE)
                            .text_color(theme.text_secondary)
                            .child(artist.to_owned()),
                    )
            },
        );
        let menu = track.map(|track| {
            let target = MenuTarget::song(&track.id);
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
            .tooltip("Song Actions", theme, Placement::Top)
        });
        let timestamp = |seconds| div().child(format_duration(seconds));
        div()
            .w(width)
            .flex()
            .flex_col()
            .gap(gap)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .pt_2()
                    .child(metadata.flex_1().min_w_0())
                    .children(favorite_button(self, theme, true, window, cx))
                    .children(menu),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(scrub_slider("fullscreen-scrub", px(16.), window, cx))
                    .child(
                        div()
                            .relative()
                            .flex()
                            .items_center()
                            .justify_between()
                            .min_h(AUDIO_QUALITY_LINE_HEIGHT)
                            .font(tabular_sans_font())
                            .text_size(FULLSCREEN_TIME_SIZE)
                            .text_color(theme.text_muted)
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
            .child(transport_controls(
                self,
                &theme,
                TransportSize::Expanded,
                window,
                cx,
            ))
            .when(self.can_adjust_volume(), |el| {
                el.child(volume_controls(self, &theme, width - px(28.), cx))
            })
    }

    fn fullscreen_tab_button(&self, tab: CompanionTab, cx: &mut Context<Self>) -> SpringIconButton {
        let theme = self.theme;
        let active = self.fullscreen_player.tab == Some(tab);
        let (id, icon, label) = match tab {
            CompanionTab::Lyrics => ("fullscreen-lyrics", CortlandIcon::LyricsOutline, "Lyrics"),
            CompanionTab::Queue => ("fullscreen-queue", CortlandIcon::QueueList, "Playing Next"),
        };
        let button = SpringIconButton::new(
            id,
            icon,
            f32::from(FULLSCREEN_CHROME_BUTTON),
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
        .tooltip(label, theme, Placement::Top);
        if tab == CompanionTab::Lyrics {
            button.active_glyph(CortlandIcon::LyricsFilled, theme.accent_text)
        } else {
            button
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{ArtworkReveal, FullscreenPlayer, MotionAvailability};

    #[test]
    fn artwork_waits_for_motion_before_revealing() {
        let mut reveal = ArtworkReveal::default();
        reveal.resolve(MotionAvailability::Pending, false);
        assert_eq!(reveal, ArtworkReveal::Waiting);
        reveal.resolve(MotionAvailability::Ready, false);
        assert_eq!(reveal, ArtworkReveal::Motion);
    }

    #[test]
    fn fallback_stays_visible_when_motion_arrives_late() {
        for (motion, elapsed) in [
            (MotionAvailability::Pending, true),
            (MotionAvailability::Unavailable, false),
        ] {
            let mut reveal = ArtworkReveal::default();
            reveal.resolve(motion, elapsed);
            assert_eq!(reveal, ArtworkReveal::Still);
            reveal.resolve(MotionAvailability::Ready, true);
            assert_eq!(reveal, ArtworkReveal::Still);
        }
    }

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
