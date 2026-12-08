use crate::{
    app::{CortlandApp, TrackJump},
    artwork::{CoverArt, CoverImage},
    assets::CortlandIcon,
    components::{
        artwork_intent::ArtworkIntentTarget,
        destination_link::{DestinationLinkAction, destination_link_with_focus},
        glass::{
            ArtworkReveal, SpringIconButton, cover_image, format_duration, icon, icon_wh,
            opaque_sheet, sheet_progress,
        },
        item_menu::{MenuTarget, MenuTrigger, menu_trigger},
        liquid_glass::{GlassKind, LiquidGlass},
        playback_glyph::{PlaybackGlyph, PlaybackIndicator},
        prose::Prose,
        scroll_edge_blur::{scroll_edge_blur, scroll_handle, vertical_scroll_viewport},
        shelf::section_heading,
        song_artwork::SongArtwork,
        song_queue_swipe::SongQueueSwipe,
        song_row_text::{SongRowText, song_row_subtitle},
        staggered_reveal::StaggeredReveal,
    },
    theme::{
        CortlandTheme, RADIUS_FULL, SONG_ROW_ARTWORK_INSET, SONG_ROW_HEIGHT, display_font,
        tabular_sans_font,
    },
    views::{
        editorial::{Editorial, editorial_prose},
        release_date::release_date_label,
    },
};
use cortland_core::{AudioQuality, Collection, CollectionKind, Track};
use gpui_kit::{
    base::{Link, Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{rc::Rc, time::Duration};

mod album_details;
mod track_viewport;

use track_viewport::{DeferredTrackRenderer, TrackInteractionPin, TrackLinkFocus, TrackViewport};

const COLLECTION_TOP_INSET: f32 = 62.;
const COLLECTION_BOTTOM_INSET: f32 = 110.;

const TRACK_JUMP_SPRING: Spring = Spring::new(Duration::from_millis(260))
    .with_damping(0.95)
    .with_epsilon(0.5);
const ROW_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const ROW_ACTIVE_SPRING: Spring = Spring::new(Duration::from_millis(240)).with_damping(0.84);
const HEART_FADE_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.86);
const HEART_POP_SPRING: Spring = Spring::new(Duration::from_millis(290)).with_damping(0.40);
const HEART_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.68);
const HEART_PRESS_SPRING: Spring = Spring::new(Duration::from_millis(160)).with_damping(0.58);

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

pub fn render_collection_stage(
    app: &CortlandApp,
    collection_id: &str,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = app.theme();
    let collection = app.active_collection();
    let track_count = collection.map_or(0, |collection| collection.tracks.len());
    let reveal = StaggeredReveal::sample(
        ElementId::from((ElementId::from("tracklist-reveal"), collection_id)),
        track_count,
        theme.reduce_motion,
        window,
        cx,
    );
    let Some(collection) = collection else {
        return app.render_catalog_status(window, cx);
    };
    let (backdrop, backdrop_id) = app.active_backdrop();
    let pending = !app.collection_tracks_ready();
    let error = app.stage_catalog_error();
    let can_play = app.can_play_collection_tracks(collection);
    let can_shuffle = !pending && !collection.tracks.is_empty();
    let shuffle_t = spring(
        "collection-shuffle-ready",
        f32::from(can_shuffle),
        ROW_ACTIVE_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let playable_t = spring(
        "collection-playable",
        f32::from(can_play),
        ROW_ACTIVE_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let cover = app.cover_for(&collection.id);
    let is_saved = app.is_collection_saved(&collection.id);
    let playback = app.playback_state();
    let metrics = app.viewport_metrics(window);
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
    let stage_px = if stage_w < 600.0 { 18.0_f32 } else { 28.0_f32 };
    let tracklist_width = stage_w - 2. * stage_px;
    let album_column_width = if collection.kind == CollectionKind::Playlist {
        spring(
            "playlist-album-column",
            if tracklist_width >= 500. {
                (tracklist_width * 0.3).min(260.)
            } else {
                0.
            },
            ROW_ACTIVE_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .max(0.)
    } else {
        0.
    };
    let hero_gap = if narrow_hero {
        16.0_f32
    } else if compact_hero {
        18.0_f32
    } else {
        24.0_f32
    };

    let metadata_row = collection_metadata(collection, pending, &theme);

    let editorial_snippet: Option<Stateful<Div>> = collection
        .editorial_notes
        .as_deref()
        .or_else(|| collection.album_details.as_ref().map(|_| "Album Details"))
        .map(|notes| {
            let display_notes = Prose::cached("collection-editorial", notes, window, cx).text();
            let notes_hover_st =
                window.use_keyed_state("editorial-snippet-hover-st", cx, |_, _| false);
            let notes_hovered = *notes_hover_st.read(cx);
            let notes_hover_t = spring(
                "editorial-snippet-hover",
                if notes_hovered { 1.0_f32 } else { 0.0 },
                ROW_HOVER_SPRING.with_travel(!theme.reduce_motion),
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
                .role(Role::Button)
                .focusable()
                .focus_visible(|style| style.text_color(theme.accent_text))
                .text_size(px(12.5))
                .line_height(relative(1.48))
                .line_clamp(3)
                .text_ellipsis()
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
    let album_extras = (collection.kind == CollectionKind::Album).then(|| {
        album_details::render(
            app,
            collection,
            !pending && error.is_none(),
            tracklist_width,
            compact_hero,
            window,
            cx,
        )
    });

    let mut hero = Some(
        div()
            .on_mouse_down(
                MouseButton::Right,
                menu_trigger(cx.weak_entity(), MenuTarget::collection(collection)),
            )
            .mb_7()
            .flex_none()
            .flex()
            .flex_col()
            .gap_3p5()
            .child(
                div()
                    .flex()
                    .items_start()
                    .gap(px(hero_gap))
                    .child(
                        ArtworkReveal::new(
                            format!("collection-hero-cover-{}", collection.id),
                            cover,
                            app.placeholder_cover(),
                            px(cover_size),
                            px(14.),
                            theme,
                        )
                        .elevated(),
                    )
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
                        .children(collection_credit(
                            "hero-collection-credit",
                            div()
                                .font(display_font())
                                .text_size(px(artist_size))
                                .line_height(relative(1.22)),
                            collection,
                            true,
                            app,
                            window,
                            cx,
                        ))
                        .children(metadata_row)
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
                                    .opacity(0.5 + 0.5 * shuffle_t)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .when(can_shuffle, |button| {
                                        button.on_click(cx.listener(|this, _, _, cx| {
                                            this.shuffle_collection(cx)
                                        }))
                                    })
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
                                    .opacity(0.5 + 0.5 * playable_t)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .gap_2()
                                    .text_color(theme.primary_button_fg)
                                    .text_size(px(14.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .when(can_play, |button| {
                                        button.on_click(cx.listener(|this, _, _, cx| {
                                            this.play_collection(cx)
                                        }))
                                    })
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
    );
    let mut footer = app.render_playlist_footer(collection, tracklist_width, window, cx);
    let mut album_extras = album_extras;
    let items = CollectionStageItems {
        collection,
        tracks_visible: !pending || !collection.tracks.is_empty(),
        status: error.is_some(),
        album_extras: album_extras.is_some(),
        footer: footer.is_some(),
    };
    animate_track_jump(app, &items, pending, theme, window, cx);

    let rows = (!collection.tracks.is_empty()).then(|| {
        TracklistRows::new(
            collection,
            app,
            theme,
            album_column_width,
            &reveal,
            window,
            cx,
        )
    });
    let track_viewport = rows.as_ref().map(|_| {
        TrackViewport::prepare(
            collection,
            app,
            album_column_width > 1.,
            cx.weak_entity(),
            window,
            cx,
        )
    });
    let lazy_rows = rows
        .as_ref()
        .zip(track_viewport.as_ref())
        .filter(|_| !window.is_a11y_active())
        .map(|(rows, track_viewport)| {
            let app = cx.weak_entity();
            let rows = rows.clone();
            let collection_id = collection.id.clone();
            let track_viewport = track_viewport.clone();
            Rc::new(move |index: usize, window: &mut Window, cx: &mut App| {
                app.update(cx, |app, cx| {
                    app.active_collection()
                        .filter(|collection| {
                            collection.id == collection_id && index < collection.tracks.len()
                        })
                        .map(|collection| {
                            rows.render(app, collection, index, Some(&track_viewport), window, cx)
                        })
                })
                .ok()
                .flatten()
            }) as Rc<DeferredTrackRenderer>
        });
    let children = items.iter().map(|item| match item {
        CollectionStageItem::Hero => hero.take().unwrap().into_any_element(),
        CollectionStageItem::Disc {
            number,
            first_track,
        } => section_heading(format!("Disc {number}"), &theme)
            .flex_none()
            .pb_2()
            .when(first_track != 0, |heading| heading.pt_4())
            .opacity(reveal.read(cx).opacity(first_track))
            .into_any_element(),
        CollectionStageItem::Track(index) => {
            let rows = rows.as_ref().unwrap();
            if let Some((build, track_viewport)) = lazy_rows.as_ref().zip(track_viewport.as_ref()) {
                track_viewport.reserve(index, rows.row_height, build.clone())
            } else {
                rows.render(app, collection, index, track_viewport.as_ref(), window, cx)
            }
        }
        CollectionStageItem::Empty => div()
            .flex_none()
            .py_12()
            .text_color(theme.text_secondary)
            .child("No tracks")
            .into_any_element(),
        CollectionStageItem::Status => app.catalog_error_status(error.unwrap(), cx),
        CollectionStageItem::AlbumExtras => album_extras.take().unwrap().into_any_element(),
        CollectionStageItem::Footer => footer.take().unwrap().into_any_element(),
    });

    div()
        .flex_1()
        .h_full()
        .relative()
        .flex()
        .flex_col()
        .overflow_hidden()
        // The hero and rows scroll beneath the floating toolbar and fixed edge blur.
        .child(
            div()
                .id("collection-scroll")
                .flex_1()
                .overflow_y_scroll()
                .track_scroll(app.stage_scroll())
                .restrict_scroll_to_axis()
                .px(px(stage_px))
                .pt(px(COLLECTION_TOP_INSET))
                .pb(px(COLLECTION_BOTTOM_INSET))
                .flex()
                .flex_col()
                .children(children),
        )
        .child(scroll_edge_blur(
            app.stage_scroll(),
            Axis::Vertical,
            app.displayed_ambient_stops(),
            crate::theme::STAGE_SCROLL_EDGE_LENGTHS,
        ))
        .when(pending && error.is_none(), |stage| {
            stage.children(app.collection_loading_status(window, cx))
        })
        .into_any_element()
}

fn collection_credit(
    key: &'static str,
    credit: Div,
    collection: &Collection,
    interactive: bool,
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Option<AnyElement> {
    let subtitle = collection.subtitle.trim();
    if subtitle.is_empty() {
        return None;
    }
    let theme = app.theme();
    let credit = credit.child(subtitle.to_owned());
    let Some(artist_id) = app.artist_id_for(collection) else {
        return Some(credit.text_color(theme.text_secondary).into_any_element());
    };
    let hover = window.use_keyed_state((ElementId::from(key), "hover"), cx, |_, _| false);
    let strength = spring(
        (key, "hover"),
        f32::from(interactive && *hover.read(cx)),
        ROW_HOVER_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let color = theme
        .accent_text
        .blend(theme.text_primary.alpha(0.28 * strength));
    let menu = MenuTarget::artist(&artist_id);
    let intent = interactive.then(|| ArtworkIntentTarget::artist(cx.weak_entity(), &artist_id));
    Some(
        Link::new(key)
            .min_w_0()
            .disabled(!interactive)
            .when(interactive, |link| menu.bind(link, cx.weak_entity()))
            .when_some(intent.clone(), |link, target| target.track_pointer(link))
            .cursor_pointer()
            .focus_visible(|style| style.opacity(0.72))
            .on_hover(move |entered, _, cx| {
                if let Some(intent) = &intent {
                    intent.hover_changed(*entered, cx);
                }
                if hover.read(cx) != entered {
                    hover.update(cx, |hover, cx| {
                        *hover = *entered;
                        cx.notify();
                    });
                }
            })
            .on_activate(cx.listener(move |app, _, _, cx| app.select_artist(&artist_id, cx)))
            .child(credit.text_color(color))
            .into_any_element(),
    )
}

fn collection_metadata(
    collection: &Collection,
    pending: bool,
    theme: &CortlandTheme,
) -> Option<Div> {
    if collection.kind == CollectionKind::Playlist {
        return (!pending && !collection.tracks.is_empty())
            .then(|| metadata_text_item(collection_summary(&collection.tracks), theme));
    }

    let has_hi_res_lossless = collection
        .qualities
        .iter()
        .any(|quality| matches!(quality, AudioQuality::HiResLossless { .. }));
    let mut items = collection
        .genre
        .iter()
        .cloned()
        .chain(collection.release_year.map(|year| year.to_string()))
        .map(|label| metadata_text_item(label, theme))
        .chain(
            collection
                .qualities
                .iter()
                .filter(|quality| {
                    !(has_hi_res_lossless && matches!(quality, AudioQuality::Lossless { .. }))
                })
                .filter_map(|quality| metadata_quality_item(*quality, theme)),
        );
    let first = items.next()?;
    Some(
        items.fold(
            div()
                .pt_0p5()
                .flex()
                .flex_wrap()
                .items_center()
                .gap_1p5()
                .child(first),
            |row, item| {
                row.child(
                    div()
                        .h(px(15.))
                        .flex()
                        .items_center()
                        .child(div().size(px(3.)).rounded(RADIUS_FULL).bg(theme.text_muted)),
                )
                .child(item)
            },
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

fn metadata_quality_item(quality: AudioQuality, theme: &CortlandTheme) -> Option<Div> {
    let item = match quality {
        AudioQuality::LossyStereo => return None,
        AudioQuality::DolbyAtmos => div().flex().items_center().h(px(15.)).child(icon_wh(
            CortlandIcon::DolbyAtmos,
            px(78.),
            px(12.6),
            theme.text_secondary,
        )),
        AudioQuality::Aac256 | AudioQuality::DolbyAudio => {
            metadata_text_item(quality.badge_label().into(), theme)
        }
        AudioQuality::Lossless { .. } | AudioQuality::HiResLossless { .. } => div()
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
    };
    Some(item)
}

fn animate_track_jump(
    app: &CortlandApp,
    items: &CollectionStageItems<'_>,
    loading: bool,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) {
    let scroll = app.stage_scroll();
    let current = scroll.offset();
    let mut jump = app.track_jump.borrow_mut();
    let mut target = None;
    if let Some(request) = jump.as_ref().filter(|_| !loading) {
        if let Some(index) = items.jump_item_index(request) {
            // Navigation can reach the collection before its scroll children have been laid out.
            if let Some(row) = scroll.bounds_for_item(index) {
                target = Some(
                    (scroll.bounds().center().y - row.center().y)
                        .clamp(-scroll.max_offset().y, px(0.)),
                );
            } else {
                window.request_animation_frame();
            }
        } else {
            *jump = None;
        }
    }
    let offset = spring(
        "collection-track-jump",
        f32::from(target.unwrap_or(current.y)),
        TRACK_JUMP_SPRING.with_travel(target.is_some() && !theme.reduce_motion),
        window,
        cx,
    );
    if let Some(target) = target {
        scroll.set_offset(point(
            current.x,
            px(offset).clamp(-scroll.max_offset().y, px(0.)),
        ));
        if offset == f32::from(target) {
            *jump = None;
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
enum CollectionStageItem {
    Hero,
    Disc { number: u32, first_track: usize },
    Track(usize),
    Empty,
    Status,
    AlbumExtras,
    Footer,
}

struct CollectionStageItems<'a> {
    collection: &'a Collection,
    tracks_visible: bool,
    status: bool,
    album_extras: bool,
    footer: bool,
}

impl CollectionStageItems<'_> {
    fn iter(&self) -> impl Iterator<Item = CollectionStageItem> + '_ {
        use CollectionStageItem::*;

        let tracks = &self.collection.tracks;
        let show_discs = self.collection.kind == CollectionKind::Album
            && tracks.iter().any(|track| track.disc() > 1);
        let track_items = tracks
            .iter()
            .enumerate()
            .filter(|_| self.tracks_visible)
            .flat_map(move |(index, track)| {
                let number = track.disc();
                let starts_disc = show_discs && (index == 0 || tracks[index - 1].disc() != number);
                [
                    starts_disc.then_some(Disc {
                        number,
                        first_track: index,
                    }),
                    Some(Track(index)),
                ]
                .into_iter()
                .flatten()
            });
        std::iter::once(Hero)
            .chain(track_items)
            .chain((self.tracks_visible && tracks.is_empty()).then_some(Empty))
            .chain(self.status.then_some(Status))
            .chain(self.album_extras.then_some(AlbumExtras))
            .chain(self.footer.then_some(Footer))
    }

    fn jump_item_index(&self, jump: &TrackJump) -> Option<usize> {
        if !self.tracks_visible {
            return None;
        }
        let track_index = jump.index_in(&self.collection.tracks)?;
        if self.collection.kind == CollectionKind::Playlist {
            // The hero is the only item before playlist track occurrences.
            return Some(1 + track_index);
        }
        self.iter()
            .position(|item| item == CollectionStageItem::Track(track_index))
    }
}

#[cfg(test)]
mod tracklist_tests {
    use super::{CollectionStageItem::*, CollectionStageItems, TrackJump};
    use cortland_core::CollectionKind;

    #[test]
    fn disc_headers_keep_track_indices_and_only_appear_on_albums() {
        let mut collection = cortland_core::sample::sample_library().collections()[0].clone();
        collection.tracks.truncate(3);
        collection.tracks[2].disc_number = Some(2);
        let jump = TrackJump {
            id: collection.tracks[2].id.clone(),
            isrc: None,
            source_index: Some(2),
        };
        let album = CollectionStageItems {
            collection: &collection,
            tracks_visible: true,
            status: false,
            album_extras: true,
            footer: false,
        };
        assert!(album.iter().eq([
            Hero,
            Disc {
                number: 1,
                first_track: 0
            },
            Track(0),
            Track(1),
            Disc {
                number: 2,
                first_track: 2
            },
            Track(2),
            AlbumExtras,
        ]));
        assert_eq!(album.jump_item_index(&jump), Some(5));

        collection.kind = CollectionKind::Playlist;
        let playlist = CollectionStageItems {
            collection: &collection,
            tracks_visible: true,
            status: false,
            album_extras: false,
            footer: false,
        };
        assert!(playlist.iter().eq([Hero, Track(0), Track(1), Track(2)]));
        assert_eq!(playlist.jump_item_index(&jump), Some(3));
    }

    #[test]
    fn appending_tracks_preserves_duplicate_anchors_and_moves_the_footer() {
        let mut collection = cortland_core::sample::sample_library().collections()[0].clone();
        collection.kind = CollectionKind::Playlist;
        let track = collection.tracks[0].clone();
        collection.tracks = vec![track.clone(), track.clone()];
        let jump = TrackJump {
            id: track.id.clone(),
            isrc: None,
            source_index: Some(1),
        };
        let playlist = CollectionStageItems {
            collection: &collection,
            tracks_visible: true,
            status: true,
            album_extras: false,
            footer: true,
        };
        assert!(
            playlist
                .iter()
                .eq([Hero, Track(0), Track(1), Status, Footer])
        );
        assert_eq!(playlist.jump_item_index(&jump), Some(2));

        let mut appended = collection.clone();
        appended.tracks.push(track);
        let playlist = CollectionStageItems {
            collection: &appended,
            ..playlist
        };
        assert!(
            playlist
                .iter()
                .eq([Hero, Track(0), Track(1), Track(2), Status, Footer])
        );
        assert_eq!(playlist.jump_item_index(&jump), Some(2));
    }
}

#[derive(Clone)]
struct TracklistRows {
    theme: CortlandTheme,
    album_column_width: f32,
    reveal: Entity<StaggeredReveal>,
    waveform_gradient: Option<[(Hsla, Hsla); 6]>,
    placeholder: CoverImage,
    row_height: f32,
    can_play: bool,
}

impl TracklistRows {
    fn new(
        collection: &Collection,
        app: &CortlandApp,
        theme: CortlandTheme,
        album_column_width: f32,
        reveal: &Entity<StaggeredReveal>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let playlist = collection.kind == CollectionKind::Playlist;
        let waveform_gradient = (!playlist).then(|| app.active_backdrop().0.waveform_gradient);
        let placeholder = app.placeholder_cover();
        let appearance = &app.app_settings().appearance;
        let row_height = spring(
            (
                "tracklist-row-height",
                SharedString::from(collection.id.clone()),
            ),
            match (playlist, appearance.compact_tracklist) {
                (true, false) => SONG_ROW_HEIGHT,
                (true, true) => 3.125,
                (false, false) => 2.75,
                (false, true) => 2.375,
            },
            ROW_ACTIVE_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        Self {
            theme,
            album_column_width,
            reveal: reveal.clone(),
            waveform_gradient,
            placeholder,
            row_height,
            can_play: app.can_play_collection_row(collection),
        }
    }

    fn render(
        &self,
        app: &CortlandApp,
        collection: &Collection,
        idx: usize,
        track_viewport: Option<&TrackViewport>,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> AnyElement {
        let Self {
            theme,
            album_column_width,
            ref reveal,
            waveform_gradient,
            ref placeholder,
            row_height,
            can_play,
        } = *self;
        let pin = track_viewport.map(|rows| rows.pin(idx));
        let tracks = &collection.tracks;
        let playlist = collection.kind == CollectionKind::Playlist;
        let show_album = album_column_width > 1.;
        let appearance = &app.app_settings().appearance;
        let playback = app.playback_state();
        let track = &tracks[idx];
        let is_current = app.is_current_track(&track.id);
        let is_playing = is_current && playback.is_playing;
        let is_fav = app.is_track_favorited(&track.id);
        let track_id_fav = track.id.clone();

        let show_artist = playlist && !track.artist.trim().is_empty();
        let artist_link = (show_artist && app.can_open_track_artist(track)).then(|| {
            let id = app.track_artist_id(track).map(str::to_owned);
            let name = track.artist.clone();
            let action = cx.listener(move |app, _, _, cx| {
                app.open_artist_credit(id.as_deref(), &name, cx);
            });
            (
                Rc::new(action) as DestinationLinkAction,
                format!("Open artist {}", track.artist),
            )
        });
        let album_link = show_album
            .then(|| {
                let id = app.track_album_id(track)?.to_owned();
                let action = cx.listener(move |app, _, _, cx| app.select_collection(&id, cx));
                Some((
                    Rc::new(action) as DestinationLinkAction,
                    format!("Open album {}", track.album),
                ))
            })
            .flatten();

        let link_focus = track_viewport
            .map(|rows| {
                rows.link_focus(
                    idx,
                    &track.id,
                    artist_link.is_some(),
                    album_link.is_some(),
                    cx,
                )
            })
            .unwrap_or_default();
        let mut menu_target = MenuTarget::song(&track.id);
        if playlist {
            menu_target.playlist_row = Some((collection.id.clone(), idx));
        }
        let row = SpringTrackRow {
            swipe: SongQueueSwipe::for_song(app, &track.id, None, cx).map(|swipe| {
                if let Some(pin) = pin.clone() {
                    swipe.pin_while_swiping(move |active| pin.set_swipe(active))
                } else {
                    swipe
                }
            }),
            pin,
            on_menu: menu_trigger(cx.weak_entity(), menu_target),
            row_key: format!("{}-{}-{idx}", collection.id, track.id).into(),
            title: track.title.clone().into(),
            artist: show_artist.then(|| track.artist.clone()),
            album: show_album.then(|| track.album.clone()),
            explicit: track.explicit,
            duration: track.duration.as_secs(),
            leading: if let Some(waveform_gradient) = waveform_gradient {
                TrackRowLeading::Number {
                    number: track.number,
                    waveform_gradient,
                }
            } else {
                TrackRowLeading::Artwork {
                    cover: app.track_cover_art(track).clone(),
                    placeholder: placeholder.clone(),
                }
            },
            album_column_width,
            artist_link,
            album_link,
            focus: link_focus,
            is_current,
            is_playing,
            is_fav,
            show_divider: tracks
                .get(idx + 1)
                .is_some_and(|next| playlist || next.disc() == track.disc()),
            show_popularity_dot: appearance.show_popularity_dots && track.is_popular,
            row_height,
            theme,
            on_play: can_play.then(|| {
                Box::new(cx.listener(move |this, _, _, cx| {
                    this.play_active_collection_track(idx, cx);
                })) as ClickHandler
            }),
            on_fav: Box::new(cx.listener(move |this, _, _, cx| {
                cx.stop_propagation();
                this.toggle_favorite_track(&track_id_fav, cx);
            })),
        };
        div()
            .flex_none()
            .opacity(reveal.read(cx).opacity(idx))
            .relative()
            .children(
                playlist
                    .then(|| {
                        let size = rems(SONG_ROW_HEIGHT - SONG_ROW_ARTWORK_INSET)
                            .to_pixels(window.rem_size());
                        [
                            app.demand_cover(&track.id, track.artwork_url.as_deref(), size, cx),
                            app.demand_track_release_covers(track, cx.weak_entity()),
                        ]
                        .into_iter()
                        .flatten()
                    })
                    .into_iter()
                    .flatten(),
            )
            .child(row)
            .into_any_element()
    }
}

fn collection_summary(tracks: &[Track]) -> String {
    let count = tracks.len();
    let song_word = if count == 1 { "song" } else { "songs" };
    if count == 0 {
        return format!("{count} {song_word}");
    }
    let total_secs: u64 = tracks.iter().map(|track| track.duration.as_secs()).sum();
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

pub fn render_editorial_sheet(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let open = app.notes_expanded();
    let open_t = sheet_progress("editorial-sheet-open", open, theme, window, cx);

    if open_t < 0.01 {
        return div().into_any_element();
    }

    let Some(collection) = app.active_collection() else {
        return div().into_any_element();
    };
    let cover = app.cover_for(&collection.id);
    let notes = editorial_prose(Editorial::Collection(collection), open, app, window, cx);
    let notes_height =
        (window.viewport_size().height - rems(6.5).to_pixels(window.rem_size())).max(px(80.));
    let artwork = app.artwork_backdrop(&collection.id, collection.palette);
    let summary = app
        .collection_tracks_ready()
        .then(|| collection_summary(&collection.tracks));
    let album_details = collection.album_details.as_deref();
    let genres = (collection.kind == CollectionKind::Album)
        .then(|| {
            collection
                .genre
                .iter()
                .chain(
                    album_details
                        .into_iter()
                        .flat_map(|details| &details.additional_genres),
                )
                .cloned()
                .collect::<Vec<_>>()
                .join(", ")
        })
        .filter(|genres| !genres.is_empty());
    let release_label = (collection.kind == CollectionKind::Album)
        .then(|| release_date_label(collection.release_date.as_deref(), collection.release_year))
        .flatten();

    let (sheet, scroll_surface) = opaque_sheet(theme, artwork.artwork_tones);
    let scroll = scroll_handle("album-notes-scroll-handle", window, cx);
    let slide_y = (1.0 - open_t) * 20.0;
    let description = collection.editorial_notes.as_ref().map(|_| {
        vertical_scroll_viewport(
            div()
                .id("album-notes-scroll")
                .flex_1()
                .min_w_0()
                .max_h(notes_height)
                .overflow_y_scroll()
                .pr_7()
                .text_size(px(14.5))
                .line_height(relative(1.68))
                .text_color(theme.text_primary.alpha(0.88))
                .child(notes),
            &scroll,
            scroll_surface,
            crate::theme::COMPACT_SCROLL_EDGE_LENGTHS,
        )
        .flex_1()
    });
    let sheet_width = if description.is_some() {
        px(660.)
    } else {
        rems(19.).to_pixels(window.rem_size())
    };

    div()
        .id("editorial-sheet-scrim")
        .absolute()
        .inset_0()
        .when(open, |scrim| {
            scrim
                .occlude()
                .on_click(cx.listener(|this, _, _, cx| this.close_notes(cx)))
        })
        .bg(theme.sheet_scrim.alpha(theme.sheet_scrim.a * open_t))
        .flex()
        .items_center()
        .justify_center()
        .p_6()
        .child(
            sheet.id("editorial-sheet-card")
                .relative()
                .w_full()
                .max_w(sheet_width)
                .top(px(slide_y * 0.5))
                .opacity(if open { 1.0 } else { open_t })
                .p_7()
                .flex()
                .items_start()
                .gap_7()
                .when(open, |card| card.on_click(|_, _, cx| cx.stop_propagation()))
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
                                        .child(collection.title.clone()),
                                )
                                .children(collection_credit(
                                    "editorial-collection-credit",
                                    div().text_size(rems(0.875)),
                                    collection,
                                    open,
                                    app,
                                    window,
                                    cx,
                                ))
                                .child(
                                    div()
                                        .pt_2()
                                        .flex()
                                        .flex_col()
                                        .gap(px(2.))
                                        .when_some(genres, |el, genres| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(theme.text_secondary)
                                                    .child(genres),
                                            )
                                        })
                                        .when_some(release_label, |el, date| {
                                            el.child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .text_color(theme.text_secondary)
                                                    .child(date),
                                            )
                                        })
                                        .when_some(summary, |details, summary| details.child(
                                            div()
                                                .text_size(px(11.5))
                                                .text_color(theme.text_secondary)
                                                .child(summary),
                                        ))
                                        .children(
                                            album_details
                                                .and_then(|details| album_details::copyright(details, cx))
                                                .map(|notice| {
                                                    notice
                                                        .text_size(rems(0.71875))
                                                        .text_color(theme.text_secondary)
                                                }),
                                        ),
                                ),
                        ),
                )
                .children(description)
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
                        ).disabled(!open)),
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
    swipe: Option<SongQueueSwipe>,
    pin: Option<TrackInteractionPin>,
    row_key: SharedString,
    title: SharedString,
    artist: Option<String>,
    album: Option<String>,
    explicit: bool,
    duration: u64,
    leading: TrackRowLeading,
    album_column_width: f32,
    artist_link: Option<(DestinationLinkAction, String)>,
    album_link: Option<(DestinationLinkAction, String)>,
    focus: TrackLinkFocus,
    is_current: bool,
    is_playing: bool,
    is_fav: bool,
    show_divider: bool,
    show_popularity_dot: bool,
    row_height: f32,
    theme: CortlandTheme,
    on_menu: MenuTrigger,
    on_play: Option<ClickHandler>,
    on_fav: ClickHandler,
}

enum TrackRowLeading {
    Number {
        number: u32,
        waveform_gradient: [(Hsla, Hsla); 6],
    },
    Artwork {
        cover: CoverArt,
        placeholder: CoverImage,
    },
}

impl RenderOnce for SpringTrackRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let track_key = self.row_key;
        let interact = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("tr-state-{track_key}"))),
            cx,
            |_, _| TrackRowInteract::default(),
        );
        let snap = *interact.read(cx);

        let row_hover_t = spring(
            ("tr-hover", track_key.clone()),
            if snap.row_hovered { 1.0_f32 } else { 0.0 },
            ROW_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let active_t = spring(
            ("tr-active", track_key.clone()),
            if self.is_current { 1.0_f32 } else { 0.0 },
            ROW_ACTIVE_SPRING.with_travel(!self.theme.reduce_motion),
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
            HEART_FADE_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let heart_hover_t = spring(
            ("tr-hhover", track_key.clone()),
            if snap.heart_hovered { 1.0_f32 } else { 0.0 },
            HEART_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.2);
        let heart_press_t = spring(
            ("tr-hpress", track_key.clone()),
            if snap.heart_pressed { 1.0_f32 } else { 0.0 },
            HEART_PRESS_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        );
        let heart_pop_t = spring(
            ("tr-hpop", track_key.clone()),
            if self.is_fav { 1.0_f32 } else { 0.0 },
            HEART_POP_SPRING.with_travel(!self.theme.reduce_motion),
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

        let glyph = PlaybackGlyph::for_song(self.is_current, self.is_playing, snap.row_hovered);
        let playlist = matches!(self.leading, TrackRowLeading::Artwork { .. });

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
        let heart_down_pin = self.pin.clone();
        let heart_up_pin = self.pin.clone();
        let heart_up_out_pin = self.pin;

        let height = self.row_height;
        let popularity = spring(
            ("track-row-popularity", track_key.clone()),
            f32::from(self.show_popularity_dot),
            ROW_ACTIVE_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let indicator_id = SharedString::from(format!("collection-track-{track_key}"));
        let leading = match self.leading {
            TrackRowLeading::Artwork { cover, placeholder } => SongArtwork {
                id: indicator_id,
                cover,
                size: rems(height - SONG_ROW_ARTWORK_INSET).to_pixels(window.rem_size()),
                theme,
                glyph,
            }
            .revealed(placeholder)
            .into_any_element(),
            TrackRowLeading::Number {
                number,
                waveform_gradient,
            } => {
                let num_t = spring(
                    ("tr-num", track_key.clone()),
                    f32::from(matches!(glyph, PlaybackGlyph::Hidden)),
                    Spring::new(Duration::from_millis(160))
                        .with_damping(0.88)
                        .with_travel(!theme.reduce_motion),
                    window,
                    cx,
                )
                .clamp(0., 1.);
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
                                .child(number.to_string()),
                        )
                    })
                    .child(PlaybackIndicator {
                        id: indicator_id,
                        glyph,
                        size: px(13.),
                        color: theme.text_primary.alpha(0.94),
                        reduce_motion: theme.reduce_motion,
                        waveform_gradient: Some(waveform_gradient),
                        waveform_on_artwork: false,
                    })
                    .into_any_element()
            }
        };
        let popularity_dot = || {
            div().flex_none().size(px(4.)).rounded(RADIUS_FULL).bg(theme
                .text_muted
                .alpha((0.55 + row_hover_t * 0.25) * popularity))
        };

        let row = div()
            .id(SharedString::from(format!("track-row-{track_key}")))
            .h(rems(height))
            .flex_none()
            .when(playlist, |row| row.px_2().gap_3())
            .when(!playlist, |row| row.px_2p5().gap_2p5())
            .rounded(px(10.))
            .bg(row_bg)
            .flex()
            .items_center()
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
            .on_mouse_down(MouseButton::Right, self.on_menu)
            .when_some(self.on_play, |row, play| row.cursor_pointer().on_click(play))
            .when(!playlist, |row| {
                row.child(
                    div()
                        .w(px(8.))
                        .flex()
                        .justify_center()
                        .when(popularity > 0., |el| el.child(popularity_dot())),
                )
            })
            .child(leading)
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
                        SongRowText {
                            title: self.title,
                            title_weight: if self.is_current {
                                FontWeight::SEMIBOLD
                            } else if playlist {
                                FontWeight::MEDIUM
                            } else {
                                FontWeight::NORMAL
                            },
                            title_color: if self.is_current {
                                theme.text_primary
                            } else {
                                theme.text_primary.alpha(0.86 + row_hover_t * 0.14)
                            },
                            explicit: self.explicit,
                            title_accessory: (playlist && popularity > 0.).then(popularity_dot),
                            subtitle: self.artist.map(|artist| {
                                destination_link_with_focus(
                                    SharedString::from(format!("artist-{track_key}")),
                                    song_row_subtitle(artist, &theme),
                                    self.artist_link,
                                    self.focus.artist.as_ref(),
                                    &theme,
                                    window,
                                    cx,
                                )
                            }),
                        }
                        .into_div(&theme)
                        .pl(px(title_nudge)),
                    )
                    .when_some(self.album, |row, album| {
                        row.child(
                            div()
                                .w(px(self.album_column_width))
                                .flex_none()
                                .flex()
                                .opacity((self.album_column_width / 100.).clamp(0., 1.))
                                .child(destination_link_with_focus(
                                    ElementId::from(SharedString::from(format!("album-{track_key}"))),
                                    div()
                                        .truncate()
                                        .text_size(rems(0.8125))
                                        .text_color(theme.text_secondary)
                                        .child(album),
                                    self.album_link,
                                    self.focus.album.as_ref(),
                                    &theme,
                                    window,
                                    cx,
                                )),
                        )
                    })
                    // Spring-animated Favorite Heart: filled when favorited, hollow on hover, invisible at rest
                    .child(
                        div()
                            .id(SharedString::from(format!("fav-{track_key}")))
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
                                if let Some(pin) = &heart_down_pin {
                                    pin.set_heart(true);
                                }
                                heart_down_st.update(cx, |s, cx| {
                                    s.heart_pressed = true;
                                    cx.notify();
                                });
                            })
                            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                                if let Some(pin) = &heart_up_pin {
                                    pin.set_heart(false);
                                }
                                heart_up_st.update(cx, |s, cx| {
                                    s.heart_pressed = false;
                                    cx.notify();
                                });
                            })
                            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                                if let Some(pin) = &heart_up_out_pin {
                                    pin.set_heart(false);
                                }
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
                            .child(format_duration(self.duration)),
                    ),
            );
        match self.swipe {
            Some(swipe) => swipe
                .wrap(track_key, row, theme, window, cx)
                .into_any_element(),
            None => row.into_any_element(),
        }
    }
}
