use crate::{
    app::CortlandApp,
    components::glass::{
        artwork_tile, format_duration, glass_icon_button, glass_pill, icon, quality_badge,
        specular_rim,
    },
    theme::{AppearanceMode, CortlandTheme, RADIUS_FULL, metadata_font},
};
use cortland_core::{CollectionKind, Track};
use gpui_kit::{assets::IconName, prelude::FluentBuilder as _, *};

pub fn render_collection_stage(
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let collection = app.active_collection().clone();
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

    let total_secs: u64 = collection.tracks.iter().map(|t| t.duration.as_secs()).sum();
    let total_mins = (total_secs / 60).max(1);
    let kind_label = match collection.kind {
        CollectionKind::Album => "ALBUM",
        CollectionKind::Playlist => "PLAYLIST",
    };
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

    let meta_parts = [
        collection.genre.clone(),
        collection.release_year.map(|y| y.to_string()),
        Some(format!("{} songs", collection.tracks.len())),
        Some(format!("{total_mins} min")),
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
        // Floating Liquid Glass top toolbar
        .child(
            div()
                .px_7()
                .pt_5()
                .pb_3()
                .flex()
                .items_center()
                .justify_between()
                .gap_3()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2p5()
                        .child(
                            glass_icon_button(
                                "toolbar-back",
                                IconName::ChevronLeft,
                                false,
                                px(34.),
                                px(16.),
                                &theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_collection(false, cx))),
                        )
                        .child(
                            glass_pill(&theme)
                                .px_3()
                                .py_1()
                                .flex()
                                .items_center()
                                .gap_1p5()
                                .child(
                                    div()
                                        .size(px(6.))
                                        .rounded(RADIUS_FULL)
                                        .bg(theme.accent),
                                )
                                .child(
                                    div()
                                        .font(metadata_font())
                                        .text_size(rems(0.68))
                                        .text_color(theme.text_secondary)
                                        .child(kind_label),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            glass_icon_button(
                                "toggle-appearance",
                                match theme.mode {
                                    AppearanceMode::Dark => IconName::Sun,
                                    AppearanceMode::Light => IconName::Moon,
                                },
                                false,
                                px(34.),
                                px(15.),
                                &theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.toggle_appearance(cx))),
                        )
                        .child(
                            glass_icon_button(
                                "toggle-transparency",
                                if theme.reduce_transparency {
                                    IconName::EyeOff
                                } else {
                                    IconName::Eye
                                },
                                theme.reduce_transparency,
                                px(34.),
                                px(15.),
                                &theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.toggle_reduce_transparency(cx)
                            })),
                        )
                        .child(
                            glass_icon_button(
                                "toolbar-share",
                                IconName::Share,
                                false,
                                px(34.),
                                px(15.),
                                &theme,
                            )
                            .on_click(cx.listener(|this, _, _, cx| this.cycle_collection(true, cx))),
                        )
                        // Floating Liquid Glass search filter pill
                        .child(render_search_pill(
                            &search_query,
                            search_placeholder,
                            search_focused,
                            &theme,
                            cx,
                        )),
                ),
        )
        // Main scrollable stage (Hero + Airy Tracklist)
        .child(
            div()
                .id("collection-scroll")
                .flex_1()
                .overflow_y_scroll()
                .px_8()
                .pt_4()
                .pb(px(124.))
                .flex()
                .flex_col()
                .gap_8()
                // Atmospheric Hero Header
                .child(
                    div()
                        .flex()
                        .items_end()
                        .gap_7()
                        .child(artwork_tile(collection.palette, px(228.), px(18.), &theme))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap_2()
                                .child(
                                    div()
                                        .text_size(rems(2.15))
                                        .line_height(relative(1.1))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme.text_primary)
                                        .child(collection.title.clone()),
                                )
                                .child(
                                    div()
                                        .text_size(rems(1.3))
                                        .line_height(relative(1.2))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.accent_text)
                                        .child(collection.subtitle.clone()),
                                )
                                // Metadata + Quality Badges
                                .child(
                                    div()
                                        .pt_0p5()
                                        .flex()
                                        .flex_wrap()
                                        .items_center()
                                        .gap_2()
                                        .child(
                                            div()
                                                .text_xs()
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(theme.text_secondary)
                                                .child(meta_parts),
                                        )
                                        .children(
                                            collection
                                                .qualities
                                                .iter()
                                                .map(|q| quality_badge(*q, &theme)),
                                        ),
                                )
                                // Editorial Blurb with More/Less toggle
                                .when_some(collection.editorial_notes.as_ref(), |parent, notes| {
                                    let is_long = notes.chars().count() > 132;
                                    let display_notes = if notes_expanded || !is_long {
                                        notes.clone()
                                    } else {
                                        let prefix: String = notes.chars().take(132).collect();
                                        format!("{}…", prefix.trim_end())
                                    };
                                    parent.child(
                                        div()
                                            .pt_1()
                                            .max_w(px(540.))
                                            .flex()
                                            .flex_col()
                                            .gap_1()
                                            .child(
                                                div()
                                                    .text_sm()
                                                    .line_height(relative(1.5))
                                                    .text_color(theme.text_secondary)
                                                    .child(display_notes),
                                            )
                                            .when(is_long, |el| {
                                                el.child(
                                                    div()
                                                        .id("editorial-more")
                                                        .cursor_pointer()
                                                        .text_xs()
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(theme.accent_text)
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
                                // Hero Actions: Play Pill, Shuffle, Add/Saved
                                .child(
                                    div()
                                        .pt_3()
                                        .flex()
                                        .items_center()
                                        .gap_3()
                                        .child(
                                            div()
                                                .id("hero-play")
                                                .h(px(40.))
                                                .px_6()
                                                .rounded(RADIUS_FULL)
                                                .bg(theme.primary_button_bg)
                                                .text_color(theme.primary_button_fg)
                                                .flex()
                                                .items_center()
                                                .gap_2()
                                                .cursor_pointer()
                                                .text_sm()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .shadow(vec![
                                                    BoxShadow::new(
                                                        Pixels::ZERO,
                                                        px(8.),
                                                        theme.shadow_color.alpha(0.35),
                                                    )
                                                    .blur_radius(px(20.)),
                                                    specular_rim(theme.glass_specular.alpha(0.5)),
                                                ])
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
                                                    px(15.),
                                                    theme.primary_button_fg,
                                                ))
                                                .child(if is_collection_playing {
                                                    "Pause"
                                                } else {
                                                    "Play"
                                                }),
                                        )
                                        .child(
                                            glass_icon_button(
                                                "hero-shuffle",
                                                IconName::Shuffle,
                                                playback.shuffle,
                                                px(40.),
                                                px(16.),
                                                &theme,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_shuffle(cx)
                                            })),
                                        )
                                        .child(
                                            glass_icon_button(
                                                "hero-save",
                                                if is_saved {
                                                    IconName::Check
                                                } else {
                                                    IconName::Plus
                                                },
                                                is_saved,
                                                px(40.),
                                                px(16.),
                                                &theme,
                                            )
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_save_collection(cx)
                                            })),
                                        ),
                                ),
                        ),
                )
                // Airy, borderless tracklist with rounded Liquid Glass hover pills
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

fn render_search_pill(
    query: &str,
    placeholder: &'static str,
    focused: bool,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> Stateful<Div> {
    let border = if focused {
        theme.accent.alpha(0.65)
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
        .w(px(220.))
        .h(px(34.))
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
            px(14.),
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
                .text_xs()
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
                    .size(px(18.))
                    .rounded(RADIUS_FULL)
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .on_click(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.clear_search(cx);
                    }))
                    .child(icon(IconName::X, px(12.), theme.text_muted)),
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
                    .text_sm()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(theme.text_primary)
                    .child(format!("No tracks matching \"{query}\"")),
            )
            .child(
                div()
                    .id("reset-filter")
                    .cursor_pointer()
                    .text_xs()
                    .text_color(theme.accent_text)
                    .on_click(cx.listener(|this, _, _, cx| this.clear_search(cx)))
                    .child("Clear filter"),
            );
    }

    div()
        .flex()
        .flex_col()
        .gap_1()
        .children(tracks.iter().map(|track| {
            let is_current = playback.current_track_id.as_deref() == Some(track.id.as_str());
            let is_playing = is_current && playback.is_playing;
            let is_fav = app.is_track_favorited(&track.id);
            let track_id_play = track.id.clone();
            let track_id_fav = track.id.clone();
            let hover_bg = theme.row_hover;
            let active_bg = theme.row_active;
            let active_border = theme.accent.alpha(0.32);

            div()
                .id(SharedString::from(format!("track-row-{}", track.id)))
                .h(px(48.))
                .px_3()
                .rounded_xl()
                .flex()
                .items_center()
                .gap_3()
                .cursor_pointer()
                .when(is_current, |el| {
                    el.bg(active_bg)
                        .border_1()
                        .border_color(active_border)
                        .shadow(vec![specular_rim(theme.glass_specular.alpha(0.4))])
                })
                .when(!is_current, |el| {
                    el.border_1()
                        .border_color(gpui_kit::transparent_black())
                        .hover(move |s| s.bg(hover_bg))
                })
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
                                    .size(px(4.5))
                                    .rounded(RADIUS_FULL)
                                    .bg(if is_current {
                                        theme.accent
                                    } else {
                                        theme.text_muted.alpha(0.55)
                                    }),
                            )
                        }),
                )
                // Track number or live playing indicator
                .child(
                    div()
                        .w(px(24.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(if is_playing {
                            icon(IconName::AudioLines, px(15.), theme.accent_text).into_any_element()
                        } else if is_current {
                            icon(IconName::Play, px(13.), theme.accent_text).into_any_element()
                        } else {
                            div()
                                .font(metadata_font())
                                .text_size(rems(0.78))
                                .text_color(theme.text_muted)
                                .child(track.number.to_string())
                                .into_any_element()
                        }),
                )
                // Title + optional playlist artist subtitle + Explicit pill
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
                                .gap_2()
                                .child(
                                    div()
                                        .text_sm()
                                        .font_weight(if is_current {
                                            FontWeight::SEMIBOLD
                                        } else {
                                            FontWeight::MEDIUM
                                        })
                                        .text_color(if is_current {
                                            theme.accent_text
                                        } else {
                                            theme.text_primary
                                        })
                                        .whitespace_nowrap()
                                        .child(track.title.clone()),
                                )
                                .when(track.explicit, |el| {
                                    el.child(
                                        div()
                                            .px_1()
                                            .rounded_sm()
                                            .bg(theme.badge_bg)
                                            .border_1()
                                            .border_color(theme.badge_border)
                                            .font(metadata_font())
                                            .text_size(rems(0.60))
                                            .text_color(theme.text_muted)
                                            .child("E"),
                                    )
                                }),
                        )
                        .when(kind == CollectionKind::Playlist, |el| {
                            el.child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_secondary)
                                    .whitespace_nowrap()
                                    .child(format!("{} · {}", track.artist, track.album)),
                            )
                        }),
                )
                // Favorite heart toggle
                .child(
                    div()
                        .id(SharedString::from(format!("fav-{}", track.id)))
                        .size(px(28.))
                        .rounded(RADIUS_FULL)
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(move |s| s.bg(theme.glass_pill_hover))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.toggle_favorite_track(&track_id_fav, cx);
                        }))
                        .child(icon(
                            IconName::Heart,
                            px(14.),
                            if is_fav {
                                theme.accent_text
                            } else {
                                theme.text_muted.alpha(0.5)
                            },
                        )),
                )
                // Monospace tabular duration
                .child(
                    div()
                        .w(px(42.))
                        .flex()
                        .justify_end()
                        .font(metadata_font())
                        .text_size(rems(0.76))
                        .text_color(theme.text_secondary)
                        .child(format_duration(track.duration.as_secs())),
                )
        }))
}
