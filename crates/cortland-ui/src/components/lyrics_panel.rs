use crate::{
    app::CortlandApp,
    components::glass::{cover_image, format_duration},
    theme::{CortlandTheme, display_font, tabular_sans_font},
};
use cortland_core::{LyricLine, Track};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

const LYRIC_SPRING: Spring = Spring::new(Duration::from_millis(340)).with_damping(0.80);
const PANEL_SPRING: Spring = Spring::new(Duration::from_millis(320)).with_damping(0.84);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionTab {
    Lyrics,
    Queue,
}

/// Unobstructed right-hand Lyrics / Queue companion floating directly over the
/// seamless blurred album-art canvas with spring open/close slide & lyric motion.
pub fn render_companion_panel(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let open_t = spring(
        "companion-panel-open",
        if app.companion_open() { 1.0_f32 } else { 0.0 },
        PANEL_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    if open_t < 0.01 {
        return div().w(px(0.)).h_full().overflow_hidden();
    }

    let theme = app.theme();
    let tab = app.companion_tab();
    let lyrics: Vec<LyricLine> = app.current_lyrics().to_vec();
    let active_lyric_idx = app.active_lyric_index();
    let queue_tracks: Vec<Track> = app.upcoming_queue();

    div()
        .w(px(344.0 * open_t))
        .h_full()
        .flex_none()
        .overflow_hidden()
        .opacity(open_t)
        .child(
            // Fixed 344px inner width so lyrics and queue never reflow or re-wrap
            // while the outer clip container springs open and closed.
            div()
                .w(px(344.))
                .h_full()
                .flex_none()
                .flex()
                .flex_col()
                .child(match tab {
                    CompanionTab::Lyrics => {
                        render_lyrics_body(lyrics, active_lyric_idx, &theme, window, cx)
                    }
                    CompanionTab::Queue => render_queue_body(queue_tracks, app, &theme, cx),
                }),
        )
}

fn render_lyrics_body(
    lyrics: Vec<LyricLine>,
    active_idx: Option<usize>,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    if lyrics.is_empty() {
        return div()
            .flex_1()
            .px_8()
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(22.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.lyrics_upcoming)
                    .child("No synced lyrics"),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.text_muted)
                    .child("Play a track with time-synced lyrics to follow along."),
            )
            .into_any_element();
    }

    let rendered_lines: Vec<Stateful<Div>> = lyrics
        .into_iter()
        .enumerate()
        .map(|(idx, line)| {
            let is_active = active_idx == Some(idx);
            let is_past = active_idx.is_some_and(|active| idx < active);
            let seek_to = line.start;

            let focus_t = spring(
                SharedString::from(format!("lyric-focus-{idx}")),
                if is_active { 1.0_f32 } else { 0.0 },
                LYRIC_SPRING,
                window,
                cx,
            )
            .clamp(0.0, 1.0);

            let base_alpha = if is_past {
                theme.lyrics_past.a
            } else {
                theme.lyrics_upcoming.a
            };
            let animated_alpha =
                (base_alpha + (theme.lyrics_active.a - base_alpha) * focus_t).clamp(0.18, 0.98);
            let color = theme.lyrics_active.alpha(animated_alpha);
            let hover_color = theme.lyrics_hover;

            // Keep font size, line height, and horizontal width constant across
            // active/inactive states so selecting a lyric never reflows or shifts
            // surrounding lines.
            div()
                .id(SharedString::from(format!("lyric-line-{idx}")))
                .font(display_font())
                .cursor_pointer()
                .text_size(px(27.))
                .line_height(relative(1.24))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .when(!is_active, |el| {
                    el.hover(move |s| s.text_color(hover_color))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.seek_to(seek_to, cx);
                }))
                .child(line.text)
        })
        .collect();

    div()
        .id("lyrics-scroll")
        .flex_1()
        .overflow_y_scroll()
        .pl_6()
        .pr_8()
        .pt(px(56.))
        .pb(px(120.))
        .flex()
        .flex_col()
        .gap(px(24.))
        .children(rendered_lines)
        .into_any_element()
}

fn render_queue_body(
    upcoming: Vec<Track>,
    app: &CortlandApp,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    let cover = app.cover_for(&app.active_collection().id);

    div()
        .id("queue-scroll")
        .flex_1()
        .overflow_y_scroll()
        .pl_5()
        .pr_6()
        .pt(px(56.))
        .pb(px(120.))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .px_2()
                .pb_3()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child("Playing Next"),
        )
        .children(upcoming.into_iter().map(|track| {
            let track_id = track.id.clone();
            let hover_bg = theme.row_hover;

            div()
                .id(SharedString::from(format!("queue-{}", track.id)))
                .flex()
                .items_center()
                .gap_3()
                .px_2()
                .py(px(7.))
                .rounded(px(10.))
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.play_track_by_id(&track_id, cx);
                }))
                .child(cover_image(cover.clone(), px(36.), px(6.), &theme, false))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(13.5))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .whitespace_nowrap()
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(theme.text_secondary)
                                .whitespace_nowrap()
                                .child(track.artist.clone()),
                        ),
                )
                .child(
                    div()
                        .font(tabular_sans_font())
                        .text_size(px(12.))
                        .text_color(theme.text_muted)
                        .child(format_duration(track.duration.as_secs())),
                )
        }))
        .into_any_element()
}
