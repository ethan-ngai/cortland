use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{AnimatedWaveform, SpringIconButton, cover_image, format_duration, icon, icon_wh},
        liquid_glass::{GlassKind, LiquidGlass, scroll_edge_blur},
    },
    theme::{CortlandTheme, RADIUS_FULL, ViewportMetrics, display_font, tabular_sans_font},
};
use cortland_core::{AudioQuality, CollectionKind, Track};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

const ROW_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const ROW_ACTIVE_SPRING: Spring = Spring::new(Duration::from_millis(240)).with_damping(0.84);
const HEART_FADE_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.86);
const HEART_POP_SPRING: Spring = Spring::new(Duration::from_millis(290)).with_damping(0.40);
const HEART_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.68);
const HEART_PRESS_SPRING: Spring = Spring::new(Duration::from_millis(160)).with_damping(0.58);

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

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
    let is_saved = app.is_collection_saved(&collection.id);
    let playback = app.playback_state();
    let metrics = ViewportMetrics::from_window(window, app.companion_open());
    let stage_w = metrics.stage_w;
    // Whenever the stage is too narrow for the full 236px cover + inline description
    // to keep the action buttons flush with the bottom of the cover, move the
    // description full-width below the cover + details row.
    let compact_hero = stage_w < 680.0;
    let narrow_hero = stage_w < 540.0;
    let cover_size = if narrow_hero {
        148.0_f32
    } else if compact_hero {
        164.0_f32
    } else {
        236.0_f32
    };
    let title_size = if narrow_hero {
        26.0_f32
    } else if compact_hero {
        28.0_f32
    } else {
        34.0_f32
    };
    let artist_size = if narrow_hero {
        17.5_f32
    } else if compact_hero {
        19.0_f32
    } else {
        22.0_f32
    };
    let search_w = if stage_w < 560.0 {
        164.0_f32
    } else {
        196.0_f32
    };
    let stage_px = if stage_w < 600.0 { 18.0_f32 } else { 28.0_f32 };
    let hero_gap = if narrow_hero {
        16.0_f32
    } else if compact_hero {
        18.0_f32
    } else {
        24.0_f32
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

    let mut metadata_items: Vec<Div> = Vec::new();
    if let Some(genre) = &collection.genre {
        metadata_items.push(metadata_text_item(genre.clone(), &theme));
    }
    if let Some(year) = collection.release_year {
        metadata_items.push(metadata_text_item(year.to_string(), &theme));
    }
    for quality in &collection.qualities {
        metadata_items.push(metadata_quality_item(*quality, &theme));
    }
    let metadata_row = metadata_items.into_iter().enumerate().fold(
        div().pt_0p5().flex().flex_wrap().items_center().gap_1p5(),
        |row, (idx, item)| {
            if idx > 0 {
                row.child(
                    div().h(px(15.)).flex().items_center().child(
                        div()
                            .size(px(3.0))
                            .rounded(RADIUS_FULL)
                            .bg(theme.text_muted),
                    ),
                )
                .child(item)
            } else {
                row.child(item)
            }
        },
    );

    // Cap inline snippet length proportionally to the available text width so
    // it never wraps past 4 lines and pushes the action buttons below the 236px cover.
    let avail_inline_w = (stage_w - stage_px * 2.0 - cover_size - hero_gap).clamp(240.0, 460.0);
    let max_snippet_chars = if compact_hero {
        260usize
    } else {
        ((avail_inline_w / 7.0) * 3.7).clamp(140.0, 240.0) as usize
    };
    let editorial_snippet: Option<Stateful<Div>> =
        collection.editorial_notes.as_ref().map(|notes| {
            let display_notes = if notes.chars().count() <= max_snippet_chars {
                notes.clone()
            } else {
                let prefix: String = notes.chars().take(max_snippet_chars).collect();
                let trimmed = match prefix.rfind(char::is_whitespace) {
                    Some(pos) if pos > max_snippet_chars / 2 => &prefix[..pos],
                    _ => prefix.as_str(),
                };
                format!("{}...", trimmed.trim_end_matches([' ', ',', '.']))
            };
            let notes_hover_st =
                window.use_keyed_state("editorial-snippet-hover-st", cx, |_, _| false);
            let notes_hovered = *notes_hover_st.read(cx);
            let notes_hover_t = spring(
                "editorial-snippet-hover",
                if notes_hovered { 1.0_f32 } else { 0.0 },
                ROW_HOVER_SPRING,
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            let snippet_color = theme
                .text_secondary
                .blend(theme.text_primary.alpha(0.88 * notes_hover_t));

            div()
                .id("editorial-snippet")
                .when(!compact_hero, |el| el.pt_2().max_w(px(460.)))
                .when(compact_hero, |el| el.w_full())
                .cursor_pointer()
                .text_size(px(12.5))
                .line_height(relative(1.48))
                .text_color(snippet_color)
                .on_hover(move |entered, _, cx| {
                    let entered = *entered;
                    notes_hover_st.update(cx, |h, cx| {
                        if *h != entered {
                            *h = entered;
                            cx.notify();
                        }
                    });
                })
                .on_click(cx.listener(|this, _, _, cx| this.toggle_notes_expanded(cx)))
                .child(display_notes)
        });
    let (inline_snippet, below_snippet) = if compact_hero {
        (None, editorial_snippet)
    } else {
        (editorial_snippet, None)
    };

    div()
        .flex_1()
        .h_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        // Full-height scrollable editorial stage: Hero + Tracklist scroll seamlessly
        // underneath the floating Liquid Glass top toolbar (no horizontal cutoff line).
        .child(
            div()
                .id("collection-scroll")
                .flex_1()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .px(px(stage_px))
                .pt(px(62.))
                .pb(px(110.))
                .flex()
                .flex_col()
                .gap_7()
                // Editorial Album / Playlist Hero: always keeps album details and action
                // buttons flush with the bottom of the cover; moves the description below
                // whenever stage_w < 680px so buttons never extend past the artwork.
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_3p5()
                        .child(
                            div()
                                .flex()
                                .items_start()
                                .gap(px(hero_gap))
                                .child(cover_image(cover, px(cover_size), px(14.), &theme, true))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .min_h(px(cover_size))
                                        .flex()
                                        .flex_col()
                                        .justify_end()
                                        .gap_1p5()
                                        .child(
                                            div()
                                                .font(display_font())
                                                .text_size(px(title_size))
                                                .line_height(relative(1.12))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(theme.text_primary)
                                                .child(collection.title.clone()),
                                        )
                                        .child({
                                            let subtitle = collection.subtitle.clone();
                                            let has_artist_page =
                                                app.library().artist_by_name(&subtitle).is_some();
                                            let artist_hover_st = window.use_keyed_state(
                                                "hero-artist-hover-st",
                                                cx,
                                                |_, _| false,
                                            );
                                            let artist_hovered = *artist_hover_st.read(cx);
                                            let artist_hover_t = spring(
                                                "hero-artist-hover",
                                                if artist_hovered && has_artist_page {
                                                    1.0_f32
                                                } else {
                                                    0.0
                                                },
                                                ROW_HOVER_SPRING,
                                                window,
                                                cx,
                                            )
                                            .clamp(0.0, 1.0);
                                            let artist_color = theme
                                                .accent_text
                                                .blend(theme.text_primary.alpha(0.28 * artist_hover_t));
                                            let click_name = subtitle.clone();

                                            div()
                                                .id("hero-artist-link")
                                                .flex()
                                                .items_center()
                                                .gap_1()
                                                .when(has_artist_page, |el| {
                                                    el.cursor_pointer()
                                                        .on_hover(move |entered, _, cx| {
                                                            let entered = *entered;
                                                            artist_hover_st.update(cx, |h, cx| {
                                                                if *h != entered {
                                                                    *h = entered;
                                                                    cx.notify();
                                                                }
                                                            });
                                                        })
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.open_artist_by_name(
                                                                    &click_name,
                                                                    cx,
                                                                );
                                                            },
                                                        ))
                                                })
                                                .child(
                                                    div()
                                                        .font(display_font())
                                                        .text_size(px(artist_size))
                                                        .line_height(relative(1.22))
                                                        .font_weight(FontWeight::NORMAL)
                                                        .text_color(artist_color)
                                                        .child(subtitle),
                                                )
                                                .when(has_artist_page && artist_hover_t > 0.02, |el| {
                                                    el.child(
                                                        div()
                                                            .ml(px(artist_hover_t * 2.0))
                                                            .opacity(artist_hover_t * 0.85)
                                                            .child(icon(
                                                                CortlandIcon::ChevronRight,
                                                                px(15.),
                                                                artist_color,
                                                            )),
                                                    )
                                                })
                                        })
                                        // Uniform normalized inline metadata row (genre, year, Dolby Atmos, Lossless)
                                        .child(metadata_row)
                                        .when_some(inline_snippet, |parent, snippet| {
                                            parent.child(snippet)
                                        })
                                        // Hero Liquid Glass action row: Shuffle, Play pill, Save (+)
                                        .child(
                                            div()
                                                .pt_3()
                                                .flex()
                                                .items_center()
                                                .gap_2p5()
                                                .child(
                                                    LiquidGlass::new(
                                                        "hero-shuffle",
                                                        GlassKind::Pill,
                                                        theme,
                                                    )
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
                                                        this.play_collection(cx)
                                                    }))
                                                    .child(icon(
                                                        CortlandIcon::Play,
                                                        px(14.5),
                                                        theme.primary_button_fg,
                                                    ))
                                                    .child("Play"),
                                                )
                                                .child(
                                                    LiquidGlass::new(
                                                        "hero-save",
                                                        GlassKind::Pill,
                                                        theme,
                                                    )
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
                        .when_some(below_snippet, |parent, snippet| parent.child(snippet)),
                )
                // Spring-animated tracklist
                .child(render_tracklist(
                    &filtered_tracks,
                    collection.kind,
                    &search_query,
                    app,
                    &theme,
                    cx,
                )),
        )
        // Progressive GPU scroll-edge blur + gentle dissolve at the top and bottom borders
        .child(scroll_edge_blur(
            true,
            backdrop.gradient_top.alpha(0.55),
            px(58.),
        ))
        .child(scroll_edge_blur(
            false,
            backdrop.gradient_bottom.alpha(0.62),
            px(92.),
        ))
        // Floating Liquid Glass top toolbar overlaid seamlessly above the scroll stage
        .child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .right_0()
                .px(px(stage_px))
                .pt(px(16.))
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
                            app,
                            search_placeholder,
                            search_w,
                            backdrop,
                            backdrop_id,
                            cx,
                        )),
                ),
        )
}

fn metadata_text_item(label: String, theme: &CortlandTheme) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(15.))
        .text_size(px(11.5))
        .line_height(px(15.))
        .font_weight(FontWeight::NORMAL)
        .text_color(theme.text_secondary)
        .child(label)
}

fn metadata_quality_item(quality: AudioQuality, theme: &CortlandTheme) -> Div {
    match quality {
        AudioQuality::DolbyAtmos => div().flex().items_center().h(px(15.)).child(icon_wh(
            CortlandIcon::DolbyAtmos,
            px(78.),
            px(12.6),
            theme.text_secondary,
        )),
        AudioQuality::LossyStereo | AudioQuality::DolbyAudio => {
            metadata_text_item(quality.badge_label().into(), theme)
        }
        AudioQuality::Lossless { .. }
        | AudioQuality::HiResLossless { .. }
        | AudioQuality::Aac256 => div()
            .flex()
            .items_center()
            .h(px(15.))
            .gap_1()
            .text_size(px(11.5))
            .line_height(px(15.))
            .font_weight(FontWeight::NORMAL)
            .text_color(theme.text_secondary)
            .child(icon_wh(
                CortlandIcon::LosslessWave,
                px(15.5),
                px(10.5),
                theme.text_secondary,
            ))
            .child(quality.badge_label()),
    }
}

fn render_search_pill(
    app: &CortlandApp,
    placeholder: &'static str,
    width: f32,
    backdrop: crate::artwork::BackdropAsset,
    backdrop_id: u64,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let query = app.search_query();
    let focused = app.search_focused();
    let theme = app.theme();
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

    LiquidGlass::new("search-pill", GlassKind::Pill, theme)
        .active(focused)
        .glass_size(width, 34.0)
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

    let waveform_gradient = app.active_backdrop().0.waveform_gradient;
    let rows: Vec<SpringTrackRow> = tracks
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            let is_current = playback.current_track_id.as_deref() == Some(track.id.as_str());
            let is_playing = is_current && playback.is_playing;
            let is_fav = app.is_track_favorited(&track.id);
            let track_id_play = track.id.clone();
            let track_id_fav = track.id.clone();

            SpringTrackRow {
                track: track.clone(),
                kind,
                is_current,
                is_playing,
                is_fav,
                show_divider: idx + 1 < tracks.len(),
                theme,
                waveform_gradient,
                on_play: Box::new(cx.listener(move |this, _, _, cx| {
                    this.play_or_toggle_track(&track_id_play, cx);
                })),
                on_fav: Box::new(cx.listener(move |this, _, _, cx| {
                    cx.stop_propagation();
                    this.toggle_favorite_track(&track_id_fav, cx);
                })),
            }
        })
        .collect();

    let total_secs: u64 = tracks.iter().map(|t| t.duration.as_secs()).sum();
    let summary_text = format_collection_summary(tracks.len(), total_secs);

    div().flex().flex_col().children(rows).child(
        div()
            .pt_4()
            .pl(px(40.))
            .text_size(px(12.5))
            .text_color(theme.text_muted)
            .child(summary_text),
    )
}

fn format_collection_summary(count: usize, total_secs: u64) -> String {
    let song_word = if count == 1 { "song" } else { "songs" };
    let total_mins = (total_secs + 30) / 60;
    let runtime = if total_mins >= 60 {
        let hrs = total_mins / 60;
        let rem_mins = total_mins % 60;
        let hr_word = if hrs == 1 { "hour" } else { "hours" };
        if rem_mins == 0 {
            format!("{hrs} {hr_word}")
        } else {
            let min_word = if rem_mins == 1 { "minute" } else { "minutes" };
            format!("{hrs} {hr_word}, {rem_mins} {min_word}")
        }
    } else {
        let mins = total_mins.max(1);
        let min_word = if mins == 1 { "minute" } else { "minutes" };
        format!("{mins} {min_word}")
    };
    format!("{count} {song_word}, {runtime}")
}

/// Spring-animated Liquid Glass modal sheet displaying the full album editorial
/// notes without shifting the hero layout or tracklist underneath.
pub fn render_editorial_sheet(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let open_t = spring(
        "editorial-sheet-open",
        if app.notes_expanded() { 1.0_f32 } else { 0.0 },
        Spring::new(Duration::from_millis(260)).with_damping(0.84),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    if open_t < 0.01 {
        return div().into_any_element();
    }

    let theme = app.theme();
    let collection = app.active_collection().clone();
    let cover = app.cover_for(&collection.id);
    let notes = collection.editorial_notes.clone().unwrap_or_default();
    let total_secs: u64 = collection.tracks.iter().map(|t| t.duration.as_secs()).sum();
    let summary = format_collection_summary(collection.tracks.len(), total_secs);
    let release_label = collection
        .release_date
        .clone()
        .or_else(|| collection.release_year.map(|y| y.to_string()));

    let slide_y = (1.0 - open_t) * 20.0;
    let sheet_bg = theme.glass_dock.alpha(1.0);

    div()
        .id("editorial-sheet-scrim")
        .absolute()
        .inset_0()
        .occlude()
        .bg(hsla(0., 0., 0., 0.52 * open_t))
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .on_click(cx.listener(|this, _, _, cx| this.close_notes(cx)))
        .child(
            div()
                .id("editorial-sheet-card")
                .relative()
                .w(px(660.))
                .max_w_full()
                .mt(px(slide_y))
                .opacity(open_t)
                .rounded(px(24.))
                .bg(sheet_bg)
                .border_1()
                .border_color(theme.glass_dock_border)
                .shadow(vec![
                    BoxShadow::new(Pixels::ZERO, px(24.), hsla(0., 0., 0., 0.50))
                        .blur_radius(px(58.)),
                ])
                .p_7()
                .flex()
                .items_start()
                .gap_7()
                .on_click(|_, _, cx| cx.stop_propagation())
                // Left column: large squircle cover + album title, artist, genre, full release date & runtime
                .child(
                    div()
                        .w(px(204.))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .gap_3p5()
                        .child(cover_image(cover, px(196.), px(14.), &theme, true))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .child(
                                    div()
                                        .font(display_font())
                                        .text_size(px(20.))
                                        .line_height(relative(1.15))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text_primary)
                                        .child(collection.title),
                                )
                                .child(
                                    div()
                                        .text_size(px(14.))
                                        .text_color(theme.text_secondary)
                                        .child(collection.subtitle),
                                )
                                .child(
                                    div()
                                        .pt_2()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .when_some(collection.genre, |el, genre| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.text_muted)
                                                    .child(genre),
                                            )
                                        })
                                        .when_some(release_label, |el, date| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(theme.text_muted)
                                                    .child(date),
                                            )
                                        })
                                        .child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.text_muted)
                                                .child(summary),
                                        ),
                                ),
                        ),
                )
                // Right column: full description aligned cleanly with the album cover
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pr_7()
                        .text_size(px(14.5))
                        .line_height(relative(1.68))
                        .text_color(theme.text_primary.alpha(0.88))
                        .child(notes),
                )
                .child(
                    div()
                        .absolute()
                        .top_4()
                        .right_4()
                        .child(SpringIconButton::new(
                            "editorial-sheet-close",
                            CortlandIcon::Close,
                            30.0,
                            14.0,
                            false,
                            theme.text_secondary,
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.close_notes(cx)),
                        )),
                ),
        )
        .into_any_element()
}

#[derive(Default, Clone, Copy)]
struct TrackRowInteract {
    row_hovered: bool,
    heart_hovered: bool,
    heart_pressed: bool,
}

/// Spring-animated track row:
/// - Smooth spring row hover highlight & selected/active accent surface transition
/// - Track number smoothly swaps to sculpted Play glyph on row hover
/// - Favorite heart smoothly fades & scales into hollow outline on row hover,
///   blooms on direct heart hover, pops with damped overshoot into filled accent
///   heart on favorite, and remains completely hidden at rest when unfavorited.
#[derive(IntoElement)]
struct SpringTrackRow {
    track: Track,
    kind: CollectionKind,
    is_current: bool,
    is_playing: bool,
    is_fav: bool,
    show_divider: bool,
    theme: CortlandTheme,
    waveform_gradient: [(Hsla, Hsla); 6],
    on_play: ClickHandler,
    on_fav: ClickHandler,
}

impl RenderOnce for SpringTrackRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let track_key = SharedString::from(self.track.id.clone());
        let interact = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("tr-state-{}", self.track.id))),
            cx,
            |_, _| TrackRowInteract::default(),
        );
        let snap = *interact.read(cx);

        let row_hover_t = spring(
            ("tr-hover", track_key.clone()),
            if snap.row_hovered { 1.0_f32 } else { 0.0 },
            ROW_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("tr-active", track_key.clone()),
            if self.is_current { 1.0_f32 } else { 0.0 },
            ROW_ACTIVE_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let heart_vis_t = spring(
            ("tr-hvis", track_key.clone()),
            if self.is_fav {
                1.0_f32
            } else if snap.row_hovered {
                0.78
            } else {
                0.0
            },
            HEART_FADE_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let heart_hover_t = spring(
            ("tr-hhover", track_key.clone()),
            if snap.heart_hovered { 1.0_f32 } else { 0.0 },
            HEART_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.2);
        let heart_press_t = spring(
            ("tr-hpress", track_key.clone()),
            if snap.heart_pressed { 1.0_f32 } else { 0.0 },
            HEART_PRESS_SPRING,
            window,
            cx,
        );
        let heart_pop_t = spring(
            ("tr-hpop", track_key),
            if self.is_fav { 1.0_f32 } else { 0.0 },
            HEART_POP_SPRING,
            window,
            cx,
        );

        let theme = self.theme;
        // Whisper-subtle luminous hover breath instead of a heavy grey row bar;
        // active track keeps its soft album-accent tint.
        let subtle_hover = theme
            .row_hover
            .alpha(theme.row_hover.a * 0.32 * row_hover_t * (1.0 - active_t * 0.7));
        let row_bg = subtle_hover.blend(theme.row_active.alpha(theme.row_active.a * active_t));

        // Spring-animated icon transitions inside the 22px status slot:
        // Track number ↔ Play ↔ Live Animated Waveform ↔ Pause
        let show_pause = self.is_playing && snap.row_hovered;
        let show_wave = self.is_playing && !snap.row_hovered;
        let show_play = !self.is_playing && (self.is_current || snap.row_hovered);
        let show_num = !self.is_playing && !self.is_current && !snap.row_hovered;

        let morph_spring = Spring::new(Duration::from_millis(220)).with_damping(0.64);
        let pause_t = spring(
            ("tr-pause", self.track.id.clone()),
            if show_pause { 1.0_f32 } else { 0.0 },
            morph_spring,
            window,
            cx,
        );
        let wave_t = spring(
            ("tr-wave", self.track.id.clone()),
            if show_wave { 1.0_f32 } else { 0.0 },
            morph_spring,
            window,
            cx,
        );
        let play_t = spring(
            ("tr-play", self.track.id.clone()),
            if show_play { 1.0_f32 } else { 0.0 },
            morph_spring,
            window,
            cx,
        );
        let num_t = spring(
            ("tr-num", self.track.id.clone()),
            if show_num { 1.0_f32 } else { 0.0 },
            Spring::new(Duration::from_millis(160)).with_damping(0.88),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        // Heart size: springs smoothly in on row hover, blooms on direct hover, dips on press,
        // and bounces with overshoot when toggled into favorited state.
        let pop_burst = (heart_pop_t - 1.0).max(0.0) * 6.0;
        let base_heart = if self.is_fav {
            14.0 + pop_burst
        } else {
            11.5 + heart_vis_t * 2.2
        };
        let heart_size = (base_heart + heart_hover_t * 1.8 - heart_press_t * 2.2).clamp(10.0, 18.5);
        let heart_opacity = if self.is_fav {
            1.0
        } else {
            (heart_vis_t + heart_hover_t * 0.25).clamp(0.0, 1.0)
        };
        let heart_color = if self.is_fav {
            theme.accent_text
        } else if snap.heart_hovered {
            theme.accent_text.alpha(0.92)
        } else {
            theme.text_secondary
        };

        let title_nudge = row_hover_t * (1.0 - active_t * 0.5) * 1.5;

        let row_hover_st = interact.clone();
        let heart_hover_st = interact.clone();
        let heart_down_st = interact.clone();
        let heart_up_st = interact.clone();
        let heart_up_out_st = interact;

        div()
            .id(SharedString::from(format!("track-row-{}", self.track.id)))
            .h(px(44.))
            .px_2p5()
            .rounded(px(10.))
            .bg(row_bg)
            .flex()
            .items_center()
            .gap_2p5()
            .cursor_pointer()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                row_hover_st.update(cx, |s, cx| {
                    if s.row_hovered != entered {
                        s.row_hovered = entered;
                        if !entered {
                            s.heart_hovered = false;
                            s.heart_pressed = false;
                        }
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_play)
            // Subtle popularity dot (retained even when the song is active)
            .child(
                div()
                    .w(px(8.))
                    .flex()
                    .justify_center()
                    .when(self.track.is_popular, |el| {
                        el.child(
                            div()
                                .size(px(4.0))
                                .rounded(RADIUS_FULL)
                                .bg(theme.text_muted.alpha(0.55 + row_hover_t * 0.25)),
                        )
                    }),
            )
            // Track number smoothly morphing into sculpted Play, live Animated Waveform, or Pause
            .child(
                div()
                    .relative()
                    .w(px(22.))
                    .h(px(22.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(num_t > 0.02, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(num_t)
                                .font(tabular_sans_font())
                                .text_size(px(13.))
                                .text_color(theme.text_muted)
                                .child(self.track.number.to_string()),
                        )
                    })
                    .when(play_t > 0.02, |el| {
                        let sz = (12.2 * (0.62 + play_t.max(0.0) * 0.38)).clamp(7.0, 15.0);
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .pl(px(1.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(play_t.clamp(0.0, 1.0))
                                .child(icon(
                                    CortlandIcon::Play,
                                    px(sz),
                                    theme.text_primary.alpha(0.94),
                                )),
                        )
                    })
                    .when(wave_t > 0.02, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(wave_t.clamp(0.0, 1.0))
                                .child(AnimatedWaveform::new(
                                    SharedString::from(format!("wave-{}", self.track.id)),
                                    self.is_playing,
                                    theme.reduce_motion,
                                    self.waveform_gradient,
                                )),
                        )
                    })
                    .when(pause_t > 0.02, |el| {
                        let sz = (13.0 * (0.62 + pause_t.max(0.0) * 0.38)).clamp(7.0, 16.0);
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(pause_t.clamp(0.0, 1.0))
                                .child(icon(
                                    CortlandIcon::Pause,
                                    px(sz),
                                    theme.text_primary.alpha(0.94),
                                )),
                        )
                    }),
            )
            // Inner content with whisper-faint inset bottom hairline (kept intact on hover)
            .child(
                div()
                    .flex_1()
                    .h_full()
                    .min_w_0()
                    .when(self.show_divider, |el| {
                        el.border_b_1().border_color(theme.row_divider)
                    })
                    .flex()
                    .items_center()
                    .gap_3()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .pl(px(title_nudge))
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .text_size(px(13.5))
                                            .font_weight(if self.is_current {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::NORMAL
                                            })
                                            .text_color(if self.is_current {
                                                theme.text_primary
                                            } else {
                                                theme.text_primary.alpha(0.86 + row_hover_t * 0.14)
                                            })
                                            .whitespace_nowrap()
                                            .child(self.track.title.clone()),
                                    )
                                    .when(self.track.explicit, |el| {
                                        el.child(
                                            div()
                                                .size(px(13.))
                                                .rounded(px(2.5))
                                                .bg(theme.explicit_badge_bg)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.0))
                                                .line_height(px(9.0))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme.explicit_badge_fg)
                                                .child("E"),
                                        )
                                    }),
                            )
                            .when(self.kind == CollectionKind::Playlist, |el| {
                                el.child(
                                    div()
                                        .text_size(px(11.5))
                                        .text_color(theme.text_secondary)
                                        .whitespace_nowrap()
                                        .child(format!(
                                            "{} — {}",
                                            self.track.artist, self.track.album
                                        )),
                                )
                            }),
                    )
                    // Spring-animated Favorite Heart: filled when favorited, hollow on hover, invisible at rest
                    .child(
                        div()
                            .id(SharedString::from(format!("fav-{}", self.track.id)))
                            .size(px(28.))
                            .rounded(RADIUS_FULL)
                            .bg(theme.row_hover.alpha(theme.row_hover.a * heart_hover_t))
                            .opacity(heart_opacity)
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_hover(move |entered, _, cx| {
                                let entered = *entered;
                                heart_hover_st.update(cx, |s, cx| {
                                    if s.heart_hovered != entered {
                                        s.heart_hovered = entered;
                                        cx.notify();
                                    }
                                });
                            })
                            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                                heart_down_st.update(cx, |s, cx| {
                                    s.heart_pressed = true;
                                    cx.notify();
                                });
                            })
                            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                                heart_up_st.update(cx, |s, cx| {
                                    s.heart_pressed = false;
                                    cx.notify();
                                });
                            })
                            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                                heart_up_out_st.update(cx, |s, cx| {
                                    s.heart_pressed = false;
                                    cx.notify();
                                });
                            })
                            .on_click(self.on_fav)
                            .child(icon(
                                if self.is_fav {
                                    CortlandIcon::HeartFilled
                                } else {
                                    CortlandIcon::HeartOutline
                                },
                                px(heart_size),
                                heart_color,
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
                            .child(format_duration(self.track.duration.as_secs())),
                    ),
            )
    }
}
