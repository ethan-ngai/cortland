use crate::{
    app::CortlandApp,
    components::{
        glass::{artwork_tile, format_duration, glass_dock_container, icon, specular_rim},
        lyrics_panel::CompanionTab,
    },
    theme::{CortlandTheme, RADIUS_FULL, metadata_font},
};
use cortland_core::RepeatMode;
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};
use std::time::Duration;

const SCRUB_STEPS: usize = 24;
const VOLUME_STEPS: usize = 8;

pub fn render_now_playing_dock(
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let playback = app.playback_state();
    let track = app.current_track().cloned();
    let palette = app.playing_palette();
    let total_secs = track.as_ref().map_or(0, |t| t.duration.as_secs()).max(1);
    let pos_secs = playback.position.as_secs().min(total_secs);
    let progress_ratio = (pos_secs as f32 / total_secs as f32).clamp(0.0, 1.0);
    let filled_steps = ((progress_ratio * SCRUB_STEPS as f32).round() as usize).min(SCRUB_STEPS);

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
        .bottom_4()
        .flex()
        .justify_center()
        .child(
            glass_dock_container(&theme)
                .w_full()
                .max_w(px(860.))
                .px_4()
                .py_2p5()
                .flex()
                .items_center()
                .gap_4()
                // Left: Track identity + artwork thumbnail
                .child(
                    div()
                        .w(px(230.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(artwork_tile(palette, px(42.), px(10.), &theme))
                        .child(
                            div()
                                .flex_1()
                                .overflow_hidden()
                                .flex()
                                .flex_col()
                                .gap_0p5()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text_primary)
                                        .whitespace_nowrap()
                                        .child(
                                            track
                                                .as_ref()
                                                .map_or_else(|| "Nothing Playing".into(), |t| t.title.clone()),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .text_xs()
                                                .text_color(theme.text_secondary)
                                                .whitespace_nowrap()
                                                .child(track.as_ref().map_or_else(
                                                    || "Cortland".into(),
                                                    |t| format!("{} — {}", t.artist, t.album),
                                                )),
                                        ),
                                ),
                        ),
                )
                // Center: Transport buttons + interactive scrub bar
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap_1p5()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap_3()
                                .child(transport_btn(
                                    "dock-shuffle",
                                    IconName::Shuffle,
                                    px(14.),
                                    playback.shuffle,
                                    &theme,
                                    cx.listener(|this, _, _, cx| this.toggle_shuffle(cx)),
                                ))
                                .child(transport_btn(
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
                                        .size(px(34.))
                                        .rounded(RADIUS_FULL)
                                        .bg(theme.primary_button_bg)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .shadow(vec![specular_rim(
                                            theme.glass_specular.alpha(0.5),
                                        )])
                                        .hover(|s| s.opacity(0.92))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_play_pause(cx)
                                        }))
                                        .child(icon(
                                            if playback.is_playing {
                                                IconName::Pause
                                            } else {
                                                IconName::Play
                                            },
                                            px(15.),
                                            theme.primary_button_fg,
                                        )),
                                )
                                .child(transport_btn(
                                    "dock-next",
                                    IconName::SkipForward,
                                    px(16.),
                                    false,
                                    &theme,
                                    cx.listener(|this, _, _, cx| this.next_track(cx)),
                                ))
                                .child(transport_btn(
                                    "dock-repeat",
                                    repeat_icon,
                                    px(14.),
                                    playback.repeat != RepeatMode::Off,
                                    &theme,
                                    cx.listener(|this, _, _, cx| this.cycle_repeat(cx)),
                                )),
                        )
                        // Interactive segmented scrub bar
                        .child(
                            div()
                                .w_full()
                                .max_w(px(360.))
                                .flex()
                                .items_center()
                                .gap_2()
                                .child(
                                    div()
                                        .w(px(34.))
                                        .font(metadata_font())
                                        .text_size(rems(0.68))
                                        .text_color(theme.text_muted)
                                        .child(format_duration(pos_secs)),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .h(px(14.))
                                        .flex()
                                        .items_center()
                                        .children((0..SCRUB_STEPS).map(|step| {
                                            let is_filled = step < filled_steps;
                                            let target_secs = ((step + 1) as u64 * total_secs)
                                                / SCRUB_STEPS as u64;
                                            let fill_color = if is_filled {
                                                theme.scrubber_fill
                                            } else {
                                                theme.scrubber_track
                                            };
                                            let hover_color = theme.accent_text;

                                            div()
                                                .id(SharedString::from(format!("scrub-{step}")))
                                                .flex_1()
                                                .h_full()
                                                .flex()
                                                .items_center()
                                                .cursor_pointer()
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.seek_to(
                                                        Duration::from_secs(target_secs),
                                                        cx,
                                                    );
                                                }))
                                                .child(
                                                    div()
                                                        .w_full()
                                                        .h(px(4.))
                                                        .bg(fill_color)
                                                        .when(step == 0, |el| {
                                                            el.rounded_l(RADIUS_FULL)
                                                        })
                                                        .when(step + 1 == SCRUB_STEPS, |el| {
                                                            el.rounded_r(RADIUS_FULL)
                                                        })
                                                        .hover(move |s| s.h(px(6.)).bg(hover_color)),
                                                )
                                        })),
                                )
                                .child(
                                    div()
                                        .w(px(34.))
                                        .flex()
                                        .justify_end()
                                        .font(metadata_font())
                                        .text_size(rems(0.68))
                                        .text_color(theme.text_muted)
                                        .child(format_duration(total_secs)),
                                ),
                        ),
                )
                // Right: Lyrics, Queue, and Volume controls
                .child(
                    div()
                        .w(px(210.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .justify_end()
                        .gap_2()
                        .child(transport_btn(
                            "dock-lyrics",
                            IconName::MessageSquareQuote,
                            px(16.),
                            lyrics_open,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_companion(CompanionTab::Lyrics, cx)
                            }),
                        ))
                        .child(transport_btn(
                            "dock-queue",
                            IconName::ListMusic,
                            px(16.),
                            queue_open,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.toggle_companion(CompanionTab::Queue, cx)
                            }),
                        ))
                        .child(transport_btn(
                            "dock-mute",
                            volume_icon,
                            px(16.),
                            false,
                            &theme,
                            cx.listener(|this, _, _, cx| this.toggle_mute(cx)),
                        ))
                        .child(
                            div()
                                .w(px(72.))
                                .h(px(14.))
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .children((0..VOLUME_STEPS).map(|step| {
                                    let level = (((step + 1) * 100) / VOLUME_STEPS) as u8;
                                    let is_filled = volume >= level.saturating_sub(6);
                                    let bar_color = if is_filled && volume > 0 {
                                        theme.text_primary
                                    } else {
                                        theme.scrubber_track
                                    };
                                    let hover_color = theme.accent;

                                    div()
                                        .id(SharedString::from(format!("vol-{step}")))
                                        .flex_1()
                                        .h_full()
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.set_volume(level, cx);
                                        }))
                                        .child(
                                            div()
                                                .w_full()
                                                .h(px(4.))
                                                .rounded(RADIUS_FULL)
                                                .bg(bar_color)
                                                .hover(move |s| s.h(px(6.)).bg(hover_color)),
                                        )
                                })),
                        ),
                ),
        )
}

fn transport_btn(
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
