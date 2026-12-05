use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{SpringIconButton, cover_image, hairline_slider},
        liquid_glass::{GlassKind, LiquidGlass},
        lyrics_panel::CompanionTab,
    },
};
use cortland_core::RepeatMode;
use gpui_kit::*;

/// Floating Liquid Glass Now Playing capsule with elastic cursor-pull gel
/// deformation, cursor-tracking Fresnel light-bending, sculpted Apple-style
/// media glyphs, spring press physics, and continuous hairline sliders.
pub fn render_now_playing_dock(
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let playback = app.playback_state();
    let track = app.current_track().cloned();
    let cover = app.playing_cover();

    let lyrics_open = app.companion_open() && app.companion_tab() == CompanionTab::Lyrics;
    let queue_open = app.companion_open() && app.companion_tab() == CompanionTab::Queue;

    let volume = playback.volume;
    let volume_icon = if volume == 0 {
        CortlandIcon::VolumeMute
    } else if volume < 50 {
        CortlandIcon::VolumeLow
    } else {
        CortlandIcon::VolumeHigh
    };
    let repeat_icon = match playback.repeat {
        RepeatMode::One => CortlandIcon::RepeatOne,
        RepeatMode::Off | RepeatMode::All => CortlandIcon::Repeat,
    };

    div()
        .absolute()
        .left_6()
        .right_6()
        .bottom(px(18.))
        .flex()
        .justify_center()
        .child(
            LiquidGlass::new("now-playing-dock", GlassKind::Dock, theme)
                .glass_size(680.0, 56.0)
                .backdrop(backdrop, backdrop_id)
                .max_w_full()
                .px_4()
                .flex()
                .items_center()
                .gap_3p5()
                // Left: Sculpted filled transport controls with spring bounce
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(SpringIconButton::new(
                            "dock-shuffle",
                            CortlandIcon::Shuffle,
                            28.0,
                            13.5,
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
                            28.0,
                            15.5,
                            false,
                            theme.text_primary.alpha(0.9),
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.prev_track(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "dock-play-pause",
                            if playback.is_playing {
                                CortlandIcon::Pause
                            } else {
                                CortlandIcon::Play
                            },
                            32.0,
                            18.5,
                            false,
                            theme.text_primary,
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_play_pause(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "dock-next",
                            CortlandIcon::SkipForward,
                            28.0,
                            15.5,
                            false,
                            theme.text_primary.alpha(0.9),
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.next_track(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "dock-repeat",
                            repeat_icon,
                            28.0,
                            13.5,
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
                // Center: Compact cover + track metadata + continuous draggable hairline scrub bar
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(cover_image(cover, px(36.), px(7.), &theme, false))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .justify_center()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .overflow_hidden()
                                        .whitespace_nowrap()
                                        .text_size(px(13.))
                                        .line_height(relative(1.15))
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
                                        .text_size(px(11.5))
                                        .line_height(relative(1.15))
                                        .text_color(theme.text_secondary)
                                        .child(track.as_ref().map_or_else(
                                            || "Select a song".into(),
                                            |t| format!("{} — {}", t.artist, t.album),
                                        )),
                                )
                                .child(hairline_slider(
                                    app.scrub_slider(),
                                    theme.scrubber_fill,
                                    theme.scrubber_track,
                                    theme.text_primary,
                                    px(2.5),
                                    px(10.),
                                    cx,
                                )),
                        ),
                )
                // Right: Lyrics, Queue, Volume mute + continuous draggable hairline volume slider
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
                        .child(SpringIconButton::new(
                            "dock-mute",
                            volume_icon,
                            28.0,
                            15.5,
                            false,
                            theme.text_secondary,
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_mute(cx)),
                        ))
                        .child(div().w(px(62.)).pr_1().child(hairline_slider(
                            app.volume_slider(),
                            theme.text_primary.alpha(0.86),
                            theme.scrubber_track,
                            theme.text_primary,
                            px(3.),
                            px(16.),
                            cx,
                        ))),
                ),
        )
}
