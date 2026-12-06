use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{AnimatedWaveform, SpringIconButton, cover_image, icon},
        liquid_glass::{GlassKind, LiquidGlass, scroll_edge_blur, scroll_edge_blur_x},
    },
    theme::{CortlandTheme, RADIUS_FULL, ViewportMetrics, display_font, tabular_sans_font},
};
use cortland_core::{ArtistReleaseSummary, ArtistTopSong};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{
    sync::Arc,
    time::{Duration, Instant},
};

const ROW_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const CARD_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(200)).with_damping(0.80);
const SHEET_SPRING: Spring = Spring::new(Duration::from_millis(280)).with_damping(0.84);
const CONTROLS_VIS_SPRING: Spring = Spring::new(Duration::from_millis(200)).with_damping(0.88);
const HORIZ_SCROLL_DURATION: Duration = Duration::from_millis(320);

#[derive(Clone, Copy)]
struct SmoothScrollAnim {
    start_x: f32,
    target_x: f32,
    started_at: Instant,
}

fn tick_smooth_scroll(
    handle: &ScrollHandle,
    anim_state: &Entity<Option<SmoothScrollAnim>>,
    reduce_motion: bool,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(anim) = *anim_state.read(cx) else {
        return;
    };
    let cur = handle.offset();
    let max_x = f32::from(handle.max_offset().x).max(0.0);
    let clamped_target = anim.target_x.clamp(-max_x, 0.0);
    let elapsed = anim.started_at.elapsed().as_secs_f32();
    let raw_t = if reduce_motion {
        1.0
    } else {
        (elapsed / HORIZ_SCROLL_DURATION.as_secs_f32()).clamp(0.0, 1.0)
    };
    // Smooth quintic ease-out (crisp initial launch, soft Apple-style settle)
    let eased = 1.0 - (1.0 - raw_t).powi(4);
    let next_x = anim.start_x + (clamped_target - anim.start_x) * eased;
    handle.set_offset(point(px(next_x), cur.y));

    if raw_t >= 1.0 || (next_x - clamped_target).abs() < 0.35 {
        handle.set_offset(point(px(clamped_target), cur.y));
        anim_state.update(cx, |a, _| *a = None);
    } else {
        window.request_animation_frame();
    }
}

fn start_smooth_scroll_by(
    handle: &ScrollHandle,
    anim_state: &Entity<Option<SmoothScrollAnim>>,
    delta_px: f32,
    cx: &mut App,
) {
    let cur_x = f32::from(handle.offset().x);
    let max_x = f32::from(handle.max_offset().x).max(0.0);
    if max_x <= 1.0 {
        return;
    }
    let base_x = anim_state.read(cx).map_or(cur_x, |a| a.target_x);
    let target_x = (base_x - delta_px).clamp(-max_x, 0.0);
    if (target_x - cur_x).abs() < 0.5 {
        return;
    }
    anim_state.update(cx, |a, _| {
        *a = Some(SmoothScrollAnim {
            start_x: cur_x,
            target_x,
            started_at: Instant::now(),
        });
    });
    cx.refresh_windows();
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub fn render_artist_stage(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let artist = app.active_artist().clone();
    let portrait = app.artist_portrait(&artist.portrait_id);
    let is_fav_artist = app.is_artist_favorited(&artist.id);
    let playback = app.playback_state();
    let metrics = ViewportMetrics::from_window(window, app.companion_open());
    let stage_w = metrics.stage_w;

    let stage_px = if stage_w < 600.0 { 18.0_f32 } else { 32.0_f32 };
    let compact_stage = stage_w < 760.0;
    let narrow_stage = stage_w < 560.0;

    let hero_h = if narrow_stage {
        268.0_f32
    } else if compact_stage {
        304.0_f32
    } else {
        352.0_f32
    };
    let portrait_w = if narrow_stage {
        320.0_f32
    } else if compact_stage {
        400.0_f32
    } else {
        500.0_f32
    };
    let portrait_h = (portrait_w * (640.0 / 800.0)).min(hero_h);
    let name_size = if narrow_stage {
        34.0_f32
    } else if compact_stage {
        42.0_f32
    } else {
        50.0_f32
    };

    let top_songs_scroll = window
        .use_keyed_state("artist-top-songs-scroll-handle", cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let top_songs_anim = window.use_keyed_state("artist-top-songs-scroll-anim", cx, |_, _| None);
    let albums_scroll = window
        .use_keyed_state("artist-albums-scroll-handle", cx, |_, _| {
            ScrollHandle::new()
        })
        .read(cx)
        .clone();
    let albums_anim = window.use_keyed_state("artist-albums-scroll-anim", cx, |_, _| None);

    let reduce_motion = theme.reduce_motion || cx.reduce_motion();
    tick_smooth_scroll(
        &top_songs_scroll,
        &top_songs_anim,
        reduce_motion,
        window,
        cx,
    );
    tick_smooth_scroll(&albums_scroll, &albums_anim, reduce_motion, window, cx);

    let top_col_w = if narrow_stage { 268.0_f32 } else { 304.0_f32 };
    let top_col_gap = 20.0_f32;
    let top_columns: Vec<Vec<ArtistTopSong>> = artist
        .top_songs
        .chunks(3)
        .map(<[ArtistTopSong]>::to_vec)
        .collect();

    let meta_line = match (&artist.genre, &artist.origin) {
        (Some(genre), Some(origin)) => format!("{genre} · {origin}"),
        (Some(genre), None) => genre.clone(),
        (None, Some(origin)) => origin.clone(),
        (None, None) => String::new(),
    };

    // Consistent natural editorial album card size so cards never squish or wrap;
    // extra albums peek cleanly off the right edge and side-scroll smoothly.
    let card_gap = 18.0_f32;
    let album_card_w = if narrow_stage { 148.0_f32 } else { 174.0_f32 };

    let latest_section = artist.latest_release.clone().map(|latest| {
        let cover = app.cover_for(&latest.id);
        let is_saved = app.is_collection_saved(&latest.id);
        let target_collection = latest.collection_id.clone();
        let save_id = latest.id.clone();

        div()
            .when(!compact_stage, |el| el.w(px(292.)).flex_none())
            .when(compact_stage, |el| el.w_full())
            .flex()
            .flex_col()
            .gap_3p5()
            .child(section_heading("Latest Release", &theme))
            .child(SpringLatestReleaseCard::new(
                latest,
                cover,
                is_saved,
                theme,
                backdrop.clone(),
                backdrop_id,
                cx.listener(move |this, _, _, cx| {
                    if let Some(cid) = &target_collection {
                        this.select_collection(cid, cx);
                    }
                }),
                cx.listener(move |this, _, _, cx| {
                    this.toggle_save_by_id(&save_id, cx);
                }),
            ))
    });

    let top_off_x = f32::from(top_songs_scroll.offset().x);
    let top_max_x = f32::from(top_songs_scroll.max_offset().x).max(0.0);
    let top_overflows = top_max_x > 1.0;
    let top_controls_t = spring(
        "artist-top-controls-vis",
        if top_overflows { 1.0_f32 } else { 0.0 },
        CONTROLS_VIS_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let top_can_prev = top_overflows && top_off_x < -1.0;
    let top_can_next = top_overflows && top_off_x > -(top_max_x - 1.0);
    let top_prev_handle = top_songs_scroll.clone();
    let top_next_handle = top_songs_scroll.clone();
    let top_prev_anim = top_songs_anim.clone();
    let top_next_anim = top_songs_anim;
    let top_step = top_col_w + top_col_gap;

    let top_songs_section = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_3p5()
        .child(
            div()
                .pr(px(stage_px))
                .flex()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(section_heading("Top Songs", &theme))
                        .child(icon(CortlandIcon::ChevronRight, px(16.), theme.text_muted)),
                )
                .when(top_controls_t > 0.02, |el| {
                    el.child(
                        div()
                            .opacity(top_controls_t)
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .child(SpringIconButton::new(
                                "artist-top-prev",
                                CortlandIcon::ChevronLeft,
                                28.0,
                                14.0,
                                false,
                                if top_can_prev {
                                    theme.text_primary.alpha(0.90)
                                } else {
                                    theme.text_muted.alpha(0.45)
                                },
                                theme.accent_soft,
                                theme.row_hover,
                                move |_, _, cx| {
                                    start_smooth_scroll_by(
                                        &top_prev_handle,
                                        &top_prev_anim,
                                        -top_step,
                                        cx,
                                    );
                                },
                            ))
                            .child(SpringIconButton::new(
                                "artist-top-next",
                                CortlandIcon::ChevronRight,
                                28.0,
                                14.0,
                                false,
                                if top_can_next {
                                    theme.text_primary.alpha(0.90)
                                } else {
                                    theme.text_muted.alpha(0.45)
                                },
                                theme.accent_soft,
                                theme.row_hover,
                                move |_, _, cx| {
                                    start_smooth_scroll_by(
                                        &top_next_handle,
                                        &top_next_anim,
                                        top_step,
                                        cx,
                                    );
                                },
                            )),
                    )
                }),
        )
        .child(
            div()
                .relative()
                .w_full()
                .min_w_0()
                .child(
                    div()
                        .id("artist-top-songs-scroll")
                        .w_full()
                        .min_w_0()
                        .overflow_x_scroll()
                        .restrict_scroll_to_axis()
                        .track_scroll(&top_songs_scroll)
                        .flex()
                        .items_start()
                        .gap(px(top_col_gap))
                        .children(top_columns.into_iter().map(|col| {
                            let count = col.len();
                            div()
                                .w(px(top_col_w))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .children(col.into_iter().enumerate().map(|(idx, song)| {
                                    render_top_song_row(
                                        song,
                                        idx + 1 < count,
                                        app,
                                        &theme,
                                        &backdrop,
                                        cx,
                                    )
                                }))
                        }))
                        .child(div().flex_none().w(px(stage_px - top_col_gap).max(px(1.)))),
                )
                .when(top_can_prev, |el| {
                    el.child(scroll_edge_blur_x(
                        true,
                        backdrop.gradient_top,
                        backdrop.gradient_bottom,
                        px(36.),
                    ))
                })
                .when(top_can_next, |el| {
                    el.child(scroll_edge_blur_x(
                        false,
                        backdrop.gradient_top,
                        backdrop.gradient_bottom,
                        px(48.),
                    ))
                }),
        );

    let albums_off_x = f32::from(albums_scroll.offset().x);
    let albums_max_x = f32::from(albums_scroll.max_offset().x).max(0.0);
    let albums_overflows = albums_max_x > 1.0;
    let albums_controls_t = spring(
        "artist-albums-controls-vis",
        if albums_overflows { 1.0_f32 } else { 0.0 },
        CONTROLS_VIS_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let albums_can_prev = albums_overflows && albums_off_x < -1.0;
    let albums_can_next = albums_overflows && albums_off_x > -(albums_max_x - 1.0);
    let albums_prev_handle = albums_scroll.clone();
    let albums_next_handle = albums_scroll.clone();
    let albums_prev_anim = albums_anim.clone();
    let albums_next_anim = albums_anim;
    let albums_step = (album_card_w + card_gap) * 2.0;

    div()
        .flex_1()
        .min_w_0()
        .h_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(
            div()
                .id("artist-scroll")
                .flex_1()
                .w_full()
                .min_w_0()
                .overflow_y_scroll()
                .restrict_scroll_to_axis()
                .pb(px(112.))
                .flex()
                .flex_col()
                .gap_8()
                // Atmospheric Editorial Portrait Hero:
                // Full-bleed stage where the edge-feathered studio portrait sits organically
                // on the right/upper plane melting smoothly into the portrait-derived GPU
                // ambient canvas, while the artist identity and Liquid Glass actions anchor
                // cleanly on the left.
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_h(px(hero_h))
                        .when_some(portrait, |hero, portrait_img| {
                            hero.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .w(px(portrait_w))
                                    .h(px(portrait_h))
                                    .child(
                                        img(portrait_img)
                                            .size_full()
                                            .object_fit(ObjectFit::Cover),
                                    ),
                            )
                        })
                        .child(
                            div()
                                .relative()
                                .px(px(stage_px))
                                .pt(px(82.))
                                .pb(px(12.))
                                .min_h(px(hero_h))
                                .flex()
                                .flex_col()
                                .justify_end()
                                .gap_3()
                                .when(artist.has_upcoming_concerts, |el| {
                                    el.child(
                                        div().flex().child(
                                            LiquidGlass::new(
                                                "artist-concerts-pill",
                                                GlassKind::Pill,
                                                theme,
                                            )
                                            .glass_size(154.0, 28.0)
                                            .backdrop(backdrop.clone(), backdrop_id)
                                            .px_3()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .gap_1p5()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_artist_bio(cx)
                                            }))
                                            .child(icon(
                                                CortlandIcon::Calendar,
                                                px(12.5),
                                                theme.accent_text,
                                            ))
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.text_primary.alpha(0.92))
                                                    .child("Upcoming Concerts"),
                                            ),
                                        ),
                                    )
                                })
                                .child(
                                    div()
                                        .max_w(px(520.))
                                        .font(display_font())
                                        .text_size(px(name_size))
                                        .line_height(relative(1.06))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme.text_primary)
                                        .child(artist.name.clone()),
                                )
                                .when(!meta_line.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_secondary)
                                            .child(meta_line),
                                    )
                                })
                                .child(
                                    div()
                                        .pt_1p5()
                                        .flex()
                                        .items_center()
                                        .gap_2p5()
                                        .child(
                                            LiquidGlass::new(
                                                "artist-hero-play",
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
                                                this.play_artist_top_songs(cx)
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
                                                "artist-hero-info",
                                                GlassKind::Pill,
                                                theme,
                                            )
                                            .glass_circle(38.0)
                                            .backdrop(backdrop.clone(), backdrop_id)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_artist_bio(cx)
                                            }))
                                            .child(icon(
                                                CortlandIcon::Info,
                                                px(16.),
                                                theme.text_primary.alpha(0.92),
                                            )),
                                        )
                                        .child(
                                            LiquidGlass::new(
                                                "artist-hero-star",
                                                GlassKind::Pill,
                                                theme,
                                            )
                                            .active(is_fav_artist)
                                            .glass_circle(38.0)
                                            .backdrop(backdrop.clone(), backdrop_id)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.toggle_favorite_artist(cx)
                                            }))
                                            .child(icon(
                                                if is_fav_artist {
                                                    CortlandIcon::StarFilled
                                                } else {
                                                    CortlandIcon::Star
                                                },
                                                px(16.),
                                                if is_fav_artist {
                                                    theme.accent_text
                                                } else {
                                                    theme.text_primary.alpha(0.92)
                                                },
                                            )),
                                        ),
                                ),
                        ),
                )
                // Latest Release + horizontally scrollable Top Songs band
                // (Top Songs bleeds cleanly to the right edge so extra columns peek in)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .pl(px(stage_px))
                        .flex()
                        .when(compact_stage, |el| el.flex_col().gap_7())
                        .when(!compact_stage, |el| el.items_start().gap_8())
                        .when_some(latest_section, |parent, latest| {
                            parent.child(
                                div()
                                    .when(compact_stage, |el| el.pr(px(stage_px)))
                                    .child(latest),
                            )
                        })
                        .child(top_songs_section),
                )
                // Albums horizontal side-scroll shelf (bleeds cleanly to right edge)
                .child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(
                            div()
                                .px(px(stage_px))
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(section_heading("Albums", &theme))
                                .when(albums_controls_t > 0.02, |el| {
                                    el.child(
                                        div()
                                            .opacity(albums_controls_t)
                                            .flex()
                                            .items_center()
                                            .gap_1p5()
                                            .child(SpringIconButton::new(
                                                "artist-albums-prev",
                                                CortlandIcon::ChevronLeft,
                                                28.0,
                                                14.0,
                                                false,
                                                if albums_can_prev {
                                                    theme.text_primary.alpha(0.90)
                                                } else {
                                                    theme.text_muted.alpha(0.45)
                                                },
                                                theme.accent_soft,
                                                theme.row_hover,
                                                move |_, _, cx| {
                                                    start_smooth_scroll_by(
                                                        &albums_prev_handle,
                                                        &albums_prev_anim,
                                                        -albums_step,
                                                        cx,
                                                    );
                                                },
                                            ))
                                            .child(SpringIconButton::new(
                                                "artist-albums-next",
                                                CortlandIcon::ChevronRight,
                                                28.0,
                                                14.0,
                                                false,
                                                if albums_can_next {
                                                    theme.text_primary.alpha(0.90)
                                                } else {
                                                    theme.text_muted.alpha(0.45)
                                                },
                                                theme.accent_soft,
                                                theme.row_hover,
                                                move |_, _, cx| {
                                                    start_smooth_scroll_by(
                                                        &albums_next_handle,
                                                        &albums_next_anim,
                                                        albums_step,
                                                        cx,
                                                    );
                                                },
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .relative()
                                .w_full()
                                .min_w_0()
                                .child(
                                    div()
                                        .id("artist-albums-scroll")
                                        .w_full()
                                        .min_w_0()
                                        .overflow_x_scroll()
                                        .restrict_scroll_to_axis()
                                        .track_scroll(&albums_scroll)
                                        .pl(px(stage_px))
                                        .pt(px(18.))
                                        .pb(px(18.))
                                        .flex()
                                        .items_start()
                                        .gap(px(card_gap))
                                        .children(artist.albums.into_iter().map(|album| {
                                            let cover = app.cover_for(&album.id);
                                            let target_collection = album.collection_id.clone();
                                            let is_active_playing = playback
                                                .current_track_id
                                                .as_deref()
                                                .is_some_and(|tid| {
                                                    tid.starts_with(&format!("{}-", album.id))
                                                });
                                            SpringAlbumCard::new(
                                                album,
                                                cover,
                                                album_card_w,
                                                is_active_playing,
                                                theme,
                                                cx.listener(move |this, _, _, cx| {
                                                    if let Some(cid) = &target_collection {
                                                        this.select_collection(cid, cx);
                                                    }
                                                }),
                                            )
                                        }))
                                        .child(
                                            div().flex_none().w(px(stage_px - card_gap).max(px(1.))),
                                        ),
                                )
                                .when(albums_can_prev, |el| {
                                    el.child(scroll_edge_blur_x(
                                        true,
                                        backdrop.gradient_top,
                                        backdrop.gradient_bottom,
                                        px(38.),
                                    ))
                                })
                                .when(albums_can_next, |el| {
                                    el.child(scroll_edge_blur_x(
                                        false,
                                        backdrop.gradient_top,
                                        backdrop.gradient_bottom,
                                        px(52.),
                                    ))
                                }),
                        ),
                ),
        )
        // Progressive GPU scroll-edge blur + dissolve at top and bottom borders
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
        // Floating Liquid Glass top toolbar overlaid seamlessly above the portrait stage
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
                    LiquidGlass::new("artist-toolbar-back", GlassKind::Pill, theme)
                        .glass_circle(34.0)
                        .backdrop(backdrop.clone(), backdrop_id)
                        .flex()
                        .items_center()
                        .justify_center()
                        .on_click(cx.listener(|this, _, _, cx| this.navigate_back(cx)))
                        .child(icon(
                            CortlandIcon::ChevronLeft,
                            px(15.5),
                            theme.text_primary.alpha(0.92),
                        )),
                )
                .child(
                    LiquidGlass::new("artist-toolbar-actions", GlassKind::Pill, theme)
                        .glass_size(68.0, 34.0)
                        .backdrop(backdrop, backdrop_id)
                        .px_1()
                        .flex()
                        .items_center()
                        .justify_around()
                        .child(SpringIconButton::new(
                            "artist-toolbar-share",
                            CortlandIcon::Share,
                            26.0,
                            14.0,
                            false,
                            theme.text_primary.alpha(0.88),
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_artist_bio(cx)),
                        ))
                        .child(SpringIconButton::new(
                            "artist-toolbar-more",
                            CortlandIcon::Ellipsis,
                            26.0,
                            14.0,
                            false,
                            theme.text_primary.alpha(0.88),
                            theme.accent_soft,
                            theme.row_hover,
                            cx.listener(|this, _, _, cx| this.toggle_appearance(cx)),
                        )),
                ),
        )
}

pub fn render_artist_bio_sheet(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let open = app.artist_bio_open();
    let open_t = spring(
        "artist-bio-sheet-open",
        if open { 1.0_f32 } else { 0.0 },
        SHEET_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    if !open && open_t < 0.01 {
        return div().into_any_element();
    }

    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let artist = app.active_artist().clone();
    let portrait = app.cover_for(&artist.portrait_id);
    let translate_y = (1.0 - open_t) * 18.0;

    div()
        .id("artist-bio-backdrop")
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(hsla(0., 0., 0., 0.54 * open_t))
        .on_click(cx.listener(|this, _, _, cx| this.close_artist_bio(cx)))
        .child(
            div()
                .id("artist-bio-card-wrap")
                .mt(px(translate_y))
                .opacity(open_t)
                .on_click(|_, _, cx| cx.stop_propagation())
                .child(
                    LiquidGlass::new("artist-bio-sheet", GlassKind::Dock, theme)
                        .glass_size(580.0, 340.0)
                        .squircle(px(22.))
                        .backdrop(backdrop, backdrop_id)
                        .p_6()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .justify_between()
                                .child(
                                    div()
                                        .font(display_font())
                                        .text_size(px(22.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(theme.text_primary)
                                        .child(format!("About {}", artist.name)),
                                )
                                .child(SpringIconButton::new(
                                    "artist-bio-close",
                                    CortlandIcon::Close,
                                    28.0,
                                    14.0,
                                    false,
                                    theme.text_secondary,
                                    theme.accent_soft,
                                    theme.row_hover,
                                    cx.listener(|this, _, _, cx| this.close_artist_bio(cx)),
                                )),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .items_start()
                                .gap_5()
                                .child(cover_image(portrait, px(152.), px(14.), &theme, true))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .gap_2p5()
                                        .when_some(artist.origin, |el, origin| {
                                            el.child(
                                                div()
                                                    .text_size(px(12.))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.accent_text)
                                                    .child(format!("Hometown · {origin}")),
                                            )
                                        })
                                        .when_some(artist.bio, |el, bio| {
                                            el.child(
                                                div()
                                                    .text_size(px(13.5))
                                                    .line_height(relative(1.56))
                                                    .text_color(theme.text_primary.alpha(0.88))
                                                    .child(bio),
                                            )
                                        })
                                        .child(
                                            div()
                                                .pt_1()
                                                .font(tabular_sans_font())
                                                .text_size(px(11.5))
                                                .text_color(theme.text_muted)
                                                .child(format!(
                                                    "{} Albums · {} Top Songs",
                                                    artist.albums.len(),
                                                    artist.top_songs.len()
                                                )),
                                        ),
                                ),
                        ),
                ),
        )
        .into_any_element()
}

fn section_heading(title: &'static str, theme: &CortlandTheme) -> Div {
    div()
        .font(display_font())
        .text_size(px(18.))
        .line_height(relative(1.2))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_primary)
        .child(title)
}

fn render_top_song_row(
    song: ArtistTopSong,
    show_divider: bool,
    app: &CortlandApp,
    theme: &CortlandTheme,
    backdrop: &crate::artwork::BackdropAsset,
    cx: &mut Context<CortlandApp>,
) -> SpringTopSongRow {
    let cover = app.cover_for(&song.album_id);
    let playback = app.playback_state();
    let active_match_id = song.track_id.as_deref().unwrap_or(&song.id);
    let is_active = playback.current_track_id.as_deref() == Some(active_match_id);
    let is_playing = is_active && playback.is_playing;
    let click_song = song.clone();

    SpringTopSongRow::new(
        song,
        cover,
        is_active,
        is_playing,
        show_divider,
        *theme,
        backdrop.waveform_gradient,
        cx.listener(move |this, _, _, cx| {
            this.play_artist_top_song(&click_song, cx);
        }),
    )
}

#[derive(IntoElement)]
struct SpringLatestReleaseCard {
    release: ArtistReleaseSummary,
    cover: Arc<Image>,
    is_saved: bool,
    theme: CortlandTheme,
    backdrop: crate::artwork::BackdropAsset,
    backdrop_id: u64,
    on_open: ClickHandler,
    on_save: ClickHandler,
}

impl SpringLatestReleaseCard {
    #[allow(clippy::too_many_arguments)]
    fn new(
        release: ArtistReleaseSummary,
        cover: Arc<Image>,
        is_saved: bool,
        theme: CortlandTheme,
        backdrop: crate::artwork::BackdropAsset,
        backdrop_id: u64,
        on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
        on_save: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            release,
            cover,
            is_saved,
            theme,
            backdrop,
            backdrop_id,
            on_open: Box::new(on_open),
            on_save: Box::new(on_save),
        }
    }
}

impl RenderOnce for SpringLatestReleaseCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover_st = window.use_keyed_state("artist-latest-hover", cx, |_, _| false);
        let hovered = *hover_st.read(cx);
        let hover_t = spring(
            "artist-latest-hover-t",
            if hovered { 1.0_f32 } else { 0.0 },
            CARD_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let date_label = self
            .release
            .release_date
            .unwrap_or_else(|| self.release.release_year.to_string());
        let song_word = if self.release.track_count == 1 {
            "Song"
        } else {
            "Songs"
        };

        div()
            .id("artist-latest-release-card")
            .p_2()
            .ml(px(-8.))
            .rounded(px(14.))
            .bg(theme.row_hover.alpha(theme.row_hover.a * hover_t))
            .flex()
            .items_center()
            .gap_4()
            .cursor_pointer()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_st.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_open)
            .child(
                // Fixed stationary layout slot so hover lift never shifts the card's
                // hit-box (prevents edge-hover lift/drop oscillation).
                div().relative().size(px(136.)).flex_none().child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(-hover_t * 2.5))
                        .child(cover_image(self.cover, px(136.), px(12.), &theme, true)),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .child(date_label),
                    )
                    .child(
                        div()
                            .font(display_font())
                            .text_size(px(15.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(self.release.title),
                    )
                    .child(
                        div()
                            .font(tabular_sans_font())
                            .text_size(px(12.5))
                            .text_color(theme.text_secondary)
                            .child(format!("{} {song_word}", self.release.track_count)),
                    )
                    .child(
                        div()
                            .id("artist-latest-save-wrap")
                            .pt_2()
                            .on_click(|_, _, cx| cx.stop_propagation())
                            .child(
                                LiquidGlass::new("artist-latest-save", GlassKind::Pill, theme)
                                    .active(self.is_saved)
                                    .glass_circle(32.0)
                                    .backdrop(self.backdrop, self.backdrop_id)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .on_click(self.on_save)
                                    .child(icon(
                                        if self.is_saved {
                                            CortlandIcon::Check
                                        } else {
                                            CortlandIcon::Plus
                                        },
                                        px(14.),
                                        if self.is_saved {
                                            theme.accent_text
                                        } else {
                                            theme.text_primary.alpha(0.92)
                                        },
                                    )),
                            ),
                    ),
            )
    }
}

#[derive(IntoElement)]
struct SpringTopSongRow {
    song: ArtistTopSong,
    cover: Arc<Image>,
    is_active: bool,
    is_playing: bool,
    show_divider: bool,
    theme: CortlandTheme,
    waveform_gradient: [(Hsla, Hsla); 6],
    on_play: ClickHandler,
}

impl SpringTopSongRow {
    #[allow(clippy::too_many_arguments)]
    fn new(
        song: ArtistTopSong,
        cover: Arc<Image>,
        is_active: bool,
        is_playing: bool,
        show_divider: bool,
        theme: CortlandTheme,
        waveform_gradient: [(Hsla, Hsla); 6],
        on_play: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            song,
            cover,
            is_active,
            is_playing,
            show_divider,
            theme,
            waveform_gradient,
            on_play: Box::new(on_play),
        }
    }
}

impl RenderOnce for SpringTopSongRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover_st = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("top-song-h-{}", self.song.id))),
            cx,
            |_, _| false,
        );
        let hovered = *hover_st.read(cx);
        let hover_t = spring(
            ("top-song-ht", self.song.id.clone()),
            if hovered { 1.0_f32 } else { 0.0 },
            ROW_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("top-song-at", self.song.id.clone()),
            if self.is_active { 1.0_f32 } else { 0.0 },
            ROW_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let row_bg = theme
            .row_hover
            .alpha(theme.row_hover.a * hover_t * (1.0 - active_t * 0.6))
            .blend(theme.row_active.alpha(theme.row_active.a * active_t));

        let show_overlay = (hover_t.max(active_t)).clamp(0.0, 1.0);
        let subtitle = format!("{} · {}", self.song.album_title, self.song.release_year);

        div()
            .id(SharedString::from(format!("top-song-{}", self.song.id)))
            .h(px(58.))
            .px_2()
            .rounded(px(10.))
            .bg(row_bg)
            .flex()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_st.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_play)
            .child(
                div()
                    .relative()
                    .size(px(44.))
                    .flex_none()
                    .child(cover_image(self.cover, px(44.), px(7.), &theme, false))
                    .when(show_overlay > 0.02, |el| {
                        el.child(
                            div()
                                .absolute()
                                .inset_0()
                                .rounded(px(7.))
                                .bg(hsla(0., 0., 0., 0.44 * show_overlay))
                                .flex()
                                .items_center()
                                .justify_center()
                                .opacity(show_overlay)
                                .child(if self.is_active && self.is_playing && !hovered {
                                    AnimatedWaveform::new(
                                        SharedString::from(format!("ts-wave-{}", self.song.id)),
                                        true,
                                        theme.reduce_motion,
                                        self.waveform_gradient,
                                    )
                                    .into_any_element()
                                } else {
                                    icon(
                                        if self.is_active && self.is_playing {
                                            CortlandIcon::Pause
                                        } else {
                                            CortlandIcon::Play
                                        },
                                        px(15.),
                                        hsla(0., 0., 1., 0.96),
                                    )
                                    .into_any_element()
                                }),
                        )
                    }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(self.show_divider, |el| {
                        el.border_b_1().border_color(theme.row_divider)
                    })
                    .flex()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(1.5))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_1p5()
                                    .min_w_0()
                                    .child(
                                        div()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .whitespace_nowrap()
                                            .text_ellipsis()
                                            .text_size(px(13.5))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(theme.text_primary)
                                            .child(self.song.title),
                                    )
                                    .when(self.song.explicit, |el| {
                                        el.child(
                                            div()
                                                .flex_none()
                                                .size(px(14.))
                                                .rounded(px(3.))
                                                .bg(theme.explicit_badge_bg)
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .text_size(px(9.5))
                                                .font_weight(FontWeight::BOLD)
                                                .text_color(theme.explicit_badge_fg)
                                                .child("E"),
                                        )
                                    }),
                            )
                            .child(
                                div()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(12.))
                                    .text_color(theme.text_secondary)
                                    .child(subtitle),
                            ),
                    )
                    .child(
                        div()
                            .opacity(0.42 + hover_t * 0.52)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(CortlandIcon::Ellipsis, px(14.), theme.text_secondary)),
                    ),
            )
    }
}

#[derive(IntoElement)]
struct SpringAlbumCard {
    album: ArtistReleaseSummary,
    cover: Arc<Image>,
    width: f32,
    is_playing_album: bool,
    theme: CortlandTheme,
    on_open: ClickHandler,
}

impl SpringAlbumCard {
    fn new(
        album: ArtistReleaseSummary,
        cover: Arc<Image>,
        width: f32,
        is_playing_album: bool,
        theme: CortlandTheme,
        on_open: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            album,
            cover,
            width,
            is_playing_album,
            theme,
            on_open: Box::new(on_open),
        }
    }
}

impl RenderOnce for SpringAlbumCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover_st = window.use_keyed_state(
            ElementId::from(SharedString::from(format!(
                "album-card-h-{}",
                self.album.id
            ))),
            cx,
            |_, _| false,
        );
        let hovered = *hover_st.read(cx);
        let hover_t = spring(
            ("album-card-ht", self.album.id.clone()),
            if hovered { 1.0_f32 } else { 0.0 },
            CARD_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let has_collection = self.album.collection_id.is_some();

        div()
            .id(SharedString::from(format!("album-card-{}", self.album.id)))
            .w(px(self.width))
            .flex_none()
            .flex()
            .flex_col()
            .gap_2()
            .when(has_collection, |el| el.cursor_pointer())
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_st.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_open)
            .child(
                // Fixed stationary layout slot so the hover lift never mutates the
                // card's outer hit-box (prevents edge-hover jitter oscillation).
                div().relative().size(px(self.width)).flex_none().child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(-hover_t * 3.0))
                        .size(px(self.width))
                        .child(cover_image(
                            self.cover,
                            px(self.width),
                            px(12.),
                            &theme,
                            true,
                        ))
                        .when(hover_t > 0.02, |el| {
                            el.child(
                                div()
                                    .absolute()
                                    .right_2p5()
                                    .bottom_2p5()
                                    .size(px(30.))
                                    .rounded(RADIUS_FULL)
                                    .bg(hsla(0., 0., 0., 0.56 * hover_t))
                                    .border_1()
                                    .border_color(hsla(0., 0., 1., 0.22 * hover_t))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .opacity(hover_t)
                                    .child(icon(
                                        CortlandIcon::Play,
                                        px(13.),
                                        hsla(0., 0., 1., 0.95),
                                    )),
                            )
                        }),
                ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_1p5()
                            .min_w_0()
                            .child(
                                div()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .whitespace_nowrap()
                                    .text_ellipsis()
                                    .text_size(px(13.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if self.is_playing_album {
                                        theme.accent_text
                                    } else {
                                        theme.text_primary
                                    })
                                    .child(self.album.title),
                            )
                            .when(self.album.explicit, |el| {
                                el.child(
                                    div()
                                        .flex_none()
                                        .size(px(13.))
                                        .rounded(px(3.))
                                        .bg(theme.explicit_badge_bg)
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .text_size(px(8.5))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme.explicit_badge_fg)
                                        .child("E"),
                                )
                            }),
                    )
                    .child(
                        div()
                            .font(tabular_sans_font())
                            .text_size(px(12.))
                            .text_color(theme.text_muted)
                            .child(self.album.release_year.to_string()),
                    ),
            )
    }
}
