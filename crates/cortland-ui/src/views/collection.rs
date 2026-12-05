use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{SpringIconButton, cover_image, format_duration, icon, icon_wh},
        liquid_glass::{GlassKind, LiquidGlass},
    },
    theme::{CortlandTheme, RADIUS_FULL, tabular_sans_font},
};
use cortland_core::{AudioQuality, CollectionKind, Track};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

const HEART_POP_SPRING: Spring = Spring::new(Duration::from_millis(290)).with_damping(0.42);

pub fn render_collection_stage(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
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
        // Minimal Liquid Glass top toolbar
        .child(
            div()
                .px_6()
                .pt(px(16.))
                .pb_2()
                .flex()
                .items_center()
                .justify_between()
                .child(
                    LiquidGlass::new("toolbar-back", GlassKind::Pill, theme)
                        .glass_circle(34.0)
                        .backdrop(backdrop.clone(), backdrop_id)
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| this.cycle_collection(false, cx)))
                        .child(icon(
                            CortlandIcon::ChevronLeft,
                            px(15.5),
                            theme.text_primary.alpha(0.92),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_2()
                        .child(
                            LiquidGlass::new("toolbar-actions", GlassKind::Pill, theme)
                                .glass_size(68.0, 34.0)
                                .backdrop(backdrop.clone(), backdrop_id)
                                .px_1()
                                .flex()
                                .items_center()
                                .justify_around()
                                .child(SpringIconButton::new(
                                    "toolbar-share",
                                    CortlandIcon::Share,
                                    26.0,
                                    14.0,
                                    false,
                                    theme.text_primary.alpha(0.88),
                                    theme.accent_soft,
                                    theme.row_hover,
                                    cx.listener(|this, _, _, cx| this.cycle_collection(true, cx)),
                                ))
                                .child(SpringIconButton::new(
                                    "toolbar-more",
                                    CortlandIcon::Ellipsis,
                                    26.0,
                                    14.0,
                                    false,
                                    theme.text_primary.alpha(0.88),
                                    theme.accent_soft,
                                    theme.row_hover,
                                    cx.listener(|this, _, _, cx| this.toggle_appearance(cx)),
                                )),
                        )
                        .child(render_search_pill(
                            &search_query,
                            search_placeholder,
                            search_focused,
                            &theme,
                            backdrop.clone(),
                            backdrop_id,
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
                                // Quiet inline typographic metadata with authentic Atmos & Lossless icons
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
                                // Hero Liquid Glass action row: Shuffle, Play pill, Save (+)
                                .child(
                                    div()
                                        .pt_3()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            LiquidGlass::new("hero-shuffle", GlassKind::Pill, theme)
                                                .active(playback.shuffle)
                                                .glass_circle(38.0)
                                                .backdrop(backdrop.clone(), backdrop_id)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_shuffle(cx)
                                                }))
                                                .child(icon(
                                                    CortlandIcon::Shuffle,
                                                    px(15.5),
                                                    if playback.shuffle {
                                                        theme.accent_text
                                                    } else {
                                                        theme.text_primary.alpha(0.92)
                                                    },
                                                )),
                                        )
                                        .child(
                                            LiquidGlass::new(
                                                "hero-play",
                                                GlassKind::PrimaryPill,
                                                theme,
                                            )
                                            .glass_size(124.0, 38.0)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap_2()
                                            .text_color(theme.primary_button_fg)
                                            .text_size(px(14.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.play_or_toggle_collection(cx)
                                            }))
                                            .child(icon(
                                                if is_collection_playing {
                                                    CortlandIcon::Pause
                                                } else {
                                                    CortlandIcon::Play
                                                },
                                                px(14.5),
                                                theme.primary_button_fg,
                                            ))
                                            .child(if is_collection_playing {
                                                "Pause"
                                            } else {
                                                "Play"
                                            }),
                                        )
                                        .child(
                                            LiquidGlass::new("hero-save", GlassKind::Pill, theme)
                                                .active(is_saved)
                                                .glass_circle(38.0)
                                                .backdrop(backdrop.clone(), backdrop_id)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_save_collection(cx)
                                                }))
                                                .child(icon(
                                                    if is_saved {
                                                        CortlandIcon::Check
                                                    } else {
                                                        CortlandIcon::Plus
                                                    },
                                                    px(15.5),
                                                    if is_saved {
                                                        theme.accent_text
                                                    } else {
                                                        theme.text_primary.alpha(0.92)
                                                    },
                                                )),
                                        ),
                                ),
                        ),
                )
                // Tracklist with exact hover-hollow / favorited-filled heart UX
                .child(render_tracklist(
                    &filtered_tracks,
                    collection.kind,
                    &search_query,
                    app,
                    &theme,
                    window,
                    cx,
                )),
        )
}

fn inline_quality_label(quality: AudioQuality, theme: &CortlandTheme) -> Div {
    let glyph_el = match quality {
        AudioQuality::DolbyAtmos => icon_wh(
            CortlandIcon::DolbyAtmos,
            px(19.),
            px(11.),
            theme.text_secondary,
        ),
        AudioQuality::Lossless { .. }
        | AudioQuality::HiResLossless { .. }
        | AudioQuality::Aac256 => icon_wh(
            CortlandIcon::LosslessWave,
            px(18.),
            px(11.),
            theme.text_secondary,
        ),
    };

    div()
        .flex()
        .items_center()
        .gap_1()
        .text_size(px(12.))
        .text_color(theme.text_secondary)
        .child("·")
        .child(glyph_el)
        .child(quality.badge_label())
}

fn render_search_pill(
    query: &str,
    placeholder: &'static str,
    focused: bool,
    theme: &CortlandTheme,
    backdrop: crate::artwork::BackdropAsset,
    backdrop_id: u64,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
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

    LiquidGlass::new("search-pill", GlassKind::Pill, *theme)
        .active(focused)
        .glass_size(196.0, 34.0)
        .backdrop(backdrop, backdrop_id)
        .px_3()
        .flex()
        .items_center()
        .gap_2()
        .cursor_text()
        .on_click(cx.listener(|this, _, _, cx| this.focus_search(cx)))
        .child(icon(
            CortlandIcon::Search,
            px(13.5),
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
                    .child(icon(CortlandIcon::Close, px(11.), theme.text_muted)),
            )
        })
}

fn render_tracklist(
    tracks: &[Track],
    kind: CollectionKind,
    query: &str,
    app: &CortlandApp,
    theme: &CortlandTheme,
    window: &mut Window,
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

    let rows: Vec<Stateful<Div>> = tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let is_current = playback.current_track_id.as_deref() == Some(track.id.as_str());
            let is_playing = is_current && playback.is_playing;
            let is_fav = app.is_track_favorited(&track.id);
            let track_id_play = track.id.clone();
            let track_id_fav = track.id.clone();
            let row_group = SharedString::from(format!("track-row-group-{}", track.id));
            let hover_bg = theme.row_hover;
            let active_bg = theme.row_active;
            let show_divider = idx + 1 < tracks.len() && !is_current;

            // Spring pop when a track transitions into favorited state
            let fav_pop = spring(
                ("fav-heart", SharedString::from(track.id.clone())),
                if is_fav { 1.0_f32 } else { 0.0 },
                HEART_POP_SPRING,
                window,
                cx,
            );
            let heart_size = (13.5 + (fav_pop - 0.5).clamp(0.0, 0.8) * 3.0).clamp(13.0, 17.0);

            div()
                .id(SharedString::from(format!("track-row-{}", track.id)))
                .group(row_group.clone())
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
                            icon(CortlandIcon::AudioLines, px(14.), theme.accent_text)
                                .into_any_element()
                        } else if is_current {
                            icon(CortlandIcon::Play, px(11.5), theme.accent_text).into_any_element()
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
                        // Favorite heart: filled when favorited, hollow ONLY on row hover, nothing otherwise
                        .child(
                            div()
                                .id(SharedString::from(format!("fav-{}", track.id)))
                                .size(px(26.))
                                .rounded(RADIUS_FULL)
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .when(!is_fav, |el| {
                                    el.opacity(0.0)
                                        .group_hover(row_group, |s| s.opacity(0.75))
                                        .hover(|s| s.opacity(1.0))
                                })
                                .when(is_fav, |el| el.hover(move |s| s.bg(theme.row_hover)))
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    cx.stop_propagation();
                                    this.toggle_favorite_track(&track_id_fav, cx);
                                }))
                                .child(icon(
                                    if is_fav {
                                        CortlandIcon::HeartFilled
                                    } else {
                                        CortlandIcon::HeartOutline
                                    },
                                    px(heart_size),
                                    if is_fav {
                                        theme.accent_text
                                    } else {
                                        theme.text_secondary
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
        })
        .collect();

    div().flex().flex_col().children(rows)
}
