use crate::{
    app::{
        CortlandApp, StageView,
        song_selection::{SongRow, SongRowLink},
    },
    artwork::{CoverImage, PORTRAIT_ASPECT_RATIO},
    assets::CortlandIcon,
    components::{
        artwork_intent::ArtworkIntentTarget,
        artwork_tile::{
            ARTWORK_TILE_GAP, ArtworkTileLayout, TileCaption, TileCaptionStyle,
            album_subtitle_action, album_subtitle_destination, artwork_subtitle,
        },
        collection_play::CollectionPlay,
        destination_link::DestinationLinkAction,
        explicit_badge::wrapped_title_with_explicit_badge,
        favorite_glyph::favorite_glyph,
        glass::{
            SpringIconButton, artist_portrait, cover_image, icon, opaque_sheet, sheet_progress,
        },
        image_replacement::image_replacement,
        item_menu::{MenuTarget, menu_trigger},
        liquid_glass::{GlassKind, LiquidGlass},
        playback_glyph::PlaybackGlyph,
        scroll_edge_blur::{scroll_edge_blur, scroll_handle, vertical_scroll_viewport},
        section_viewport::{GridRow, SectionKey, SectionViewport},
        shelf::{SECTION_HEADING_HEIGHT, Shelf, ShelfLayout, section_heading},
        song_artwork::SongArtwork,
        song_queue_swipe::SongQueueSwipe,
        song_row_text::{SongRowText, song_row_subtitle},
    },
    theme::{
        ARTIST_LATEST_RELEASE_HEIGHT, ARTIST_LATEST_RELEASE_INSET, ARTIST_LATEST_RELEASE_WIDTH,
        ARTIST_WORDMARK_HEIGHT_RATIO, ARTIST_WORDMARK_MAX_WIDTH, CortlandTheme,
        SONG_ROW_ARTWORK_INSET, SONG_ROW_HEIGHT, SONG_ROW_RADIUS, display_font,
    },
    views::{
        editorial::{Editorial, editorial_prose},
        release_date::release_date_label,
    },
};
use cortland_core::{Artist, Collection, SearchResultId};
use cortland_core::{ArtistConcert, ArtistReleaseSummary, ArtistTopSong};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

mod artwork;
mod concerts;
pub(crate) mod hero;
mod music_videos;

use artwork::ArtworkSection;

const UPCOMING_CONCERTS: &str = "Upcoming Concerts";
const ROW_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const CARD_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(200)).with_damping(0.80);
const RELEASE_SHELF_STAGES: &[StageView] = &[
    StageView::Albums,
    StageView::SinglesAndEps,
    StageView::FeaturedAlbums,
    StageView::LiveAlbums,
    StageView::CompilationAlbums,
    StageView::AppearsOn,
];

/// Rows of an expanded song list that are built together.
const SONG_BAND: usize = 8;
const RELEASE_CARD_WIDTH: Pixels = px(148.);
/// Approximate top of an expanded section's content, used only before its first layout.
const SECTION_CONTENT_TOP: Rems = rems(8.5);

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Captions truncate to one line unless the provider text breaks them.
fn single_line(text: &str) -> bool {
    !text.contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'])
}

fn shelf_opacity(
    id: &str,
    visible: bool,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> f32 {
    spring(
        ("artist-shelf-visible", SharedString::from(id)),
        f32::from(visible),
        CARD_HOVER_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
        window,
        cx,
    )
    .clamp(0., 1.)
}

struct ReleaseLayout {
    min_height: f32,
    release_width: f32,
    songs_left: f32,
    songs_margin: f32,
}

impl ReleaseLayout {
    fn new(width: f32, gutter: f32, rem: Pixels, stacked: f32, has_release: bool) -> Self {
        let available = width - 2. * gutter;
        let card = f32::from(ARTIST_LATEST_RELEASE_WIDTH.to_pixels(rem)).min(available);
        let height = SECTION_HEADING_HEIGHT
            + f32::from(ARTIST_LATEST_RELEASE_HEIGHT.to_pixels(rem) + rem * 0.875);
        // Move below the card before sliding left. The reverse path also keeps
        // both the shelf and the card's actions clear of one another.
        let down = hero::ramp(stacked, 0., 0.5);
        let across = hero::ramp(stacked, 0.5, 1.);
        Self {
            min_height: if has_release { height } else { 0. },
            release_width: card + (available - card) * across,
            songs_left: if has_release {
                (card + f32::from(rem) * 2.) * (1. - across)
            } else {
                0.
            },
            songs_margin: if has_release {
                -height + (height + f32::from(rem) * 1.75) * down
            } else {
                0.
            },
        }
    }
}

pub(crate) fn render_artist_stage(
    app: &CortlandApp,
    wide: Option<hero::ArtistScene>,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let artist = app.active_artist().expect("artist stage is ready");
    let (logo, logo_loading) = app.artist_logo();
    // A cached portrait must not get ahead of the selected header artwork.
    let portrait = (app.artist_uses_portrait() && !logo_loading)
        .then(|| app.artist_portrait(&artist.portrait_id))
        .flatten();
    let wide_ready = wide.is_some();
    let metrics = app.viewport_metrics(window);
    let window_edge = 1. - metrics.companion_expansion;
    let wide_opacity = spring(
        ("artist-wide-artwork", artist.id.clone()),
        f32::from(wide_ready),
        CARD_HOVER_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let name_color = theme
        .text_primary
        .blend(theme.artwork_foreground.alpha(wide_opacity));
    let meta_color = theme
        .text_secondary
        .blend(theme.artwork_foreground.alpha(0.82 * wide_opacity));
    let portrait_opacity = spring(
        ("artist-portrait", artist.id.clone()),
        f32::from(portrait.is_some()),
        CARD_HOVER_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let has_songs = !artist.top_songs.is_empty();
    let can_play_all = app.artist_songs_complete()
        && artist
            .top_songs
            .iter()
            .any(|song| app.supports_song_id(song.playback_id()));
    let play_opacity = spring(
        ("artist-play-ready", artist.id.clone()),
        f32::from(can_play_all),
        CARD_HOVER_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let concerts = app.artist_concerts();
    let concerts_opacity = spring(
        ("artist-concerts", artist.id.clone()),
        f32::from(concerts.is_some()),
        CARD_HOVER_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
        window,
        cx,
    )
    .clamp(0., 1.);
    let show_status = app.artist_needs_status();
    let error = app.stage_catalog_error().filter(|_| show_status);
    let songs_opacity = spring(
        ("artist-songs-visible", artist.id.clone()),
        f32::from(has_songs),
        CARD_HOVER_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let is_fav_artist = app.is_artist_favorited(&artist.id);
    let can_favorite = app.can_favorite_artist(&artist.id);
    let favorite_hover = window.use_keyed_state("artist-favorite-hover", cx, |_, _| false);
    let favorite_hovered = can_favorite && *favorite_hover.read(cx);
    let stage_w = metrics.stage_w;
    let layout = hero::HeroLayout::new(
        stage_w,
        window.rem_size(),
        wide_opacity,
        wide.as_ref().map_or(0., |scene| scene.portrait_weight),
    );
    let stage_px = layout.gutter;
    let hero_h = layout.height;
    let edge_space = layout.inset;
    let portrait_w = layout
        .portrait_width
        .min(stage_w)
        .min(hero_h * PORTRAIT_ASPECT_RATIO);
    let portrait_h = portrait_w / PORTRAIT_ASPECT_RATIO;
    let cards = || ShelfLayout::responsive(ShelfLayout::cards, stage_w, stage_px, layout.regular);
    let rows = |width| ShelfLayout::responsive(ShelfLayout::rows, width, stage_px, layout.regular);
    let scroll_surface = wide.as_ref().map_or_else(
        || app.displayed_ambient_stops().into(),
        |scene| scene.scroll_surface(app.stage_scroll(), hero_h, theme, window_edge),
    );
    let name_size = layout.name_size;
    let name = artist.name.clone();
    let name_max_width = px(520.);
    let wordmark_width = ARTIST_WORDMARK_MAX_WIDTH.to_pixels(window.rem_size());
    let name_line_height = 1.06;
    let title = image_replacement(
        ("artist-logo", artist.id.clone()),
        div()
            .max_w(name_max_width)
            .font(display_font())
            .text_size(px(name_size))
            .line_height(relative(name_line_height))
            .font_weight(FontWeight::BOLD)
            .text_color(name_color)
            .child(name.clone()),
        logo,
        size(
            wordmark_width.min(px(stage_w - 2. * stage_px)),
            px(name_size * ARTIST_WORDMARK_HEIGHT_RATIO),
        ),
        theme.reduce_motion,
        window,
        cx,
    )
    .max_w(wordmark_width.max(name_max_width))
    .id("artist-name")
    .role(Role::Heading)
    .aria_label(name);

    let stacked = spring(
        ("artist-release-stack", artist.id.clone()),
        f32::from(stage_w < 760.),
        Spring::new(Duration::from_millis(310))
            .with_damping(1.)
            .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
        window,
        cx,
    )
    .clamp(0., 1.);
    let band = ReleaseLayout::new(
        stage_w,
        stage_px,
        window.rem_size(),
        stacked,
        artist.latest_release.is_some(),
    );
    let meta_line = match (&artist.genre, &artist.origin) {
        (Some(genre), Some(origin)) => format!("{genre} · {origin}"),
        (Some(genre), None) => genre.clone(),
        (None, Some(origin)) => origin.clone(),
        (None, None) => String::new(),
    };

    let latest_section = |cx: &mut Context<CortlandApp>| {
        artist.latest_release.clone().map(|latest| {
            let cover = app.cover_for(&latest.id);
            let demand = app.demand_registered_cover(&latest.id, cx);
            let is_saved = app.is_collection_saved(&latest.id);
            let target_collection = latest.collection_id.clone();
            let save_id = latest.id.clone();

            div()
                .w(px(band.release_width))
                .flex_none()
                .flex()
                .flex_col()
                .gap_3p5()
                .relative()
                .children(demand)
                .child(section_heading("Latest Release", &theme))
                .child(SpringLatestReleaseCard::new(
                    latest,
                    cover,
                    is_saved,
                    theme,
                    backdrop.clone(),
                    backdrop_id,
                    cx.weak_entity(),
                    cx.listener(move |this, _, _, cx| {
                        if let Some(cid) = &target_collection {
                            this.select_collection(cid, cx);
                        }
                    }),
                    cx.listener(move |this, _, _, cx| {
                        this.toggle_save_by_id(&save_id, cx);
                    }),
                ))
        })
    };

    let mut songs_layout = rows(stage_w - stage_px - band.songs_left);
    songs_layout.left_inset = 0.;

    let top_song_columns = artist.top_songs.len().div_ceil(3);
    let top_songs_id = SharedString::from(format!("artist-{}-top-songs", artist.id));
    let top_songs_section = |window: &mut Window, cx: &mut Context<CortlandApp>| {
        Shelf::render_lazy_optional(
            top_songs_id.clone(),
            "Top Songs".into(),
            songs_layout,
            top_song_columns,
            |col, _, cx| {
                let start = col * 3;
                let end = (start + 3).min(artist.top_songs.len());
                let songs = &artist.top_songs[start..end];
                div()
                    .flex()
                    .flex_col()
                    .children(songs.iter().cloned().enumerate().map(|(idx, song)| {
                        render_top_song_row(song, start + idx, start..end, app, &theme, cx)
                    }))
                    .into_any_element()
            },
            theme,
            app.displayed_ambient_stops(),
            Some(cx.listener(|this, _, _, cx| this.open_section(StageView::TopSongs, cx))),
            window,
            cx,
        )
        .w_auto()
        .flex_1()
        .opacity(songs_opacity)
    };
    let viewport = app.section_viewport(format!("artist:{}", artist.id), window);
    let band_key = SectionKey {
        column_width: band.songs_margin,
        rem: window.rem_size(),
        page_width: stage_w,
        variant: artist.top_songs.len().min(3) * 2 + usize::from(artist.latest_release.is_some()),
        tab_stops: true,
    };
    // Latest Release and the Top Songs shelf, which bleeds to the right edge.
    let songs_band = viewport.shelf(&top_songs_id, band_key, window, cx, |window, cx| {
        div()
            .w_full()
            .min_w_0()
            .pl(px(stage_px))
            .min_h(px(band.min_height))
            .flex_none()
            .flex()
            .flex_col()
            .children(latest_section(cx))
            .when(has_songs, |row| {
                row.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .flex()
                        .mt(px(band.songs_margin))
                        .pl(px(band.songs_left))
                        .child(top_songs_section(window, cx)),
                )
            })
    });
    let release_shelves = RELEASE_SHELF_STAGES
        .iter()
        .filter_map(|&stage| {
            let (key, title, releases) = release_section(artist, stage)?;
            let visible = !releases.is_empty();
            let id = SharedString::from(format!("artist-{}-{key}", artist.id));
            let opacity = shelf_opacity(&id, visible, theme, window, cx);
            visible.then(|| {
                let mut layout = cards();
                layout.vertical_padding = 18.;
                let card_width = layout.column_width;
                let key = SectionKey::cards(&layout, window);
                viewport
                    .shelf(&id, key, window, cx, |window, cx| {
                        Shelf::render_lazy_optional(
                            id.clone(),
                            title.into(),
                            layout,
                            releases.len(),
                            |idx, _, cx| {
                                SpringAlbumCard::new(&releases[idx], card_width, stage, app, cx)
                                    .into_any_element()
                            },
                            theme,
                            app.displayed_ambient_stops(),
                            Some(cx.listener(move |this, _, _, cx| this.open_section(stage, cx))),
                            window,
                            cx,
                        )
                        .gap_1()
                    })
                    .opacity(opacity)
            })
        })
        .collect::<Vec<_>>();

    let similar_artists =
        ArtworkSection::SimilarArtists.render_shelf(app, artist, cards(), &viewport, window, cx);
    let featured_playlists =
        ArtworkSection::FeaturedPlaylists.render_shelf(app, artist, cards(), &viewport, window, cx);
    let video_shelves = [StageView::TopMusicVideos, StageView::FeaturedMusicVideos]
        .into_iter()
        .filter_map(|stage| {
            music_videos::render_music_video_shelf(
                app,
                artist,
                stage,
                (stage_w, stage_px),
                &viewport,
                window,
                cx,
            )
        })
        .collect::<Vec<_>>();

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
                .track_scroll(app.stage_scroll())
                .restrict_scroll_to_axis()
                .pb(px(112.))
                .flex()
                .flex_col()
                .gap_8()
                .child(
                    div()
                        .relative()
                        .w_full()
                        .min_h(px(hero_h))
                        .on_mouse_down(
                            MouseButton::Right,
                            menu_trigger(
                                cx.weak_entity(),
                                MenuTarget::new(SearchResultId::Artist(artist.id.clone())),
                            ),
                        )
                        .when_some(portrait, |hero, portrait_img| {
                            hero.child(
                                div()
                                    .absolute()
                                    .top_0()
                                    .right_0()
                                    .w(px(portrait_w))
                                    .h(px(portrait_h))
                                    .opacity(portrait_opacity)
                                    .child(
                                        img(portrait_img)
                                            .size_full()
                                            .object_fit(ObjectFit::Contain),
                                    ),
                            )
                        })
                        .when_some(wide, |hero, scene| {
                            hero.child(
                                scene
                                    .render(theme, window_edge, window, cx)
                                    .opacity(wide_opacity),
                            )
                        })
                        .child(
                            div()
                                .relative()
                                .px(px(stage_px))
                                .pt(px(82.))
                                .pb(px(12. + edge_space))
                                .min_h(px(hero_h))
                                .flex()
                                .flex_col()
                                .justify_end()
                                .gap_3()
                                .when(concerts.is_some(), |el| {
                                    el.child(
                                        div().flex().opacity(concerts_opacity).child(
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
                                                this.open_section(StageView::UpcomingConcerts, cx);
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
                                                    .child(UPCOMING_CONCERTS),
                                            ),
                                        ),
                                    )
                                })
                                .child(title)
                                .when(!meta_line.is_empty(), |el| {
                                    el.child(
                                        div()
                                            .text_size(px(13.))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(meta_color)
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
                                            .opacity(0.55 + 0.45 * play_opacity)
                                            .when(can_play_all, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.play_artist_top_songs(cx)
                                                }))
                                            })
                                            .child(icon(
                                                CortlandIcon::Play,
                                                px(14.5),
                                                theme.primary_button_fg,
                                            ))
                                            .child(crate::labels::PLAY.text()),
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
                                            .child(
                                                icon(
                                                    CortlandIcon::Info,
                                                    px(16.),
                                                    theme.text_primary.alpha(0.92),
                                                ),
                                            ),
                                        )
                                        .child(
                                            LiquidGlass::new(
                                                "artist-hero-favorite",
                                                GlassKind::Pill,
                                                theme,
                                            )
                                            .active(is_fav_artist)
                                            .glass_circle(38.0)
                                            .backdrop(backdrop.clone(), backdrop_id)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .on_hover(move |entered, _, cx| {
                                                favorite_hover.update(cx, |hover, cx| {
                                                    *hover = *entered;
                                                    cx.notify();
                                                });
                                            })
                                            .when(can_favorite, |button| {
                                                button.on_click(cx.listener(|this, _, _, cx| {
                                                    this.toggle_favorite_artist(cx)
                                                }))
                                            })
                                            .child(
                                                favorite_glyph(
                                                    "artist-hero-favorite-glyph",
                                                    is_fav_artist,
                                                    favorite_hovered,
                                                    px(16.),
                                                    theme,
                                                    window,
                                                    cx,
                                                ),
                                            ),
                                        ),
                                ),
                        ),
                )
                .child(songs_band)
                .children(release_shelves)
                .children(featured_playlists)
                .children(video_shelves)
                .children(similar_artists)
                .when_some(concerts, |page, concerts| {
                    page.child(
                        concerts::shelf(
                            app,
                            &artist.id,
                            concerts,
                            rows(stage_w),
                            &viewport,
                            window,
                            cx,
                        )
                        .opacity(concerts_opacity),
                    )
                })
                .when_some(error, |page, error| {
                    page.child(app.catalog_error_status(error, cx))
                }),
        )
        .child(scroll_edge_blur(
            app.stage_scroll(),
            Axis::Vertical,
            scroll_surface,
            crate::theme::STAGE_SCROLL_EDGE_LENGTHS,
        ))
        .when(show_status && error.is_none(), |stage| {
            stage.child(app.catalog_loading_status())
        })
}

pub fn render_artist_bio_sheet(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let open = app.artist_bio_open();
    let open_t = sheet_progress("artist-bio-sheet-open", open, theme, window, cx);

    if open_t < 0.01 {
        return div().into_any_element();
    }

    let Some(artist) = app.active_artist() else {
        return div().into_any_element();
    };
    let portrait = app.cover_for(&artist.portrait_id);
    let has_bio = app.artist_bio(artist).is_some();
    let bio_opacity = sheet_progress("artist-bio-prose", has_bio, theme, window, cx);
    let bio = editorial_prose(Editorial::Artist(artist), open, app, window, cx);
    let bio_height = (window.viewport_size().height - rems(8.5).to_pixels(window.rem_size()))
        .max(rems(5.).to_pixels(window.rem_size()));
    let artwork = app.artwork_backdrop(&artist.portrait_id, artist.palette);
    let (sheet, scroll_surface) = opaque_sheet(theme, artwork.artwork_tones);
    let scroll = scroll_handle("artist-bio-scroll-handle", window, cx);
    let translate_y = (1.0 - open_t) * 18.0;
    let album_count = artist.albums.len();
    let metadata = [
        (
            CortlandIcon::Birthday,
            "Birthday",
            artist.birth_date.as_ref(),
        ),
        (CortlandIcon::Songs, "Genre", artist.genre.as_ref()),
        (CortlandIcon::Location, "Hometown", artist.origin.as_ref()),
    ]
    .into_iter()
    .filter_map(|(glyph, label, value)| {
        let value = value?;
        Some(
            div()
                .flex()
                .id(label)
                .role(Role::Group)
                .aria_label(label)
                .items_start()
                .gap_2()
                .text_size(rems(0.75))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_secondary)
                .child(icon(glyph, px(14.), theme.accent_text).flex_none())
                .child(div().min_w_0().child(value.clone())),
        )
    });

    div()
        .id("artist-bio-backdrop")
        .absolute()
        .inset_0()
        .when(open, |scrim| {
            scrim
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_artist_bio(cx)))
        })
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .bg(theme.sheet_scrim.alpha(theme.sheet_scrim.a * open_t))
        .child(
            sheet
                .id("artist-bio-sheet")
                .relative()
                .w_full()
                .max_w(rems(36.25))
                .min_h(rems(21.25))
                .top(px(translate_y * 0.5))
                .opacity(if open { 1.0 } else { open_t })
                .p_6()
                .flex()
                .flex_col()
                .gap_4()
                .when(open, |card| card.on_click(|_, _, cx| cx.stop_propagation()))
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .font(display_font())
                                .text_size(rems(1.375))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(theme.text_primary)
                                .child(format!("About {}", artist.name)),
                        )
                        .child(
                            SpringIconButton::new(
                                "artist-bio-close",
                                CortlandIcon::Close,
                                28.0,
                                14.0,
                                false,
                                theme.text_secondary,
                                theme.accent_soft,
                                theme.row_hover,
                                cx.listener(|this, _, _, cx| this.close_artist_bio(cx)),
                            )
                            .disabled(!open),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .items_start()
                        .gap_5()
                        .child(
                            div()
                                .w(rems(10.5))
                                .flex_none()
                                .flex()
                                .flex_col()
                                .gap_2p5()
                                .child(artist_portrait(portrait, px(152.), &theme))
                                .children(metadata)
                                .child(
                                    div()
                                        .pt_1()
                                        .text_size(rems(0.71875))
                                        .text_color(theme.text_secondary)
                                        .child(crate::metadata::METADATA.count(
                                            crate::metadata::Unit::Album,
                                            album_count as u64,
                                        )),
                                ),
                        )
                        .when(has_bio, |el| {
                            el.child(
                                vertical_scroll_viewport(
                                    div()
                                        .id("artist-bio-scroll")
                                        .opacity(bio_opacity)
                                        .min_w_0()
                                        .max_h(bio_height)
                                        .overflow_y_scroll()
                                        .text_size(rems(0.84375))
                                        .line_height(relative(1.56))
                                        .text_color(theme.text_primary.alpha(0.88))
                                        .child(bio),
                                    &scroll,
                                    scroll_surface,
                                    crate::theme::COMPACT_SCROLL_EDGE_LENGTHS,
                                )
                                .flex_1(),
                            )
                        }),
                ),
        )
        .into_any_element()
}

fn release_section(
    artist: &Artist,
    stage: StageView,
) -> Option<(&'static str, &'static str, &[ArtistReleaseSummary])> {
    match stage {
        StageView::Albums => Some(("albums", "Albums", &artist.albums)),
        StageView::SinglesAndEps => {
            Some(("singles-and-eps", "Singles & EPs", &artist.singles_and_eps))
        }
        StageView::FeaturedAlbums => Some((
            "featured-albums",
            "Featured Albums",
            &artist.related.featured_albums,
        )),
        StageView::LiveAlbums => Some(("live-albums", "Live Albums", &artist.related.live_albums)),
        StageView::CompilationAlbums => Some((
            "compilation-albums",
            "Compilations",
            &artist.related.compilation_albums,
        )),
        StageView::AppearsOn => Some((
            "appears-on",
            "Appears On",
            &artist.related.appears_on_albums,
        )),
        _ => None,
    }
}

/// Appears On cards credit their album artist in place of the year.
fn release_credit<'a>(
    app: &'a CortlandApp,
    release: &ArtistReleaseSummary,
    stage: StageView,
) -> Option<&'a Collection> {
    let id = release.collection_id.as_deref()?;
    (stage == StageView::AppearsOn)
        .then(|| app.library().collection(id))
        .flatten()
        .filter(|album| !album.subtitle.is_empty())
}

pub fn render_artist_section(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = app.theme();
    let Some(artist) = app.active_artist() else {
        return div().into_any_element();
    };
    let stage = app.stage_view();
    let viewport = app.section_viewport(format!("artist:{}:{stage:?}", artist.id), window);
    let rem = window.rem_size();
    let releases = release_section(artist, stage);
    let title = match stage {
        StageView::UpcomingConcerts => UPCOMING_CONCERTS,
        StageView::FeaturedPlaylists => ArtworkSection::FeaturedPlaylists.title(),
        StageView::TopMusicVideos | StageView::FeaturedMusicVideos => {
            music_videos::music_video_title(stage)
        }
        _ => releases.map_or("Top Songs", |(_, title, _)| title),
    };
    let header = if stage == StageView::UpcomingConcerts {
        concerts::header(app, artist, window, cx)
    } else if stage == StageView::SimilarArtists {
        ArtworkSection::SimilarArtists
            .heading(app, artist, window, cx)
            .render(
                &format!("artist-{}-expanded-recommendations", artist.id).into(),
                theme,
                None,
            )
    } else {
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(div().font(display_font()).text_2xl().child(title))
            .child(
                div()
                    .text_color(theme.text_secondary)
                    .child(artist.name.clone()),
            )
    };
    let mut page = div()
        .id("artist-expanded-section")
        .size_full()
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .pt_16()
        .pb_24()
        .px_5()
        .flex()
        .flex_col()
        .gap_3()
        .child(header);
    let related_grid = match stage {
        StageView::SimilarArtists => {
            Some(ArtworkSection::SimilarArtists.render_grid(app, artist, window, cx))
        }
        StageView::FeaturedPlaylists => {
            Some(ArtworkSection::FeaturedPlaylists.render_grid(app, artist, window, cx))
        }
        StageView::TopMusicVideos | StageView::FeaturedMusicVideos => Some(
            music_videos::render_music_video_grid(app, artist, stage, &viewport, window, cx),
        ),
        _ => None,
    };
    let concerts_loading = stage == StageView::UpcomingConcerts && app.artist_concerts_loading();
    if stage == StageView::UpcomingConcerts {
        let opacity = spring(
            ("artist-concert-schedule", artist.id.clone()),
            f32::from(!concerts_loading),
            CARD_HOVER_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        if !concerts_loading {
            page = page.child(
                concerts::schedule(
                    app.artist_concerts().unwrap_or_default(),
                    app.viewport_metrics(window).stage_w,
                    theme,
                    &viewport,
                    window,
                    cx,
                )
                .opacity(opacity),
            );
        }
    } else if let Some(grid) = related_grid {
        page = page.child(grid);
    } else if let Some((_, _, releases)) = releases {
        let available = px(app.viewport_metrics(window).stage_w) - rems(2.5).to_pixels(rem);
        let artwork = RELEASE_CARD_WIDTH + ARTWORK_TILE_GAP.to_pixels(rem);
        let captions =
            [false, true].map(|subtitle| TileCaptionStyle::ArtistRelease.height(subtitle, window));
        page = page.child(viewport.grid(
            "releases",
            releases.len(),
            (available, RELEASE_CARD_WIDTH, rems(1.).to_pixels(rem)),
            (SECTION_CONTENT_TOP.to_pixels(rem), |row| {
                let (mut subtitles, mut tab_stops, mut one_line) = (false, false, true);
                for release in &releases[row] {
                    let credit = release_credit(app, release, stage);
                    subtitles |= credit.is_some() || release.release_year > 0;
                    // The play button and album artist link take focus. The card does not.
                    tab_stops = tab_stops
                        || release
                            .collection_id
                            .as_deref()
                            .is_some_and(|id| app.can_request_collection_playback(id))
                        || credit
                            .is_some_and(|album| album_subtitle_destination(app, album).is_some());
                    one_line &= single_line(&release.title)
                        && credit.is_none_or(|album| single_line(&album.subtitle));
                }
                GridRow {
                    height: one_line.then(|| artwork + captions[usize::from(subtitles)]),
                    tab_stops,
                }
            }),
            window,
            cx,
            |index, _, cx| {
                SpringAlbumCard::new(&releases[index], RELEASE_CARD_WIDTH.into(), stage, app, cx)
                    .into_any_element()
            },
        ));
    } else {
        let songs = &artist.top_songs;
        let row = |index: usize, cx: &mut Context<CortlandApp>| {
            render_top_song_row(songs[index].clone(), index, 0..songs.len(), app, &theme, cx)
        };
        // Rows without a queue swipe can shrink to fit the page, so their height is not known.
        let fixed_height = !app.playback_pending()
            && songs
                .iter()
                .all(|song| app.supports_song_id(song.playback_id()));
        if fixed_height {
            let row_height = rems(SONG_ROW_HEIGHT).to_pixels(rem);
            let gap = rems(0.75).to_pixels(rem);
            let mut top = SECTION_CONTENT_TOP.to_pixels(rem);
            for start in (0..songs.len()).step_by(SONG_BAND) {
                let end = (start + SONG_BAND).min(songs.len());
                let height = (row_height + gap) * (end - start) as f32 - gap;
                page = page.child(viewport.section(
                    &format!("songs:{start}").into(),
                    SectionKey {
                        rem,
                        variant: end - start,
                        ..Default::default()
                    },
                    Some((top, height)),
                    window,
                    cx,
                    |_, cx| {
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .gap(gap)
                            .children((start..end).map(|index| row(index, cx)))
                    },
                ));
                top += height + gap;
            }
        } else {
            page = page.children((0..songs.len()).map(|index| row(index, cx)));
        }
    }
    let show_status = app.artist_needs_status()
        && (stage != StageView::TopSongs
            || artist.top_songs.is_empty()
            || !app.artist_songs_complete());
    let error = app.stage_catalog_error().filter(|_| show_status);
    vertical_scroll_viewport(
        page.when_some(error, |page, error| {
            page.child(app.catalog_error_status(error, cx))
        }),
        app.stage_scroll(),
        app.displayed_ambient_stops(),
        crate::theme::STAGE_SCROLL_EDGE_LENGTHS,
    )
    .size_full()
    .when(
        (show_status || concerts_loading) && error.is_none(),
        |stage| stage.child(app.catalog_loading_status()),
    )
    .into_any_element()
}

fn render_top_song_row(
    song: ArtistTopSong,
    index: usize,
    column: std::ops::Range<usize>,
    app: &CortlandApp,
    theme: &CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> SpringTopSongRow {
    let cover = app
        .song_cover_art(song.playback_id(), &song.album_id)
        .clone();
    let is_active = app.is_current_track(song.playback_id());
    let is_playing = app.playback_state().is_playing;
    let click_song = song.clone();
    let songs = &app.active_artist().unwrap().top_songs;
    let neighbors = [index.checked_sub(1), Some(index + 1)].map(|neighbor| {
        let index = neighbor.filter(|index| column.contains(index))?;
        Some(SongRow::new(index, songs.get(index)?.playback_id()))
    });

    let artist_id = &app.active_artist().unwrap().id;
    let origin = crate::app::SongOrigin::Artist(artist_id.clone(), index);
    SpringTopSongRow {
        swipe: (app.stage_view() == StageView::TopSongs)
            .then(|| {
                SongQueueSwipe::for_song(
                    app,
                    song.playback_id(),
                    Some((artist_id.clone(), song.clone())),
                    cx,
                )
            })
            .flatten(),
        link: SongRowLink::new(
            app,
            MenuTarget::artist_song(artist_id, &song).with_origin(Some(origin.clone())),
            cx.weak_entity(),
        )
        .between(app, neighbors),
        demand: app.demand_song_release_covers(song.playback_id(), &song.album_id, cx),
        song,
        cover,
        is_active,
        is_playing,
        show_divider: index + 1 < column.end,
        theme: *theme,
        on_play: app.supports_song_id(click_song.playback_id()).then(|| {
            Box::new(cx.listener(move |this, _, _, cx| {
                this.play_song_origin(&origin, click_song.playback_id(), true, cx);
            })) as ClickHandler
        }),
    }
}

fn lifted_artwork_slot(size: Pixels, lift: Pixels, artwork: Div) -> Div {
    // Keep hover hit testing stationary while the artwork lifts.
    div()
        .relative()
        .size(size)
        .flex_none()
        .child(artwork.absolute().left_0().top(-lift).size(size))
}

#[derive(IntoElement)]
struct SpringLatestReleaseCard {
    release: ArtistReleaseSummary,
    cover: CoverImage,
    is_saved: bool,
    theme: CortlandTheme,
    backdrop: crate::artwork::BackdropAsset,
    backdrop_id: u64,
    app: WeakEntity<CortlandApp>,
    on_open: ClickHandler,
    on_save: ClickHandler,
}

impl SpringLatestReleaseCard {
    #[allow(clippy::too_many_arguments)]
    fn new(
        release: ArtistReleaseSummary,
        cover: CoverImage,
        is_saved: bool,
        theme: CortlandTheme,
        backdrop: crate::artwork::BackdropAsset,
        backdrop_id: u64,
        app: WeakEntity<CortlandApp>,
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
            app,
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
            CARD_HOVER_SPRING.with_travel(!self.theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let inset = ARTIST_LATEST_RELEASE_INSET.to_pixels(window.rem_size());
        let cover_size = ARTIST_LATEST_RELEASE_HEIGHT.to_pixels(window.rem_size()) - 2. * inset;
        let collection_id = self.release.collection_id.as_deref();
        let menu = collection_id.map(|id| {
            (
                MenuTarget::new(SearchResultId::Album(id.to_owned())),
                self.app.clone(),
            )
        });
        let play = collection_id.map(|id| {
            CollectionPlay::new(
                "latest-release",
                id,
                &self.release.title,
                self.app.clone(),
                hovered,
                theme,
            )
        });
        let date_label = release_date_label(
            self.release.release_date.as_deref(),
            Some(self.release.release_year),
        )
        .unwrap_or_default();
        let prefetch = collection_id.map(|id| ArtworkIntentTarget::new(self.app.clone(), id));

        div()
            .id("artist-latest-release-card")
            .p(inset)
            .ml(-inset)
            .rounded(px(14.))
            .bg(theme.row_hover.alpha(theme.row_hover.a * hover_t))
            .flex()
            .items_center()
            .gap_4()
            .cursor_pointer()
            .when_some(prefetch.as_ref(), |card, target| target.track_pointer(card))
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                if let Some(target) = &prefetch {
                    target.hover_changed(entered, cx);
                }
                hover_st.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .when_some(menu, |card, (target, app)| target.bind(card, app))
            .on_click(self.on_open)
            .child(lifted_artwork_slot(
                cover_size,
                px(hover_t * 2.5),
                div()
                    .child(cover_image(self.cover, cover_size, px(12.), &theme, true))
                    .children(play),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h(cover_size)
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(
                        div()
                            .truncate()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_muted)
                            .child(date_label),
                    )
                    .child(wrapped_title_with_explicit_badge(
                        div()
                            .font(display_font())
                            .text_size(px(15.5))
                            .line_height(relative(1.4))
                            .line_clamp(3)
                            .text_ellipsis()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary),
                        self.release.title,
                        self.release.explicit,
                        theme,
                    ))
                    .child(
                        div()
                            .text_size(px(12.5))
                            .text_color(theme.text_secondary)
                            .child(crate::metadata::METADATA.count(
                                crate::metadata::Unit::Song,
                                u64::from(self.release.track_count),
                            )),
                    )
                    .child(
                        div()
                            .id("artist-latest-save-wrap")
                            .mt(auto())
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
                                        CortlandIcon::library_save(self.is_saved),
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
    swipe: Option<SongQueueSwipe>,
    song: ArtistTopSong,
    cover: crate::artwork::CoverArt,
    demand: Option<AnyElement>,
    is_active: bool,
    is_playing: bool,
    show_divider: bool,
    theme: CortlandTheme,
    link: SongRowLink,
    on_play: Option<ClickHandler>,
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
        let look = self.link.look(
            SharedString::from(format!("top-song-{}", self.song.id)),
            &theme,
            window,
            cx,
        );
        let row_bg = theme
            .row_hover
            .alpha(theme.row_hover.a * hover_t * (1.0 - active_t * 0.6))
            .blend(theme.row_active.alpha(theme.row_active.a * active_t));

        let subtitle = if self.song.release_year > 0 {
            format!("{} · {}", self.song.album_title, self.song.release_year)
        } else {
            self.song.album_title.clone()
        };

        let hovered = hovered && self.on_play.is_some();
        let row = div()
            .id(SharedString::from(format!("top-song-{}", self.song.id)))
            .relative()
            .children(self.demand)
            .h(rems(SONG_ROW_HEIGHT))
            .px_2()
            .rounded(SONG_ROW_RADIUS)
            .bg(row_bg)
            .child(look.tint(SONG_ROW_RADIUS, Pixels::ZERO))
            .opacity(look.opacity)
            .flex()
            .items_center()
            .gap_3()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_st.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .when(self.on_play.is_some(), |row| row.cursor_pointer())
            .map(|row| self.link.bind(row, self.on_play))
            .child(SongArtwork {
                id: format!("artist-song-{}", self.song.id).into(),
                cover: self.cover,
                size: rems(SONG_ROW_HEIGHT - SONG_ROW_ARTWORK_INSET).to_pixels(window.rem_size()),
                theme,
                glyph: PlaybackGlyph::for_song(self.is_active, self.is_playing, hovered),
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .when(self.show_divider, |el| {
                        el.border_b_1()
                            .border_color(theme.row_divider.opacity(look.divider()))
                    })
                    .flex()
                    .items_center()
                    .child(
                        SongRowText {
                            title: self.song.title.into(),
                            title_weight: if self.is_active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            },
                            title_color: theme.text_primary,
                            explicit: self.song.explicit,
                            title_accessory: None,
                            subtitle: (!subtitle.trim().is_empty())
                                .then(|| song_row_subtitle(subtitle, &theme).into_any_element()),
                        }
                        .into_div(&theme),
                    ),
            );
        match self.swipe {
            Some(swipe) => swipe
                .wrap(
                    format!("top-song-{}", self.song.id).into(),
                    row,
                    theme,
                    window,
                    cx,
                )
                .into_any_element(),
            None => row.into_any_element(),
        }
    }
}

#[derive(IntoElement)]
struct SpringAlbumCard {
    album: ArtistReleaseSummary,
    subtitle: Option<String>,
    subtitle_action: Option<(DestinationLinkAction, String)>,
    cover: CoverImage,
    demand: Option<AnyElement>,
    width: f32,
    theme: CortlandTheme,
    app: WeakEntity<CortlandApp>,
    on_open: ClickHandler,
}

impl SpringAlbumCard {
    fn new(
        release: &ArtistReleaseSummary,
        width: f32,
        stage: StageView,
        app: &CortlandApp,
        cx: &mut Context<CortlandApp>,
    ) -> Self {
        let target = release.collection_id.clone();
        let artist_credit = release_credit(app, release, stage);
        Self {
            album: release.clone(),
            subtitle: artist_credit
                .map(|album| album.subtitle.clone())
                .or_else(|| (release.release_year > 0).then(|| release.release_year.to_string())),
            subtitle_action: artist_credit.and_then(|album| {
                album_subtitle_destination(app, album)
                    .map(|id| album_subtitle_action(album, id, cx))
            }),
            cover: app.cover_for(&release.id),
            demand: app.demand_registered_cover(&release.id, cx),
            width,
            theme: app.theme(),
            app: cx.weak_entity(),
            on_open: Box::new(cx.listener(move |this, _, _, cx| {
                if let Some(id) = &target {
                    this.select_collection(id, cx);
                }
            })),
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
            CARD_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let collection_id = self.album.collection_id.as_deref();
        let menu = collection_id.map(|id| {
            (
                MenuTarget::new(SearchResultId::Album(id.to_owned())),
                self.app.clone(),
            )
        });
        let play = collection_id.map(|id| {
            CollectionPlay::new(
                self.album.id.clone(),
                id,
                &self.album.title,
                self.app.clone(),
                hovered,
                theme,
            )
        });
        let prefetch = collection_id.map(|id| ArtworkIntentTarget::new(self.app.clone(), id));
        let style = TileCaptionStyle::ArtistRelease;
        let subtitle = self.subtitle.map(|text| {
            let size = style.subtitle_size();
            let subtitle = match self.subtitle_action {
                Some(action) => artwork_subtitle(
                    &self.album.id,
                    text,
                    None,
                    size,
                    action,
                    &theme,
                    (window, cx),
                ),
                None => TileCaption::plain_subtitle(text, size, &theme),
            };
            subtitle.text_color(theme.text_muted)
        });
        let caption = TileCaption {
            title: &self.album.title,
            subtitle,
            explicit: self.album.explicit,
            style,
            heading: None,
            description: None,
        }
        .render(&theme);

        div()
            .id(SharedString::from(format!("album-card-{}", self.album.id)))
            .w(px(self.width))
            .relative()
            .children(self.demand)
            .flex_none()
            .when(collection_id.is_some(), |el| el.cursor_pointer())
            .when_some(prefetch.as_ref(), |card, target| target.track_pointer(card))
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                if let Some(target) = &prefetch {
                    target.hover_changed(entered, cx);
                }
                hover_st.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .when_some(menu, |card, (target, app)| target.bind(card, app))
            .on_click(self.on_open)
            .child(
                ArtworkTileLayout::Shelf.render(
                    lifted_artwork_slot(
                        px(self.width),
                        px(hover_t * 3.0),
                        div()
                            .child(cover_image(
                                self.cover,
                                px(self.width),
                                px(12.),
                                &theme,
                                true,
                            ))
                            .children(play),
                    ),
                    caption,
                    &theme,
                ),
            )
    }
}

#[cfg(test)]
mod layout_tests {
    use super::ReleaseLayout;
    use gpui_kit::px;

    #[test]
    fn top_songs_clears_the_release_during_reflow() {
        for i in 0..=100 {
            let stacked = i as f32 / 100.;
            let layout = ReleaseLayout::new(800. - 160. * stacked, 32., px(16.), stacked, true);
            assert!(layout.songs_margin >= 0. || layout.songs_left >= layout.release_width);
        }
        let wide = ReleaseLayout::new(800., 32., px(16.), 0., true);
        assert_eq!(wide.songs_left, wide.release_width + 32.);
        assert_eq!(wide.min_height, -wide.songs_margin);
        let small = ReleaseLayout::new(640., 32., px(16.), 1., true);
        assert_eq!(small.songs_left, 0.);
        assert_eq!(small.release_width, 576.);
        let songs_only = ReleaseLayout::new(640., 32., px(16.), 0.5, false);
        assert_eq!(songs_only.min_height, 0.);
        assert_eq!((songs_only.songs_margin, songs_only.songs_left), (0., 0.));
    }
}
