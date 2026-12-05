use crate::{
    app::CortlandApp,
    components::glass::{artwork_tile, format_duration, icon, specular_rim},
    theme::{CortlandTheme, RADIUS_FULL, metadata_font},
};
use cortland_core::{LyricLine, Track};
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionTab {
    Lyrics,
    Queue,
}

pub fn render_companion_panel(
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let tab = app.companion_tab();
    let playing_track = app.current_track().cloned();
    let playing_palette = app.playing_palette();
    let lyrics: Vec<LyricLine> = app.current_lyrics().to_vec();
    let active_lyric_idx = app.active_lyric_index();
    let queue_tracks: Vec<Track> = app.upcoming_queue();

    div()
        .w(px(348.))
        .h_full()
        .flex_none()
        .flex()
        .flex_col()
        .bg(theme.lyrics_surface)
        .border_l_1()
        .border_color(theme.sidebar_border)
        .shadow(vec![specular_rim(theme.glass_specular.alpha(0.3))])
        // Header segmented Liquid Glass pill switcher
        .child(
            div()
                .pt(px(20.))
                .px_5()
                .pb_4()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .p_1()
                        .rounded(RADIUS_FULL)
                        .bg(theme.glass_pill)
                        .border_1()
                        .border_color(theme.glass_border)
                        .shadow(vec![specular_rim(theme.glass_specular.alpha(0.5))])
                        .child(segment_button(
                            "tab-lyrics",
                            "Lyrics",
                            IconName::MessageSquareQuote,
                            tab == CompanionTab::Lyrics,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.set_companion_tab(CompanionTab::Lyrics, cx)
                            }),
                        ))
                        .child(segment_button(
                            "tab-queue",
                            "Up Next",
                            IconName::ListMusic,
                            tab == CompanionTab::Queue,
                            &theme,
                            cx.listener(|this, _, _, cx| {
                                this.set_companion_tab(CompanionTab::Queue, cx)
                            }),
                        )),
                )
                .child(
                    div()
                        .id("close-companion")
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(RADIUS_FULL)
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.glass_pill_hover))
                        .on_click(cx.listener(|this, _, _, cx| this.close_companion(cx)))
                        .child(icon(IconName::X, px(14.), theme.text_muted)),
                ),
        )
        // Track identity mini-strip
        .when_some(playing_track.as_ref(), |parent, track| {
            parent.child(
                div()
                    .px_5()
                    .pb_4()
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(artwork_tile(playing_palette, px(36.), px(9.), &theme))
                    .child(
                        div()
                            .flex_1()
                            .overflow_hidden()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_sm()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(theme.text_primary)
                                    .whitespace_nowrap()
                                    .child(track.title.clone()),
                            )
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.accent_text)
                                    .whitespace_nowrap()
                                    .child(format!("{} — {}", track.artist, track.album)),
                            ),
                    ),
            )
        })
        // Body: Synced Lyrics or Up Next Queue
        .child(match tab {
            CompanionTab::Lyrics => render_lyrics_body(lyrics, active_lyric_idx, &theme, cx),
            CompanionTab::Queue => render_queue_body(queue_tracks, playing_palette, &theme, cx),
        })
}

fn render_lyrics_body(
    lyrics: Vec<LyricLine>,
    active_idx: Option<usize>,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    if lyrics.is_empty() {
        return div()
            .flex_1()
            .px_6()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap_3()
            .child(
                div()
                    .size(px(44.))
                    .rounded(RADIUS_FULL)
                    .bg(theme.glass_pill)
                    .border_1()
                    .border_color(theme.glass_border)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        IconName::MessageSquareQuote,
                        px(20.),
                        theme.accent_text,
                    )),
            )
            .child(
                div()
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child("Time-synced lyrics unavailable"),
            )
            .child(
                div()
                    .text_xs()
                    .text_color(theme.text_secondary)
                    .child("Select a featured track to follow live synced lyrics."),
            )
            .into_any_element();
    }

    div()
        .id("lyrics-scroll")
        .flex_1()
        .overflow_y_scroll()
        .px_5()
        .pt_2()
        .pb(px(120.))
        .flex()
        .flex_col()
        .gap_4()
        .children(lyrics.into_iter().enumerate().map(|(idx, line)| {
            let is_active = active_idx == Some(idx);
            let is_past = active_idx.is_some_and(|active| idx < active);
            let seek_to = line.start;
            let text_color = if is_active {
                theme.lyrics_active
            } else if is_past {
                theme.lyrics_inactive.alpha(0.46)
            } else {
                theme.lyrics_inactive
            };
            let hover_color = theme.lyrics_hover;
            let hover_bg = theme.row_hover;

            div()
                .id(SharedString::from(format!("lyric-line-{idx}")))
                .px_3()
                .py_2()
                .rounded_xl()
                .cursor_pointer()
                .when(is_active, |el| {
                    el.bg(theme.accent_soft)
                        .border_l_2()
                        .border_color(theme.accent)
                        .shadow(vec![specular_rim(theme.glass_specular.alpha(0.35))])
                })
                .when(!is_active, |el| {
                    el.hover(move |s| s.bg(hover_bg).text_color(hover_color))
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.seek_to(seek_to, cx);
                }))
                .child(
                    div()
                        .text_size(if is_active { rems(1.38) } else { rems(1.24) })
                        .line_height(relative(1.24))
                        .font_weight(FontWeight::BOLD)
                        .text_color(text_color)
                        .child(line.text),
                )
        }))
        .into_any_element()
}

fn render_queue_body(
    upcoming: Vec<Track>,
    palette: cortland_core::ArtworkPalette,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    div()
        .id("queue-scroll")
        .flex_1()
        .overflow_y_scroll()
        .px_4()
        .pb(px(120.))
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .px_2()
                .pb_2()
                .text_xs()
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_muted)
                .child(format!("Playing Next · {} songs", upcoming.len())),
        )
        .children(upcoming.into_iter().map(|track| {
            let track_id = track.id.clone();
            let hover_bg = theme.row_hover;

            div()
                .id(SharedString::from(format!("queue-{}", track.id)))
                .flex()
                .items_center()
                .gap_3()
                .px_2p5()
                .py_2()
                .rounded_xl()
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.play_track_by_id(&track_id, cx);
                }))
                .child(artwork_tile(palette, px(34.), px(8.), &theme))
                .child(
                    div()
                        .flex_1()
                        .overflow_hidden()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_sm()
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(theme.text_primary)
                                .whitespace_nowrap()
                                .child(track.title.clone()),
                        )
                        .child(
                            div()
                                .text_xs()
                                .text_color(theme.text_secondary)
                                .whitespace_nowrap()
                                .child(track.artist.clone()),
                        ),
                )
                .child(
                    div()
                        .font(metadata_font())
                        .text_size(rems(0.72))
                        .text_color(theme.text_muted)
                        .child(format_duration(track.duration.as_secs())),
                )
        }))
        .into_any_element()
}

fn segment_button(
    id: impl Into<ElementId>,
    label: &'static str,
    glyph: IconName,
    active: bool,
    theme: &CortlandTheme,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let fg = if active {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    let bg = if active {
        theme.accent_soft
    } else {
        gpui_kit::transparent_black()
    };

    div()
        .id(id)
        .flex()
        .items_center()
        .gap_1p5()
        .px_3()
        .py_1()
        .rounded(RADIUS_FULL)
        .bg(bg)
        .cursor_pointer()
        .text_xs()
        .font_weight(if active {
            FontWeight::SEMIBOLD
        } else {
            FontWeight::MEDIUM
        })
        .text_color(fg)
        .on_click(on_click)
        .child(icon(
            glyph,
            px(13.),
            if active { theme.accent_text } else { fg },
        ))
        .child(label)
}
