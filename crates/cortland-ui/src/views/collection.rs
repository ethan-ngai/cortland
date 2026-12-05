use crate::{
    app::CortlandApp,
    components::glass::{
        cover_image, format_duration, glass_capsule, glass_circle_btn, icon, specular_rim,
    },
    theme::{CortlandTheme, RADIUS_FULL, tabular_sans_font},
};
use cortland_core::{AudioQuality, CollectionKind, Track};
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

pub fn render_collection_stage(
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let collection = app.active_collection().clone();
    let cover = app.cover_for(&collection.id);
    let search_query = app.search_query().to_owned();
    let search_focused = app.search_focused();
    let notes_expanded = app.notes_expanded();
    let is_saved = app.is_collection_saved(&collection.id);
    let playback = app.playback_state();
    let is_collection_playing = playback.is_playing
        && playback
            .current_track_id
            .as_ref()
            .is_some_and(|id| collection.tracks.iter().any(|t| &t.id == id));

    let search_placeholder = match collection.kind {
        CollectionKind::Album => "Find in Album",
        CollectionKind::Playlist => "Find in Playlist",
    };

    let filtered_tracks: Vec<Track> = collection
        .tracks
        .iter()
        .filter(|track| {
            if search_query.is_empty() {
                return true;
            }
            let needle = search_query.to_lowercase();
            track.title.to_lowercase().contains(&needle)
                || track.artist.to_lowercase().contains(&needle)
        })
        .cloned()
        .collect();

    let genre_year = [
        collection.genre.clone(),
        collection.release_year.map(|y| y.to_string()),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join(" · ");

    div()
        .flex_1()
        .h_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        // Ultra-minimal floating Liquid Glass top toolbar
        .child(
            div()
                .px_6()
                .pt(px(16.))
                .pb_2()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    glass_circle_btn(
                        "toolbar-back",
                        IconName::ChevronLeft,
                        false,
                        px(32.),
                        px(15.),
                        &theme,
                    )
                    .on_click(cx.listener(|this, _, _, cx| this.cycle_collection(false, cx))),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            glass_capsule(&theme)
                                .h(px(32.))
                                .px_1()
                                .flex()
                                .items_center()
                                .child(
                                    div()
                                        .id("toolbar-share")
                                        .size(px(28.))
                                        .rounded(RADIUS_FULL)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(theme.row_hover))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.cycle_collection(true, cx)
                                        }))
                                        .child(icon(
                                            IconName::Share,
                                            px(14.),
                                            theme.text_primary.alpha(0.88),
                                        )),
                                )
                                .child(
                                    div()
                                        .id("toolbar-more")
                                        .size(px(28.))
                                        .rounded(RADIUS_FULL)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(move |s| s.bg(theme.row_hover))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.toggle_appearance(cx)
                                        }))
                                        .child(icon(
                                            IconName::Ellipsis,
                                            px(14.),
                                            theme.text_primary.alpha(0.88),
                                        )),
                                ),
                        )
                        .child(render_search_pill(
                            &search_query,
                            search_placeholder,
                            search_focused,
                            &theme,
                            cx,
                        )),
                ),
        )
        // Scrollable editorial stage: Hero + Tracklist
        .child(
            div()
                .id("collection-scroll")
                .flex_1()
                .overflow_y_scroll()
                .px_7()
                .pt_3()
                .pb(px(110.))
                .flex()
                .flex_col()
                .gap_7()
                // Editorial Album / Playlist Hero
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_6()
                        .child(cover_image(cover, px(236.), px(14.), &theme, true))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .pb_1()
                                .flex()
                                .flex_col()
                                .gap_1p5()
                                .child(
                                    div()
                                        .text_size(px(30.))
                                        .line_height(relative(1.12))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme.text_primary)
                                        .child(collection.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(px(20.))
                                        .line_height(relative(1.2))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.accent_text)
                                        .child(collection.subtitle.clone()),
                                )
                                // Quiet inline typographic metadata (no boxed SaaS pills)
                                .child(
                                    div()
                                        .pt_0p5()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_1p5()
                                        .text_size(px(12.))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(theme.text_secondary)
                                        .child(genre_year)
                                        .children(collection.qualities.iter().map(|q| {
                                            inline_quality_label(*q, &theme)
                                        })),
                                )
                                // Editorial description with inline MORE/LESS
                                .when_some(collection.editorial_notes.as_ref(), |parent, notes| {
                                    let is_long = notes.chars().count() > 142;
                                    let display_notes = if notes_expanded || !is_long {
                                        notes.clone()
                                    } else {
                                        let prefix: String = notes.chars().take(142).collect();
                                        format!("{}…", prefix.trim_end())
                                    };
                                    parent.child(
                                        div()
                                            .pt_2()
                                            .max_w(px(460.))
                                            .flex()
                                            .flex_col()
                                            .gap_0p5()
                                            .child(
                                                div()
                                                    .text_size(px(12.5))
                                                    .line_height(relative(1.48))
                                                    .text_color(theme.text_secondary)
                                                    .child(display_notes),
                                            )
                                            .when(is_long, |el| {
                                                el.child(
                                                    div()
                                                        .id("editorial-more")
                                                        .cursor_pointer()
                                                        .text_size(px(11.))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme.text_primary.alpha(0.85))
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.toggle_notes_expanded(cx)
                                                        }))
                                                        .child(if notes_expanded {
                                                            "LESS"
                                                        } else {
                                                            "MORE"
                                                        }),
                                                )
                                            }),
                                    )
                                })
                                // Action row: Shuffle, primary Play pill, Save (+)
                                .child(
                                    div()
                                        .pt_3()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            glass_circle_btn(
                                                "hero-shuffle",
                                                IconName::Shuffle,
                                                playback.shuffle,
                                                px(36.),
                                                px(15.),
                                                &theme,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_shuffle(cx)
                                            })),
                                        )
                                        .child(
                                            div()
                                                .id("hero-play")
                                                .h(px(36.))
                                                .px_6()
                                                .min_w(px(116.))
                                                .rounded(RADIUS_FULL)
                                                .bg(theme.primary_button_bg)
                                                .text_color(theme.primary_button_fg)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .gap_2()
                                                .cursor_pointer()
                                                .text_size(px(14.))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .hover(|s| s.opacity(0.92))
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.play_or_toggle_collection(cx)
                                                }))
                                                .child(icon(
                                                    if is_collection_playing {
                                                        IconName::Pause
                                                    } else {
                                                        IconName::Play
                                                    },
                                                    px(14.),
                                                    theme.primary_button_fg,
                                                ))
                                                .child(if is_collection_playing {
                                                    "Pause"
                                                } else {
                                                    "Play"
                                                }),
                                        )
                                        .child(
                                            glass_circle_btn(
                                                "hero-save",
                                                if is_saved {
                                                    IconName::Check
                                                } else {
                                                    IconName::Plus
                                                },
                                                is_saved,
                                                px(36.),
                                                px(15.),
                                                &theme,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_save_collection(cx)
                                            })),
                                        ),
                                ),
                        ),
                )
                // Rhythmic tracklist
                .child(render_tracklist(
                    &filtered_tracks,
                    collection.kind,
                    &search_query,
                    app,
                    &theme,
                    cx,
                )),
        )
}

fn inline_quality_label(quality: AudioQuality, theme: &CortlandTheme) -> Div {
    let glyph = match quality {
        AudioQuality::DolbyAtmos => IconName::Sparkles,
        AudioQuality::Lossless { .. }
        | AudioQuality::HiResLossless { .. }
        | AudioQuality::Aac256 => IconName::AudioLines,
    };

    div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(12.))
        .text_color(theme.text_secondary)
        .child("·")
        .child(icon(glyph, px(11.5), theme.text_secondary))
        .child(quality.badge_label())
}

fn render_search_pill(
    query: &str,
    placeholder: &'static str,
    focused: bool,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> Stateful<Div> {
    let border = if focused {
        theme.accent.alpha(0.55)
    } else {
        theme.glass_border
    };
    let display_text = if query.is_empty() {
        placeholder.to_owned()
    } else {
        query.to_owned()
    };
    let text_color = if query.is_empty() {
        theme.text_muted
    } else {
        theme.text_primary
    };

    div()
        .id("search-pill")
        .w(px(192.))
        .h(px(32.))
        .px_3()
        .rounded(RADIUS_FULL)
        .bg(theme.glass_pill)
        .border_1()
        .border_color(border)
        .shadow(vec![specular_rim(theme.glass_specular)])
        .flex()
        .items_center()
        .gap_2()
        .cursor_text()
        .on_click(cx.listener(|this, _, _, cx| this.focus_search(cx)))
        .child(icon(
            IconName::Search,
            px(13.),
            if focused {
                theme.accent_text
            } else {
                theme.text_muted
            },
        ))
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_size(px(12.5))
                .text_color(text_color)
                .child(if focused && !query.is_empty() {
                    format!("{display_text}|")
                } else {
                    display_text
                }),
        )
        .when(!query.is_empty(), |parent| {
            parent.child(
                div()
                    .id("clear-search")
                    .size(px(16.))
                    .rounded(RADIUS_FULL)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_search(cx);
                    }))
                    .child(icon(IconName::X, px(11.), theme.text_muted)),
            )
        })
}

fn render_tracklist(
    tracks: &[Track],
    kind: CollectionKind,
    query: &str,
    app: &CortlandApp,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = *theme;
    let playback = app.playback_state();

    if tracks.is_empty() {
        return div()
            .py_12()
            .flex()
            .flex_col()
            .items_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(14.))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_secondary)
                    .child(format!("No tracks matching \"{query}\"")),
            )
            .child(
                div()
                    .id("reset-filter")
                    .cursor_pointer()
                    .text_size(px(12.5))
                    .text_color(theme.accent_text)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx)))
                    .child("Clear filter"),
            );
    }

    div()
        .flex()
        .flex_col()
        .children(tracks.iter().enumerate().map(|(idx, track)| {
            let is_current = playback.current_track_id.as_deref() == Some(track.id.as_str());
            let is_playing = is_current && playback.is_playing;
            let is_fav = app.is_track_favorited(&track.id);
            let track_id_play = track.id.clone();
            let track_id_fav = track.id.clone();
            let hover_bg = theme.row_hover;
            let active_bg = theme.row_active;
            let show_divider = idx + 1 < tracks.len() && !is_current;

            div()
                .id(SharedString::from(format!("track-row-{}", track.id)))
                .h(px(44.))
                .px_2p5()
                .rounded(px(10.))
                .flex()
                .items_center()
                .gap_2p5()
                .cursor_pointer()
                .when(is_current, |el| el.bg(active_bg))
                .when(!is_current, |el| el.hover(move |s| s.bg(hover_bg)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.play_or_toggle_track(&track_id_play, cx);
                }))
                // Subtle popularity dot
                .child(
                    div()
                        .w(px(8.))
                        .flex()
                        .justify_center()
                        .when(track.is_popular || is_current, |el| {
                            el.child(
                                div()
                                    .size(px(4.))
                                    .rounded(RADIUS_FULL)
                                    .bg(if is_current {
                                        theme.accent
                                    } else {
                                        theme.text_muted.alpha(0.6)
                                    }),
                            )
                        }),
                )
                // Track number or subtle playing glyph
                .child(
                    div()
                        .w(px(22.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if is_playing {
                            icon(IconName::AudioLines, px(14.), theme.accent_text).into_any_element()
                        } else if is_current {
                            icon(IconName::Play, px(12.), theme.accent_text).into_any_element()
                        } else {
                            div()
                                .font(tabular_sans_font())
                                .text_size(px(13.))
                                .text_color(theme.text_muted)
                                .child(track.number.to_string())
                                .into_any_element()
                        }),
                )
                // Inner content with whisper-faint inset bottom hairline
                .child(
                    div()
                        .flex_1()
                        .h_full()
                        .min_w_0()
                        .when(show_divider, |el| {
                            el.border_b_1().border_color(theme.row_divider)
                        })
                        .flex()
                        .items_center()
                        .gap_3()
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .text_size(px(13.5))
                                                .font_weight(if is_current {
                                                    FontWeight::MEDIUM
                                                } else {
                                                    FontWeight::NORMAL
                                                })
                                                .text_color(if is_current {
                                                    theme.accent_text
                                                } else {
                                                    theme.text_primary.alpha(0.94)
                                                })
                                                .whitespace_nowrap()
                                                .child(track.title.clone()),
                                        )
                                        .when(track.explicit, |el| {
                                            el.child(
                                                div()
                                                    .px(px(4.))
                                                    .py(px(1.))
                                                    .rounded(px(3.))
                                                    .bg(theme.row_hover)
                                                    .text_size(px(9.5))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(theme.text_muted)
                                                    .child("E"),
                                            )
                                        }),
                                )
                                .when(kind == CollectionKind::Playlist, |el| {
                                    el.child(
                                        div()
                                            .text_size(px(11.5))
                                            .text_color(theme.text_secondary)
                                            .whitespace_nowrap()
                                            .child(format!("{} — {}", track.artist, track.album)),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .id(SharedString::from(format!("fav-{}", track.id)))
                                .size(px(26.))
                                .rounded(RADIUS_FULL)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .hover(move |s| s.bg(theme.row_hover))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_favorite_track(&track_id_fav, cx);
                                }))
                                .child(icon(
                                    IconName::Heart,
                                    px(13.),
                                    if is_fav {
                                        theme.accent_text
                                    } else {
                                        theme.text_muted.alpha(0.35)
                                    },
                                )),
                        )
                        .child(
                            div()
                                .w(px(38.))
                                .flex()
                                .justify_end()
                                .font(tabular_sans_font())
                                .text_size(px(12.5))
                                .text_color(theme.text_secondary)
                                .child(format_duration(track.duration.as_secs())),
                        ),
                )
        }))
}
