use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{
            HairlineSlider, PlayPauseButton, SpringIconButton, VolumeIconButton, cover_image,
            format_duration,
        },
        liquid_glass::{GlassKind, LiquidGlass},
        lyrics_panel::CompanionTab,
    },
    theme::{ViewportMetrics, tabular_sans_font},
};
use cortland_core::RepeatMode;
use gpui_kit::*;

/// Floating Liquid Glass squircle Now Playing bar with faithful SDF + Snell
/// refraction, calibrated interactive spring motion, sculpted media glyphs,
/// and spring-expanding continuous hairline sliders.
pub fn render_now_playing_dock(
    app: &CortlandApp,
    window: &Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let playback = app.playback_state();
    let track = app.current_track().cloned();
    let cover = app.playing_cover();

    let metrics = ViewportMetrics::from_window(window, app.companion_open());
    // Quantize dock width to 24px steps so resizing stays snappy with cached Liquid Glass lenses
    // and the dock never overflows the center stage even at 960px with the companion panel open.
    let raw_dock_w = (metrics.stage_w - 28.0).clamp(420.0, 700.0);
    let dock_w = ((raw_dock_w / 24.0).floor() * 24.0).clamp(420.0, 700.0);
    let compact = dock_w < 580.0;
    let skip_btn = if compact { 30.0 } else { 34.0 };
    let skip_icon = if compact { 17.5 } else { 19.5 };
    let play_btn = if compact { 36.0 } else { 40.0 };
    let play_icon = if compact { 21.5 } else { 24.0 };
    let util_btn = if compact { 26.0 } else { 30.0 };
    let vol_w = if compact { 44.0 } else { 64.0 };

    let lyrics_open = app.companion_open() && app.companion_tab() == CompanionTab::Lyrics;
    let queue_open = app.companion_open() && app.companion_tab() == CompanionTab::Queue;

    let volume = playback.volume;
    let repeat_icon = match playback.repeat {
        RepeatMode::One => CortlandIcon::RepeatOne,
        RepeatMode::Off | RepeatMode::All => CortlandIcon::Repeat,
    };

    div()
        .absolute()
        .left_3()
        .right_3()
        .bottom(px(18.))
        .flex()
        .justify_center()
        .child(
            LiquidGlass::new("now-playing-dock", GlassKind::Dock, theme)
                .glass_size(dock_w, 68.0)
                .squircle(px(20.))
                .backdrop(backdrop, backdrop_id)
                .max_w_full()
                .px(px(if compact { 12.0 } else { 16.0 }))
                .flex()
                .items_center()
                .gap(px(if compact { 8.0 } else { 14.0 }))
                // Left: Sculpted filled transport controls with spring bounce
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(if compact { 1.0 } else { 4.0 }))
                        .child(SpringIconButton::new(
                            "dock-shuffle",
                            CortlandIcon::Shuffle,
                            util_btn,
                            14.0,
                            playback.shuffle,
                            if playback.shuffle {
                                theme.accent_text
                            } else {
                                theme.text_secondary
                            },
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_shuffle(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "dock-prev",
                            CortlandIcon::SkipBack,
                            skip_btn,
                            skip_icon,
                            false,
                            theme.text_primary.alpha(0.92),
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.prev_track(cx)),
                        ))
                        .child(PlayPauseButton::new(
                            "dock-play-pause",
                            playback.is_playing,
                            play_btn,
                            play_icon,
                            theme.text_primary,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_play_pause(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "dock-next",
                            CortlandIcon::SkipForward,
                            skip_btn,
                            skip_icon,
                            false,
                            theme.text_primary.alpha(0.92),
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.next_track(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "dock-repeat",
                            repeat_icon,
                            util_btn,
                            14.0,
                            playback.repeat != RepeatMode::Off,
                            if playback.repeat != RepeatMode::Off {
                                theme.accent_text
                            } else {
                                theme.text_secondary
                            },
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.cycle_repeat(cx)),
                        )),
                )
                // Center: Squircle cover + song/artist row above compact bottom scrub bar with timestamps
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .h_full()
                        .pt(px(8.))
                        .pb(px(4.))
                        .flex()
                        .flex_col()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_2p5()
                                .child(cover_image(cover, px(40.), px(8.), &theme, false))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap(px(1.5))
                                        .child(
                                            div()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(px(14.5))
                                                .line_height(px(18.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme.text_primary)
                                                .child(track.as_ref().map_or_else(
                                                    || "Nothing Playing".into(),
                                                    |t| t.title.clone(),
                                                )),
                                        )
                                        .child(
                                            div()
                                                .overflow_hidden()
                                                .whitespace_nowrap()
                                                .text_size(px(12.5))
                                                .line_height(px(15.5))
                                                .text_color(theme.text_secondary)
                                                .child(track.as_ref().map_or_else(
                                                    || "Select a song".into(),
                                                    |t| t.artist.clone(),
                                                )),
                                        ),
                                ),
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
                                        .text_color(theme.text_muted)
                                        .child(format_duration(playback.position.as_secs())),
                                )
                                .child(div().flex_1().min_w_0().child(HairlineSlider::new(
                                    "dock-scrub-slider",
                                    app.scrub_slider(),
                                    theme.scrubber_fill,
                                    theme.scrubber_track,
                                    theme.text_primary,
                                    3.0,
                                    px(10.),
                                )))
                                .child(
                                    div()
                                        .flex_none()
                                        .font(tabular_sans_font())
                                        .text_size(px(9.))
                                        .line_height(px(10.))
                                        .text_color(theme.text_muted)
                                        .child(format_duration(playback.duration.as_secs())),
                                ),
                        ),
                )
                // Right: Lyrics, Queue, Mute + spring-expanding continuous volume slider
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(SpringIconButton::new(
                            "dock-lyrics",
                            if lyrics_open {
                                CortlandIcon::LyricsFilled
                            } else {
                                CortlandIcon::LyricsOutline
                            },
                            28.0,
                            15.5,
                            lyrics_open,
                            if lyrics_open {
                                theme.accent_text
                            } else {
                                theme.text_secondary
                            },
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_companion(CompanionTab::Lyrics, cx)
                            }),
                        ))
                        .child(SpringIconButton::new(
                            "dock-queue",
                            CortlandIcon::QueueList,
                            28.0,
                            15.5,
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
                        .child(VolumeIconButton::new(
                            "dock-mute",
                            volume,
                            28.0,
                            15.5,
                            theme.text_secondary,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_mute(cx)),
                        ))
                        .child(div().w(px(vol_w)).pr_1().child(HairlineSlider::new(
                            "dock-volume-slider",
                            app.volume_slider(),
                            theme.text_primary.alpha(0.86),
                            theme.scrubber_track,
                            theme.text_primary,
                            4.0,
                            px(16.),
                        ))),
                ),
        )
}
