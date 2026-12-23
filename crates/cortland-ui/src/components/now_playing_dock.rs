use crate::{
    app::{
        CortlandApp,
        song_drag::{SongDropTarget, drop_highlight, song_drop_zone},
    },
    assets::{CORTLAND_GLASS_RIBBON, CortlandIcon},
    components::{
        artist_credit_line::ArtistCreditLine,
        audio_quality_badge::AudioQualityBadge,
        destination_link::{DestinationLinkAction, destination_link, track_album_link},
        explicit_badge::fading_explicit_badge,
        favorite_glyph::{FavoriteGlyphAppearance, favorite_glyph},
        glass::{
            HairlineSlider, PlayPauseButton, SpringButtonGlyph, SpringIconButton, VolumeIconButton,
            cover_image, format_duration, icon, icon_wh,
        },
        item_menu::MenuTarget,
        liquid_glass::{GlassKind, LiquidGlass},
        loading_indicator::loading_indicator,
        lyrics_panel::CompanionTab,
        tooltip::{TooltipHint, hover_with_tooltip},
    },
    theme::{
        CortlandTheme, DOCK_ARTIST_LINE_HEIGHT, DOCK_ARTIST_SIZE, DOCK_COVER_RADIUS,
        DOCK_COVER_SIZE, DOCK_EXPAND_HIT_HEIGHT, DOCK_EXPAND_TOP_INSET, DOCK_HEIGHT,
        DOCK_PLAY_ICON_SIZE, DOCK_RIGHT_ICON_SIZE, DOCK_SKIP_ICON_SIZE, DOCK_SKIP_TRAVEL,
        DOCK_TITLE_LINE_HEIGHT, DOCK_TITLE_SIZE, EXPLICIT_BADGE_GAP, RADIUS_FULL,
        tabular_sans_font,
    },
};
use cortland_core::{AudioQuality, PcmRate, QueuePlacement, RepeatMode, Track};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const TRACK_DETAILS_SPRING: Spring = Spring::new(Duration::from_millis(240));
const DOCK_LINK_SPRING: Spring = Spring::new(Duration::from_millis(160));

struct DetailFade<T> {
    layers: Vec<(u64, T)>,
    next_layer_id: u64,
}

fn render_track_details(
    app: &CortlandApp,
    track: &Track,
    theme: &CortlandTheme,
    dock_hovered: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Stateful<Div> {
    let title = SharedString::from(track.title.as_str());
    let artist = ArtistCreditLine::for_track(app, track);
    let artist_app = cx.weak_entity();
    let album_link = track_album_link(app, track, cx);
    let title_link = app.can_open_playing_context(track).then(|| {
        let action = cx.listener(|app, _, _, cx| app.open_playing_context(cx));
        (
            Rc::new(action) as DestinationLinkAction,
            format!("Show {} in its collection", track.title),
        )
    });
    let travel = !theme.reduce_motion && !cx.reduce_motion();
    let favorite = favorite_button(
        app,
        FavoriteGlyphAppearance {
            theme: *theme,
            idle_outline: theme.text_secondary,
        },
        dock_hovered,
        window,
        cx,
    );

    window.with_id("dock-track-details", |window| {
        let cover = fade_detail(
            "cover",
            app.playing_cover(),
            PartialEq::eq,
            travel,
            window,
            cx,
            |image, _, _, _| {
                cover_image(
                    image.clone(),
                    DOCK_COVER_SIZE,
                    DOCK_COVER_RADIUS,
                    theme,
                    false,
                )
            },
        )
        .size(DOCK_COVER_SIZE)
        .flex_none();
        let title = fade_detail(
            "title",
            (title, track.explicit),
            PartialEq::eq,
            travel,
            window,
            cx,
            |(title, explicit), active, _, _| {
                div()
                    .flex()
                    .items_center()
                    .gap(EXPLICIT_BADGE_GAP)
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(DOCK_TITLE_SIZE)
                            .line_height(DOCK_TITLE_LINE_HEIGHT)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary)
                            .child(title.clone()),
                    )
                    .when(*explicit, |row| {
                        row.child(fading_explicit_badge(*theme, active))
                    })
            },
        )
        .h(DOCK_TITLE_LINE_HEIGHT);
        let artist = fade_detail(
            "artist",
            artist,
            PartialEq::eq,
            travel,
            window,
            cx,
            |artist, active, window, cx| {
                artist
                    .render(
                        "dock-artist-name",
                        active.then_some(&artist_app),
                        &[],
                        theme,
                        window,
                        cx,
                    )
                    .text_size(DOCK_ARTIST_SIZE)
                    .line_height(DOCK_ARTIST_LINE_HEIGHT)
                    .text_color(theme.dock_metadata)
            },
        )
        .min_w_0()
        .max_w_full()
        .h(DOCK_ARTIST_LINE_HEIGHT);

        let cover = destination_link("dock-album-cover", cover, album_link, theme, window, cx);
        let title = destination_link("dock-track-title", title, title_link, theme, window, cx);

        div()
            .id("dock-track")
            .map(|row| MenuTarget::playing_song(&track.id).bind(row, cx.weak_entity()))
            .h(DOCK_COVER_SIZE)
            .flex_none()
            .flex()
            .items_end()
            .gap_2()
            .child(div().flex_none().child(cover))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .items_start()
                    .child(
                        div()
                            .max_w_full()
                            .flex()
                            .items_center()
                            .gap_0p5()
                            .child(title)
                            .children(favorite),
                    )
                    .child(artist),
            )
    })
}

pub(crate) fn favorite_button(
    app: &CortlandApp,
    appearance: FavoriteGlyphAppearance,
    reveal: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Option<Div> {
    let theme = appearance.theme;
    let track = app.current_track();
    let travel = !theme.reduce_motion && !cx.reduce_motion();
    let favorite = track.is_some_and(|track| app.is_track_favorited(&track.id));
    let show_favorite = track.is_some() && (reveal || favorite);
    let favorite_alpha = spring(
        "dock-favorite-reveal",
        if show_favorite { 1.0_f32 } else { 0.0 },
        DOCK_LINK_SPRING.with_travel(travel),
        window,
        cx,
    )
    .clamp(0., 1.);
    track.map(|track| {
        let id = track.id.clone();
        div().flex_none().opacity(favorite_alpha).child(
            SpringIconButton::new(
                "dock-favorite",
                SpringButtonGlyph::Custom(Box::new(move |size, hovered, window, cx| {
                    favorite_glyph(
                        "dock-favorite-glyph",
                        favorite,
                        hovered,
                        size,
                        appearance,
                        window,
                        cx,
                    )
                })),
                22.,
                14.,
                favorite,
                theme.text_secondary,
                theme.row_hover.alpha(0.0),
                theme.row_hover.alpha(0.0),
                cx.listener(move |this, _, _, cx| this.toggle_favorite_track(&id, cx)),
            )
            .accessibility_label(if favorite {
                crate::labels::REMOVE_FAVORITE.text()
            } else {
                crate::labels::ADD_FAVORITE.text()
            })
            .disabled(!show_favorite || !app.can_favorite_track(&track.id)),
        )
    })
}

pub(crate) fn fade_detail<T: Clone + 'static>(
    channel: &'static str,
    value: T,
    matches: impl Fn(&T, &T) -> bool,
    travel: bool,
    window: &mut Window,
    cx: &mut App,
    render: impl Fn(&T, bool, &mut Window, &mut App) -> Div,
) -> Div {
    let state = window.use_keyed_state(channel, cx, |_, _| DetailFade {
        layers: vec![(0, value.clone())],
        next_layer_id: 1,
    });

    state.update(cx, |fade, cx| {
        let active_layer = fade
            .layers
            .iter()
            .find(|(_, detail)| matches(detail, &value));
        let (active_id, prime_enter) = match active_layer {
            Some((id, _)) => (*id, false),
            None => {
                let id = fade.next_layer_id;
                fade.next_layer_id += 1;
                fade.layers.push((id, value));
                (id, travel)
            }
        };

        // The first sample seeds the incoming spring before it moves toward full opacity.
        if prime_enter {
            window.request_animation_frame();
        }
        let mut layers = Vec::new();
        fade.layers.retain(|(id, detail)| {
            let active = *id == active_id;
            let target = if active && !prime_enter { 1.0_f32 } else { 0.0 };
            let opacity = spring(
                (*id, channel),
                target,
                TRACK_DETAILS_SPRING.with_travel(travel),
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            // Keep the active detail in flow so each link fits its current content.
            if active {
                layers.push(render(detail, active, window, cx).opacity(opacity));
            } else if opacity > 0.0 {
                layers.push(
                    render(detail, active, window, cx)
                        .absolute()
                        .left_0()
                        .top_0()
                        .max_w_full()
                        .opacity(opacity),
                );
            }
            active || opacity > 0.0
        });

        div().relative().children(layers)
    })
}

fn render_quality_badge(
    quality: Option<AudioQuality>,
    pcm_rate: Option<PcmRate>,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let badge = quality.and_then(AudioQualityBadge::for_quality);
    let content = fade_detail(
        "dock-quality-format",
        badge,
        PartialEq::eq,
        !theme.reduce_motion && !cx.reduce_motion(),
        window,
        cx,
        |badge, _, _, _| {
            div().children(
                badge.map(|badge| icon_wh(badge.glyph(), px(16.), px(11.), theme.text_secondary)),
            )
        },
    )
    .w(px(16.))
    .h(px(11.));
    let label = badge.map(AudioQualityBadge::label);
    let detail = label.map(|label| -> SharedString {
        match pcm_rate {
            Some(rate) if rate.source_hz != rate.output_hz => format!(
                "{label} source · PCM {} → {} kHz",
                f64::from(rate.source_hz) / 1000.0,
                f64::from(rate.output_hz) / 1000.0,
            )
            .into(),
            Some(rate) => {
                format!("{label} · {} kHz PCM", f64::from(rate.output_hz) / 1000.0).into()
            }
            None => label.into(),
        }
    });
    let hovered = window.use_keyed_state("dock-quality-hover", cx, |_, _| false);
    let is_hovered = *hovered.read(cx);
    let trigger = div()
        .id(label.unwrap_or("dock-quality"))
        .w_full()
        .h(rems(1.5))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .when_some(detail.clone(), |this, label| {
            this.role(Role::Image).aria_label(label)
        })
        .child(content);
    hover_with_tooltip(
        trigger,
        detail.map(|label| TooltipHint::new(label, theme)),
        is_hovered,
        move |entered, _, cx| hovered.update(cx, |hovered, _| *hovered = *entered),
    )
}

/// Floating Liquid Glass Now Playing dock with SDF + Snell
/// refraction, calibrated interactive spring motion, sculpted media glyphs,
/// and spring-expanding continuous hairline sliders.
pub fn render_now_playing_dock(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    render_now_playing_dock_with_bounds(app, window.viewport_size().width, window, cx).0
}

pub(crate) fn render_now_playing_dock_with_bounds(
    app: &CortlandApp,
    stage_right: Pixels,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> (Div, Bounds<Pixels>) {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let playback = app.playback_state();
    let dock_hover = window.use_keyed_state("dock-hover", cx, |_, _| false);
    let dock_hovered = *dock_hover.read(cx);
    let track = app.current_track();
    let track_opacity = spring(
        "dock-track-presence",
        if track.is_some() { 1.0_f32 } else { 0.0 },
        TRACK_DETAILS_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
        window,
        cx,
    )
    .clamp(0., 1.);

    let metrics = app.viewport_metrics(window);
    // Quantize dock width to 24px steps so resizing stays snappy with cached Liquid Glass lenses
    // and the dock never overflows the center stage even at 960px with the companion panel open.
    let raw_dock_w = (metrics.stage_w - 28.0).clamp(420.0, 700.0);
    let dock_w = ((raw_dock_w / 24.0).floor() * 24.0).clamp(420.0, 700.0);
    let dock_height = DOCK_HEIGHT;
    let dock_bottom = px(18.);
    let stage_left = px(metrics.sidebar_w);
    let stage_width = stage_right - stage_left;
    let side_inset = rems(0.75);
    let visible_width =
        px(dock_w).min((stage_width - 2. * side_inset.to_pixels(window.rem_size())).max(px(0.)));
    let bounds = Bounds::new(
        point(
            stage_left + (stage_width - visible_width) / 2.,
            window.viewport_size().height - dock_bottom - dock_height,
        ),
        size(visible_width, dock_height),
    );
    let compact = dock_w < 580.0;
    let track_gap = if compact { 0.625 } else { 1.0 };
    let utility_gap = if compact { 0.1875 } else { 0.4375 };
    let quality_slot_width = 1.125;
    let expand_top = DOCK_EXPAND_TOP_INSET.to_pixels(window.rem_size());
    let expand_height = DOCK_EXPAND_HIT_HEIGHT.to_pixels(window.rem_size());

    let track_content = track.map(|track| {
        div()
            .relative()
            .h_full()
            .pt(expand_top + expand_height)
            .pb(px(4.))
            .flex()
            .flex_col()
            .justify_between()
            .opacity(track_opacity)
            .child(
                div().pr(rems(track_gap + quality_slot_width)).child(
                    render_track_details(app, track, &theme, dock_hovered, window, cx),
                ),
            )
            // Match the utility controls' centerline while the scrub row uses the full width.
            .child(
                div()
                    .absolute()
                    .top_0()
                    .bottom_0()
                    .right_0()
                    .w(rems(quality_slot_width))
                    .flex()
                    .items_center()
                    .child(render_quality_badge(
                        playback.active_quality,
                        playback.pcm_rate,
                        theme,
                        window,
                        cx,
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .child(
                        div()
                            .flex_none()
                            .font(tabular_sans_font())
                            .text_size(px(9.))
                            .line_height(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.dock_metadata)
                            .child(format_duration(playback.position.as_secs())),
                    )
                    .child(div().flex_1().min_w_0().child(scrub_slider(
                        "dock-scrub",
                        px(10.),
                        window,
                        cx,
                    )))
                    .child(
                        div()
                            .flex_none()
                            .font(tabular_sans_font())
                            .text_size(px(9.))
                            .line_height(px(10.))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.dock_metadata)
                            .child(format_duration(playback.duration.as_secs())),
                    ),
            )
    });
    let expand_button = SpringIconButton::new(
        "dock-fullscreen",
        SpringButtonGlyph::Custom(Box::new(move |size, hovered, window, cx| {
            let opacity = spring(
                "dock-fullscreen-reveal",
                f32::from(dock_hovered || hovered),
                DOCK_LINK_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
                window,
                cx,
            )
            .clamp(0., 1.);
            div().child(icon(
                CortlandIcon::ChevronUp,
                size,
                theme.text_secondary.opacity(opacity),
            ))
        })),
        expand_height.into(),
        13.,
        false,
        theme.text_secondary,
        theme.row_hover.alpha(0.),
        theme.row_hover.alpha(0.),
        cx.listener(|app, _, window, cx| app.toggle_fullscreen_player(window, cx)),
    )
    .width(44.)
    .tooltip(crate::labels::OPEN_FULLSCREEN.text(), theme);
    let vol_w = if compact { 36.0 } else { 52.0 };
    let lyrics_open = app.companion_open() && app.companion_tab() == CompanionTab::Lyrics;
    let queue_open = app.companion_open() && app.companion_tab() == CompanionTab::Queue;
    let play_next = SongDropTarget::Queue(QueuePlacement::Next);
    let play_later = SongDropTarget::Queue(QueuePlacement::Append);
    let next_highlight = drop_highlight(app, "dock-drop", &play_next, RADIUS_FULL, window, cx);
    let later_highlight =
        drop_highlight(app, "dock-queue-drop", &play_later, RADIUS_FULL, window, cx);

    let dock = div()
        .absolute()
        .left(side_inset)
        .right(side_inset)
        .bottom(dock_bottom)
        .flex()
        .justify_center()
        .child(
            LiquidGlass::new("now-playing-dock", GlassKind::Dock, theme)
                .with_readable_body()
                .with_individual_icon_hover()
                .on_hover(move |entered, _, cx| {
                    dock_hover.update(cx, |hover, cx| {
                        if *hover != *entered {
                            *hover = *entered;
                            cx.notify();
                        }
                    });
                })
                .glass_size(dock_w, dock_height.into())
                .backdrop(backdrop, backdrop_id)
                .max_w_full()
                .px(rems(if compact { 0.5 } else { 0.625 }))
                .flex()
                .items_center()
                .gap(rems(utility_gap))
                .child(
                    song_drop_zone(div(), play_next, cx.weak_entity())
                        .absolute()
                        .inset_0()
                        .children(next_highlight),
                )
                // Left: Sculpted filled transport controls with spring bounce
                .child(transport_controls(app, &theme, if compact { TransportSize::Compact } else { TransportSize::Dock }, window, cx).flex_none().mr(rems(track_gap - utility_gap)))
                .child(div().flex_1().min_w_0().h_full().children(track_content))
                // Right: Lyrics, Queue, Mute + spring-expanding continuous volume slider
                .child(
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap(rems(utility_gap))
                        .child(
                            SpringIconButton::new(
                                "dock-lyrics",
                                CortlandIcon::LyricsOutline,
                                28.0,
                                DOCK_RIGHT_ICON_SIZE,
                                lyrics_open,
                                theme.text_secondary,
                                theme.accent_soft,
                                theme.row_hover,
                                cx.listener(|this, _, _, cx| {
                                    this.toggle_companion(CompanionTab::Lyrics, cx)
                                }),
                            )
                            .active_glyph(CortlandIcon::LyricsFilled, theme.accent_text),
                        )
                        .child(
                            song_drop_zone(div(), play_later, cx.weak_entity())
                                .relative()
                                .child(SpringIconButton::new(
                            "dock-queue",
                            CortlandIcon::QueueList,
                            28.0,
                            DOCK_RIGHT_ICON_SIZE,
                            queue_open,
                            if queue_open {
                                theme.accent_text
                            } else {
                                theme.text_secondary
                            },
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_companion(CompanionTab::Queue, cx)
                            }),
                        ))
                                .children(later_highlight),
                        )
                        .when(app.can_adjust_volume(), |controls| {
                            controls.child(volume_controls(app, &theme, px(vol_w), cx))
                        })
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .when(track_opacity < 1., |overlay| {
                            overlay.child(
                                img(CORTLAND_GLASS_RIBBON)
                                    .size(DOCK_COVER_SIZE)
                                    .opacity(1. - track_opacity),
                            )
                        })
                        .child(
                            div()
                                .absolute()
                                .top(expand_top)
                                .left_0()
                                .right_0()
                                .flex()
                                .justify_center()
                                .child(expand_button),
                        ),
                ),
        );
    (dock, bounds)
}

#[derive(Clone, Copy)]
pub(crate) enum TransportSize {
    Compact,
    Dock,
    Fullscreen(f32),
    Portrait(f32),
}

impl TransportSize {
    fn metrics(self) -> [f32; 6] {
        let dock = [
            31.,
            DOCK_SKIP_ICON_SIZE,
            36.,
            DOCK_PLAY_ICON_SIZE,
            22.,
            0.25,
        ];
        match self {
            Self::Compact => [
                27.,
                DOCK_SKIP_ICON_SIZE - 2.,
                33.,
                DOCK_PLAY_ICON_SIZE - 2.5,
                20.,
                0.1875,
            ],
            Self::Dock => dock,
            Self::Fullscreen(expansion) => {
                let expanded = [54., 37., 68., 50., 34., 0.25];
                std::array::from_fn(|i| dock[i] + (expanded[i] - dock[i]) * expansion)
            }
            Self::Portrait(expansion) => [
                44. + 16. * expansion,
                26. + 12. * expansion,
                54. + 20. * expansion,
                34. + 15. * expansion,
                0.,
                0.25,
            ],
        }
    }

    pub(crate) fn width(self, rem: Pixels) -> Pixels {
        let [skip, _, play, _, utility, gap] = self.metrics();
        let gaps = if matches!(self, Self::Portrait(_)) {
            2.
        } else {
            4.
        };
        px(2. * skip + play + 2. * utility) + rem * (gaps * gap)
    }

    pub(crate) fn height(self) -> Pixels {
        px(self.metrics()[2])
    }
}

pub(crate) fn transport_controls(
    app: &CortlandApp,
    theme: &CortlandTheme,
    size: TransportSize,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let playback = app.playback_state();
    let [skip_btn, skip_icon, play_btn, play_icon, util_btn, gap] = size.metrics();
    let [back_steps, forward_steps] = app.transport_slide_steps();

    let pending = app.live_play_is_pending();
    let pending_t = spring(
        "dock-playback-pending",
        if pending { 1.0_f32 } else { 0.0 },
        Spring::new(Duration::from_millis(150)).with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    div()
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(gap))
        .when(!matches!(size, TransportSize::Portrait(_)), |row| {
            row.child(shuffle_button(app, theme, px(util_btn), 14., cx))
        })
        .child(
            SpringIconButton::new(
                "dock-prev",
                CortlandIcon::SkipBack,
                skip_btn,
                skip_icon,
                false,
                theme.text_primary.alpha(0.92),
                theme.accent_soft,
                theme.row_hover,
                cx.listener(|this, _, _, cx| this.prev_track(cx)),
            )
            .slide_on_step(-DOCK_SKIP_TRAVEL, back_steps)
            .accessibility_label(crate::labels::PREVIOUS_TRACK.text()),
        )
        .child(
            div()
                .relative()
                .size(px(play_btn))
                .flex_none()
                .child(div().opacity(1. - pending_t).child(PlayPauseButton::new(
                    "dock-play-pause",
                    playback.is_playing,
                    play_btn,
                    play_icon,
                    theme.text_primary,
                    theme.row_hover,
                    cx.listener(|this, _, _, cx| this.toggle_play_pause(cx)),
                )))
                .when(pending_t > 0.01, |button| {
                    button.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .items_center()
                            .justify_center()
                            .opacity(pending_t)
                            .child(loading_indicator(theme, theme.text_primary)),
                    )
                }),
        )
        .child(
            SpringIconButton::new(
                "dock-next",
                CortlandIcon::SkipForward,
                skip_btn,
                skip_icon,
                false,
                theme.text_primary.alpha(0.92),
                theme.accent_soft,
                theme.row_hover,
                cx.listener(|this, _, _, cx| this.next_track(cx)),
            )
            .slide_on_step(DOCK_SKIP_TRAVEL, forward_steps)
            .accessibility_label(crate::labels::NEXT_TRACK.text()),
        )
        .when(!matches!(size, TransportSize::Portrait(_)), |row| {
            row.child(repeat_button(app, theme, px(util_btn), 14., cx))
        })
}

pub(crate) fn shuffle_button(
    app: &CortlandApp,
    theme: &CortlandTheme,
    size: Pixels,
    glyph: f32,
    cx: &mut Context<CortlandApp>,
) -> SpringIconButton {
    let active = app.playback_state().shuffle;
    SpringIconButton::new(
        "dock-shuffle",
        CortlandIcon::Shuffle,
        f32::from(size),
        glyph,
        active,
        if active {
            theme.accent_text
        } else {
            theme.text_secondary
        },
        theme.accent_soft,
        theme.row_hover,
        cx.listener(|this, _, _, cx| this.toggle_shuffle(cx)),
    )
    .accessibility_label(crate::labels::SHUFFLE.text())
}

pub(crate) fn repeat_button(
    app: &CortlandApp,
    theme: &CortlandTheme,
    size: Pixels,
    glyph: f32,
    cx: &mut Context<CortlandApp>,
) -> SpringIconButton {
    let repeat = app.playback_state().repeat;
    let (icon, label) = match repeat {
        RepeatMode::One => (CortlandIcon::RepeatOne, crate::labels::REPEAT_ONE.text()),
        RepeatMode::All => (CortlandIcon::Repeat, crate::labels::REPEAT_ALL.text()),
        RepeatMode::Off => (CortlandIcon::Repeat, crate::labels::REPEAT_OFF.text()),
    };
    let active = repeat != RepeatMode::Off;
    SpringIconButton::new(
        "dock-repeat",
        icon,
        f32::from(size),
        glyph,
        active,
        if active {
            theme.accent_text
        } else {
            theme.text_secondary
        },
        theme.accent_soft,
        theme.row_hover,
        cx.listener(|this, _, _, cx| this.cycle_repeat(cx)),
    )
    .accessibility_label(label)
}

pub(crate) fn scrub_slider(
    id: &'static str,
    height: Pixels,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    scrub_slider_with_target(id, height, 3., None, window, cx)
}

pub(crate) fn scrub_slider_with_target(
    id: &'static str,
    height: Pixels,
    track_height: f32,
    track_color: Option<Hsla>,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let app = cx.weak_entity();
    let style = ScrubberStyle {
        height,
        track_height,
        track_color,
    };
    let state = window.use_keyed_state(id, cx, |_, cx| {
        // Keep frame-rate updates in the slider view while playback samples refresh the app.
        let style = Rc::new(Cell::new(style));
        let scrubber = cx.new(|_| PlaybackScrubber {
            app,
            style: style.clone(),
            interpolation: None,
            next_step: None,
            follow: None,
        });
        (style, scrubber)
    });
    // Reading the scrubber itself here would redraw the player with each of its steps.
    let (current, scrubber) = state.read(cx).clone();
    if current.replace(style) != style {
        scrubber.update(cx, |_, cx| cx.notify());
    }
    scrubber.cached(StyleRefinement::default().w_full().h(height))
}

#[derive(Clone, Copy, PartialEq)]
struct ScrubberStyle {
    height: Pixels,
    track_height: f32,
    track_color: Option<Hsla>,
}

struct PlaybackScrubber {
    app: WeakEntity<CortlandApp>,
    style: Rc<Cell<ScrubberStyle>>,
    interpolation: Option<ScrubInterpolation>,
    next_step: Option<Task<()>>,
    follow: Option<[Subscription; 2]>,
}

pub(crate) struct ScrubSample {
    pub ratio: f32,
    pub sampled_at: Instant,
    pub interval: Duration,
    pub epoch: u64,
}

struct ScrubInterpolation {
    sample: ScrubSample,
    start: Instant,
    from: f32,
    duration: Duration,
}

impl ScrubInterpolation {
    fn new(sample: ScrubSample, now: Instant) -> Self {
        Self {
            from: sample.ratio,
            sample,
            start: now,
            duration: Duration::ZERO,
        }
    }

    fn retarget(&mut self, sample: ScrubSample, now: Instant) {
        if self.sample.epoch != sample.epoch || sample.ratio < self.sample.ratio {
            *self = Self::new(sample, now);
        } else if sample.ratio > self.sample.ratio {
            // Start at the visible position if a new sample arrives mid-segment.
            self.from = self.position(now);
            self.start = now;
            self.duration = sample
                .sampled_at
                .saturating_duration_since(self.sample.sampled_at)
                .min(sample.interval);
            self.sample = sample;
        }
    }

    fn position(&self, now: Instant) -> f32 {
        let elapsed = now.saturating_duration_since(self.start);
        if elapsed >= self.duration {
            return self.sample.ratio;
        }
        let t = (elapsed.as_secs_f64() / self.duration.as_secs_f64()) as f32;
        self.from + (self.sample.ratio - self.from) * t
    }

    /// When the playhead will next look different, unless it has arrived.
    /// Paint antialiases its edge, but steps this small cannot be told apart.
    fn next_step(&self, now: Instant, device_width: f32) -> Option<Duration> {
        const STEP: f32 = 1. / 8.;
        let left = self
            .duration
            .checked_sub(now.saturating_duration_since(self.start))
            .filter(|left| !left.is_zero())?;
        let travel = (self.sample.ratio - self.from).abs() * device_width;
        Some(if travel > STEP {
            left.min(self.duration.mul_f32(STEP / travel))
        } else {
            left
        })
    }
}

impl PlaybackScrubber {
    fn sync_slider(&self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(app) = self.app.upgrade()
            && let Some((slider, ratio)) = app.read(cx).scrub_slider_update(cx)
        {
            slider.update(cx, |state, cx| state.set_value(ratio, window, cx));
        }
    }

    /// A long song moves the playhead a few pixels each second, so most display
    /// frames would repeat the previous one.
    fn schedule_step(&mut self, width: Pixels, window: &mut Window, cx: &mut Context<Self>) {
        const DISPLAY_FRAME: Duration = Duration::from_millis(9);
        let device_width = f32::from(width) * window.scale_factor();
        self.next_step = None;
        let Some(wait) = self
            .interpolation
            .as_ref()
            .and_then(|scrub| scrub.next_step(Instant::now(), device_width))
        else {
            return;
        };
        if wait <= DISPLAY_FRAME {
            window.request_animation_frame();
        } else {
            self.next_step = Some(cx.spawn(async move |this, cx| {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |_, cx| cx.notify());
            }));
        }
    }
}

impl Render for PlaybackScrubber {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div();
        };
        let app_state = app.read(cx);
        // Redraw for position samples that leave the rest of the player alone.
        let progress = app_state.playback_progress().clone();
        progress.read(cx);
        // Moving the slider's value while drawing would cost a second draw.
        self.follow.get_or_insert_with(|| {
            [
                cx.observe_in(&progress, window, |this, _, window, cx| {
                    this.sync_slider(window, cx);
                }),
                cx.observe_in(&app, window, |this, _, window, cx| {
                    this.sync_slider(window, cx);
                }),
            ]
        });
        self.sync_slider(window, cx);
        let app_state = app.read(cx);
        let theme = app_state.theme();
        let sample = (!theme.reduce_motion && !cx.reduce_motion())
            .then(|| app_state.scrub_sample())
            .flatten();
        let linear_progress = if let Some(sample) = sample {
            let now = Instant::now();
            let interpolation = match &mut self.interpolation {
                Some(interpolation) => {
                    interpolation.retarget(sample, now);
                    interpolation
                }
                None => self
                    .interpolation
                    .insert(ScrubInterpolation::new(sample, now)),
            };
            Some(interpolation.position(now))
        } else {
            self.interpolation = None;
            None
        };
        let style = self.style.get();
        div().size_full().child(
            HairlineSlider::new(
                "playback-scrub-slider",
                app_state.scrub_slider(),
                theme.scrubber_fill,
                style.track_color.unwrap_or(theme.scrubber_track),
                theme.text_primary,
                style.track_height,
                style.height,
            )
            .linear_progress(linear_progress)
            .on_moving({
                let scrubber = cx.weak_entity();
                move |width, window, cx| {
                    let _ = scrubber.update(cx, |scrubber, cx| {
                        scrubber.schedule_step(width, window, cx);
                    });
                }
            })
            .accessibility_label(crate::labels::POSITION.text())
            .scroll_epoch(app_state.scrub_epoch())
            .on_scroll_change(window.listener_for(&app, |app, ratio, _, cx| {
                app.scroll_seek(*ratio, cx);
            })),
        )
    }
}

pub(crate) const VOLUME_BUTTON_SIZE: Pixels = px(28.);

pub(crate) fn volume_controls(
    app: &CortlandApp,
    theme: &CortlandTheme,
    slider_width: Pixels,
    cx: &mut Context<CortlandApp>,
) -> Div {
    volume_controls_with_target(app, theme, slider_width, VOLUME_BUTTON_SIZE, px(16.), cx)
}

pub(crate) fn volume_controls_with_target(
    app: &CortlandApp,
    theme: &CortlandTheme,
    slider_width: Pixels,
    target: Pixels,
    slider_height: Pixels,
    cx: &mut Context<CortlandApp>,
) -> Div {
    div()
        .flex()
        .items_center()
        .child(VolumeIconButton::new(
            "playback-mute",
            app.playback_state().volume,
            f32::from(target),
            DOCK_RIGHT_ICON_SIZE,
            theme.text_secondary,
            theme.row_hover,
            cx.listener(|app, _, _, cx| app.toggle_mute(cx)),
        ))
        .child(
            div().w(slider_width).pr_1().child(
                HairlineSlider::new(
                    "playback-volume-slider",
                    app.volume_slider(),
                    theme.text_primary.alpha(0.86),
                    theme.scrubber_track,
                    theme.text_primary,
                    4.,
                    slider_height,
                )
                .accessibility_label(crate::labels::VOLUME.text()),
            ),
        )
}

#[cfg(test)]
mod scrub_interpolation_tests {
    use super::{ScrubInterpolation, ScrubSample};
    use std::time::{Duration, Instant};

    #[test]
    fn interpolates_at_constant_speed_and_retargets_without_jumping() {
        let start = Instant::now();
        let interval = Duration::from_millis(100);
        let sample = |ratio, elapsed, epoch| ScrubSample {
            ratio,
            sampled_at: start + Duration::from_millis(elapsed),
            interval,
            epoch,
        };
        let at = |elapsed| start + Duration::from_millis(elapsed);
        let mut scrub = ScrubInterpolation::new(sample(0.125, 0, 1), at(0));

        scrub.retarget(sample(0.25, 100, 1), at(100));
        assert_eq!(scrub.position(at(125)), 0.15625);
        assert_eq!(scrub.position(at(150)), 0.1875);
        // One eighth of a pixel along a track that moves two in 100 ms.
        let wait = |scrub: &ScrubInterpolation, elapsed| scrub.next_step(at(elapsed), 16.);
        assert_eq!(wait(&scrub, 125), Some(Duration::from_micros(6250)));
        assert_eq!(wait(&scrub, 197), Some(Duration::from_millis(3)));
        assert_eq!(wait(&scrub, 200), None);

        scrub.retarget(sample(0.3125, 150, 1), at(150));
        assert_eq!(scrub.position(at(150)), 0.1875);
        assert_eq!(scrub.position(at(175)), 0.25);
        assert!(wait(&scrub, 175).is_some());
        assert_eq!(scrub.position(at(300)), 0.3125);
        assert_eq!(wait(&scrub, 300), None);

        scrub.retarget(sample(0.75, 310, 2), at(310));
        assert_eq!(scrub.position(at(310)), 0.75);
        assert_eq!(wait(&scrub, 310), None);
    }
}
