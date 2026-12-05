use crate::{
    app::CortlandApp,
    components::{
        glass::{cover_image, glass_dock_shell, hairline_slider, icon},
        lyrics_panel::CompanionTab,
    },
    theme::{CortlandTheme, RADIUS_FULL},
};
use cortland_core::RepeatMode;
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

/// Compact Alcove / macOS 26 floating Liquid Glass Now Playing capsule.
pub fn render_now_playing_dock(
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let playback = app.playback_state();
    let track = app.current_track().cloned();
    let cover = app.playing_cover();

    let lyrics_open = app.companion_open() && app.companion_tab() == CompanionTab::Lyrics;
    let queue_open = app.companion_open() && app.companion_tab() == CompanionTab::Queue;

    let volume = playback.volume;
    let volume_icon = if volume == 0 {
        IconName::VolumeX
    } else if volume < 50 {
        IconName::Volume1
    } else {
        IconName::Volume2
    };
    let repeat_icon = match playback.repeat {
        RepeatMode::One => IconName::Repeat1,
        RepeatMode::Off | RepeatMode::All => IconName::Repeat,
    };

    div()
        .absolute()
        .left_6()
        .right_6()
        .bottom(px(18.))
        .flex()
        .justify_center()
        .child(
            glass_dock_shell(&theme)
                .w_full()
                .max_w(px(690.))
                .h(px(56.))
                .px_4()
                .flex()
                .items_center()
                .gap_3p5()
                // Left: Crisp minimal transport glyphs
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(dock_btn(
                            "dock-shuffle",
                            IconName::Shuffle,
                            px(13.5),
                            playback.shuffle,
                            &theme,
                            cx.listener(|this, _, _, cx| this.toggle_shuffle(cx)),
                        ))
                        .child(dock_btn(
                            "dock-prev",
                            IconName::SkipBack,
                            px(16.),
                            false,
                            &theme,
                            cx.listener(|this, _, _, cx| this.prev_track(cx)),
                        ))
                        .child(
                            div()
                                .id("dock-play-pause")
                                .size(px(32.))
                                .rounded(RADIUS_FULL)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.row_hover))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.toggle_play_pause(cx)
                                }))
                                .child(icon(
                                    if playback.is_playing {
                                        IconName::Pause
                                    } else {
                                        IconName::Play
                                    },
                                    px(18.),
                                    theme.text_primary,
                                )),
                        )
                        .child(dock_btn(
                            "dock-next",
                            IconName::SkipForward,
                            px(16.),
                            false,
                            &theme,
                            cx.listener(|this, _, _, cx| this.next_track(cx)),
                        ))
                        .child(dock_btn(
                            "dock-repeat",
                            repeat_icon,
                            px(13.5),
                            playback.repeat != RepeatMode::Off,
                            &theme,
                            cx.listener(|this, _, _, cx| this.cycle_repeat(cx)),
                        )),
                )
                // Center: Compact cover + track title/artist + continuous hairline scrub bar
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
                                        .flex()
                                        .items_baseline()
                                        .justify_between()
                                        .gap_2()
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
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
                                        ),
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
                // Right: Lyrics, Queue, Mute + continuous hairline volume slider
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(dock_btn(
                            "dock-lyrics",
                            IconName::MessageSquareQuote,
                            px(15.5),
                            lyrics_open,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_companion(CompanionTab::Lyrics, cx)
                            }),
                        ))
                        .child(dock_btn(
                            "dock-queue",
                            IconName::ListMusic,
                            px(15.5),
                            queue_open,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_companion(CompanionTab::Queue, cx)
                            }),
                        ))
                        .child(dock_btn(
                            "dock-mute",
                            volume_icon,
                            px(15.5),
                            false,
                            &theme,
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

fn dock_btn(
    id: impl Into<ElementId>,
    glyph: IconName,
    size: Pixels,
    active: bool,
    theme: &CortlandTheme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let fg = if active {
        theme.accent_text
    } else {
        theme.text_secondary
    };
    let hover_bg = theme.row_hover;
    let active_bg = theme.accent_soft;

    div()
        .id(id)
        .size(px(28.))
        .rounded(RADIUS_FULL)
        .flex()
        .items_center()
        .justify_center()
        .cursor_pointer()
        .when(active, |el| el.bg(active_bg))
        .hover(move |s| s.bg(hover_bg))
        .on_click(on_click)
        .child(icon(glyph, size, fg))
}
