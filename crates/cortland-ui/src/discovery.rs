use super::*;
use crate::{
    artwork::CardArtworkSize,
    assets::CortlandIcon,
    components::{
        artwork_caption::artwork_caption,
        artwork_intent::ArtworkIntentTarget,
        artwork_tile::{
            ArtworkTileLayout, TileCaption, TileCaptionStyle, album_subtitle_action,
            album_subtitle_destination, artwork_subtitle,
        },
        collection_play::CollectionPlay,
        destination_link::{DestinationLinkAction, destination_link_with_hover},
        glass::{ArtworkShape, SpringIconButton, icon},
        item_menu::{MenuSubject, MenuTarget, subject_menu_trigger},
        loading_indicator::loading_indicator,
        motion_artwork::{MotionArtwork, MotionArtworkShape},
        playback_glyph::PlaybackGlyph,
        section_viewport::{SectionKey, SectionSlots, SectionViewport},
        shelf::{Shelf, ShelfHeading, ShelfLayout},
        song_artwork::{PlaybackArtworkOverlay, playback_glyph_size},
        song_row_text::{SongRowText, song_row_subtitle},
    },
    theme::{
        ARTWORK_CAPTION_INSET, ARTWORK_CAPTION_LINE_HEIGHT, ARTWORK_CAPTION_LINES,
        ARTWORK_CORNER_FRACTION, BROWSE_COVER_TILE_SCALE, CortlandTheme, MIX_ARTWORK_SIZE,
        MUSIC_VIDEO_ARTWORK_SIZE, browse_page_inset,
    },
};
use cortland_core::{
    CatalogResults, CoreError, DiscoveryFeed, DiscoveryItem, DiscoveryLayout, DiscoveryLink,
    DiscoverySection,
};
use gpui_kit::base::{Spring, spring};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

const MUSIC_VIDEO_ASPECT: f32 =
    MUSIC_VIDEO_ARTWORK_SIZE.0 as f32 / MUSIC_VIDEO_ARTWORK_SIZE.1 as f32;
/// Pages whose section geometry stays available for a return visit.
const RETAINED_PAGES: usize = 32;
const STATION_CARD_ARTWORK_SIZE: CardArtworkSize = CardArtworkSize::Natural(640);

#[derive(Default)]
pub(super) struct DiscoveryState {
    pages: HashMap<DiscoveryPage, DiscoveryLoad>,
    /// Most recently used last.
    sections: RefCell<Vec<(SharedString, Rc<RefCell<SectionSlots>>)>>,
}

impl DiscoveryState {
    fn section_slots(&self, page: SharedString) -> Rc<RefCell<SectionSlots>> {
        let mut pages = self.sections.borrow_mut();
        let entry = match pages.iter().position(|(id, _)| *id == page) {
            Some(index) => pages.remove(index),
            None => (page, Rc::default()),
        };
        if pages.len() == RETAINED_PAGES {
            pages.remove(0);
        }
        let slots = entry.1.clone();
        pages.push(entry);
        slots
    }
}

enum DiscoveryLoad {
    Loading,
    Preview {
        feed: DiscoveryFeed,
        batches: Batches,
    },
    Ready {
        feed: DiscoveryFeed,
        retrying: bool,
        batches: Batches,
    },
    Failed(CoreError),
}

/// How many sections the page had after each delivery. Every batch fades in on arrival.
#[derive(Default)]
struct Batches(Vec<usize>);

impl Batches {
    fn deliver(&mut self, previous: &[DiscoverySection], next: &[DiscoverySection]) -> usize {
        let extends = !self.0.is_empty()
            && next.len() >= previous.len()
            && previous.iter().zip(next).all(|(a, b)| a.id == b.id);
        if !extends {
            self.0.clear();
        }
        self.0.push(next.len());
        if extends { previous.len() } else { 0 }
    }

    fn latest(&self) -> usize {
        self.0.len().saturating_sub(1)
    }

    fn containing(&self, section: usize) -> usize {
        self.0.partition_point(|&count| count <= section)
    }

    /// `progress` follows the latest batch, and the first batch belongs to the page's own reveal.
    fn opacity(batch: usize, progress: f32) -> f32 {
        (progress - batch as f32 + 1.).clamp(0., 1.)
    }
}

impl CortlandApp {
    pub(crate) fn section_viewport(
        &self,
        page: impl Into<SharedString>,
        window: &Window,
    ) -> SectionViewport {
        SectionViewport::new(
            self.discovery.section_slots(page.into()),
            self.stage_scroll(),
            &self.focus_handle,
            window,
        )
    }

    pub(super) fn discovery_requested(&self, page: DiscoveryPage) -> bool {
        self.discovery.pages.contains_key(&page)
    }

    pub(super) fn load_discovery(&mut self, page: DiscoveryPage, cx: &mut Context<Self>) {
        if self.live.is_none() || self.discovery_requested(page) {
            return;
        }
        self.discovery.pages.insert(page, DiscoveryLoad::Loading);
        self.request_discovery(page, cx);
    }

    fn request_discovery(&self, page: DiscoveryPage, cx: &mut Context<Self>) {
        self.catalog_request_progressively(
            cx,
            None,
            move |provider, publish| provider.discovery_progressively(page, publish),
            move |app, sections, _| {
                let (previous, mut batches) = match app.discovery.pages.get_mut(&page) {
                    Some(DiscoveryLoad::Loading) => Default::default(),
                    Some(DiscoveryLoad::Preview { feed, batches }) => {
                        (std::mem::take(feed), std::mem::take(batches))
                    }
                    _ => return,
                };
                let published = batches.deliver(&previous.sections, &sections);
                app.cache_discovery(&sections[published..]);
                app.discovery.pages.insert(
                    page,
                    DiscoveryLoad::Preview {
                        feed: DiscoveryFeed {
                            sections,
                            ..DiscoveryFeed::default()
                        },
                        batches,
                    },
                );
            },
            move |app, result, _| {
                let load = match result {
                    Ok(feed) => {
                        let (previous, mut batches) = match app.discovery.pages.get_mut(&page) {
                            Some(DiscoveryLoad::Preview { feed, batches }) => {
                                (std::mem::take(feed), std::mem::take(batches))
                            }
                            _ => Default::default(),
                        };
                        let published = batches.deliver(&previous.sections, &feed.sections);
                        app.cache_discovery(&feed.sections[published..]);
                        DiscoveryLoad::Ready {
                            feed,
                            retrying: false,
                            batches,
                        }
                    }
                    Err(error) => {
                        // Keep the last successful shelves when a refresh fails.
                        if let Some(DiscoveryLoad::Ready { retrying, .. }) =
                            app.discovery.pages.get_mut(&page)
                        {
                            *retrying = false;
                            return;
                        }
                        DiscoveryLoad::Failed(error)
                    }
                };
                app.discovery.pages.insert(page, load);
            },
        );
    }

    pub(super) fn retry_discovery(&mut self, page: DiscoveryPage, cx: &mut Context<Self>) {
        if self.live.is_none() {
            return;
        }
        match self.discovery.pages.get_mut(&page) {
            Some(
                DiscoveryLoad::Loading
                | DiscoveryLoad::Preview { .. }
                | DiscoveryLoad::Ready { retrying: true, .. },
            ) => return,
            Some(DiscoveryLoad::Ready { retrying, .. }) => *retrying = true,
            _ => {
                self.discovery.pages.insert(page, DiscoveryLoad::Loading);
            }
        }
        self.request_discovery(page, cx);
        cx.notify();
    }

    fn cache_discovery(&mut self, sections: &[DiscoverySection]) {
        if self.live.is_none() {
            return;
        }
        let mut results = CatalogResults::default();
        for section in sections {
            for item in &section.items {
                match item {
                    DiscoveryItem::Collection {
                        collection,
                        personal,
                        ..
                    } => {
                        if *personal {
                            results.library_playlist_ids.insert(collection.id.clone());
                            results
                                .library_matches
                                .insert(SearchResultId::collection(collection));
                        }
                        results.collections.push(collection.clone());
                    }
                    DiscoveryItem::Artist(artist) => results.artists.push(artist.clone()),
                    DiscoveryItem::Song(track) => results.tracks.push(track.clone()),
                    DiscoveryItem::MusicVideo(_)
                    | DiscoveryItem::Station { .. }
                    | DiscoveryItem::External { .. } => {}
                }
            }
        }
        self.cache_browse_results(results);
    }

    pub(super) fn render_discovery(
        &self,
        page: DiscoveryPage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let title = match page {
            DiscoveryPage::Home => crate::labels::HOME.text(),
            DiscoveryPage::New => crate::labels::NEW_MUSIC.text(),
            DiscoveryPage::Radio => crate::labels::RADIO.text(),
            DiscoveryPage::MadeForYou => crate::labels::MADE_FOR_YOU.text(),
        };
        let theme = self.theme;
        let load = self.discovery.pages.get(&page);
        let settled = matches!(
            load,
            Some(
                DiscoveryLoad::Preview { .. }
                    | DiscoveryLoad::Ready { .. }
                    | DiscoveryLoad::Failed(_)
            )
        );
        let reveal = spring(
            (title, "discovery-feed"),
            f32::from(settled),
            Spring::new(Duration::from_millis(220))
                .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let latest_batch = match load {
            Some(DiscoveryLoad::Preview { batches, .. } | DiscoveryLoad::Ready { batches, .. }) => {
                batches.latest()
            }
            _ => 0,
        };
        let batch_reveal = spring(
            (title, "discovery-remaining-shelves"),
            latest_batch as f32,
            Spring::new(Duration::from_millis(220))
                .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        );
        let append_reveal = Batches::opacity(latest_batch, batch_reveal);
        let stage = self.viewport_metrics(window).stage_w;
        let inset = browse_page_inset(stage).to_pixels(window.rem_size());
        let content = match load {
            None if self.live.is_none() => {
                discovery_message("Connect Apple Music to explore this page.", theme)
                    .px(inset)
                    .into_any_element()
            }
            None | Some(DiscoveryLoad::Loading) => {
                return div()
                    .relative()
                    .size_full()
                    .child(self.browse_page(title, div().into_any_element(), window))
                    .child(self.catalog_loading_status())
                    .into_any_element();
            }
            Some(DiscoveryLoad::Failed(error)) if !error.can_retry_read() => div()
                .px(inset)
                .opacity(reveal)
                .child(self.catalog_error_status(error, cx))
                .into_any_element(),
            Some(DiscoveryLoad::Failed(_)) => self
                .discovery_retry_status(page, "Couldn’t load this page.", false, window, cx)
                .px(inset)
                .opacity(reveal)
                .into_any_element(),
            Some(
                DiscoveryLoad::Preview { feed, batches }
                | DiscoveryLoad::Ready { feed, batches, .. },
            ) => {
                let retrying = matches!(load, Some(DiscoveryLoad::Ready { retrying: true, .. }));
                let viewport = self.section_viewport(title, window);
                let mut content = div()
                    .w_full()
                    .min_w_0()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_7()
                    .opacity(reveal);
                let mut any_visible = false;
                for (index, section) in feed.sections.iter().enumerate() {
                    if self.skips_explicit() && section.items.iter().all(explicit_item) {
                        continue;
                    }
                    any_visible = true;
                    let id = SharedString::from(format!(
                        "discovery-section:{title}:{index}:{}",
                        section.id
                    ));
                    let shelf = viewport.shelf(
                        &id,
                        self.discovery_section_key(section, stage, window),
                        window,
                        cx,
                        |window, cx| self.render_discovery_section(&id, section, stage, window, cx),
                    );
                    let batch = batches.containing(index);
                    content = content.child(shelf.when(batch > 0, |shelf| {
                        shelf.opacity(Batches::opacity(batch, batch_reveal))
                    }));
                }
                if feed.account_required {
                    content = content.child(
                        discovery_message("Connect Apple Music for personalized listening.", theme)
                            .px(inset)
                            .opacity(append_reveal),
                    );
                } else if !any_visible {
                    content = content.child(discovery_message(
                        match page {
                            DiscoveryPage::MadeForYou => {
                                "Your mixes will appear as Apple Music gets to know your listening."
                            }
                            _ => "Apple Music has no content for this page right now.",
                        },
                        theme,
                    ).px(inset));
                }
                if feed.incomplete || retrying {
                    content = content.child(
                        self.discovery_retry_status(
                            page,
                            "Some sections couldn’t load.",
                            retrying,
                            window,
                            cx,
                        )
                        .px(inset)
                        .opacity(append_reveal),
                    );
                }
                content.into_any_element()
            }
        };
        self.browse_page_full_width(title, content, window)
    }

    fn discovery_retry_status(
        &self,
        page: DiscoveryPage,
        message: &'static str,
        retrying: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let retry = SpringIconButton::new(
            "discovery-retry",
            CortlandIcon::RotateCcw,
            28.,
            14.,
            false,
            theme.text_secondary,
            theme.row_hover,
            theme.row_hover,
            cx.listener(move |app, _, _, cx| app.retry_discovery(page, cx)),
        )
        .tooltip("Try again", theme)
        .disabled(retrying);
        let progress = spring(
            "discovery-retry-progress",
            f32::from(retrying),
            Spring::new(Duration::from_millis(160))
                .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let control = div()
            .relative()
            .flex_none()
            .child(div().opacity(1. - progress).child(retry))
            .when(progress > 0., |control| {
                control.child(
                    div()
                        .id("discovery-retry-progress")
                        .role(Role::Status)
                        .aria_label("Retrying Apple Music")
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(progress)
                        .child(loading_indicator(&theme, theme.text_secondary)),
                )
            });
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(discovery_message(message, theme))
            .child(control)
    }

    fn discovery_section_key(
        &self,
        section: &DiscoverySection,
        stage: f32,
        window: &Window,
    ) -> SectionKey {
        let rem = window.rem_size();
        let gutter = f32::from(browse_page_inset(stage).to_pixels(rem));
        // Details wrap across the page. Wide artwork shrinks its whole shelf to fit.
        let follows_page = section.detail.is_some()
            || section.items.iter().any(|item| {
                matches!(
                    item,
                    DiscoveryItem::MusicVideo(_) | DiscoveryItem::Station { .. }
                )
            });
        SectionKey {
            column_width: discovery_shelf_layout(section.layout, stage, gutter).column_width,
            rem,
            page_width: if follows_page { stage } else { 0. },
            // A recommendation heading carries artwork.
            variant: usize::from(self.skips_explicit())
                + 2 * usize::from(section.recommendation.is_some()),
            tab_stops: true,
        }
    }

    fn render_discovery_section(
        &self,
        section_key: &SharedString,
        section: &DiscoverySection,
        stage: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let inset = browse_page_inset(stage).to_pixels(window.rem_size());
        let gutter = f32::from(inset);
        let items = section
            .items
            .iter()
            .filter(|item| !self.skips_explicit() || !explicit_item(item))
            .collect::<Vec<_>>();
        let layout = discovery_shelf_layout(section.layout, stage, gutter);
        let layout = if matches!(
            section.layout,
            DiscoveryLayout::Covers | DiscoveryLayout::Stations
        ) {
            layout.with_column_aspects(items.iter().enumerate().map(|(index, item)| match item {
                DiscoveryItem::MusicVideo(_) => MUSIC_VIDEO_ASPECT,
                DiscoveryItem::Station { link, .. } if link.artwork_url.is_some() => {
                    self.station_card_aspect(
                        &discovery_artwork_key(section, &link.id),
                        format!("{section_key}:station-aspect:{index}"),
                        window,
                        cx,
                    )
                }
                _ => 1.,
            }))
        } else {
            layout
        };
        let rows = if section.layout == DiscoveryLayout::Rows {
            3
        } else {
            1
        };
        // Only dedicated song shelves continue through the other cards.
        let songs = shelf_song_queue(self.track_playback(), &items).map(|queue| {
            Rc::new(SongList {
                source: cortland_core::PlaybackList {
                    id: format!("discovery:{section_key}"),
                    title: section.title.clone(),
                },
                queue,
            })
        });
        let column_count = items.len().div_ceil(rows);
        let url = section.url.clone().map(|url| {
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                cx.open_url(&url);
            }
        });
        let heading = section.recommendation.as_ref().map_or_else(
            || section.title.as_str().into(),
            |subject| {
                ShelfHeading::recommendation(subject, Some(&section.title), self, window, cx)
                    .link_subject(subject, cx)
            },
        );
        let columns: Vec<_> = (0..column_count)
            .map(|i| size(px(layout.width_for_column(i)), px(layout.column_width)))
            .collect();
        let shelf = Shelf::render_lazy_optional(
            section_key.clone(),
            heading,
            layout,
            column_count,
            |column_index, window, cx| {
                let start = column_index * rows;
                let end = (start + rows).min(items.len());
                let chunk = &items[start..end];
                let column = columns[column_index];
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .children(chunk.iter().enumerate().map(|(row_index, item)| {
                        // One provider resource can appear repeatedly within a shelf.
                        let card_key = format!("{section_key}:card:{}", start + row_index);
                        let origin = songs
                            .as_ref()
                            .map(|list| SongOrigin::Shelf(list.clone(), start + row_index));
                        self.render_browse_card(
                            card_key,
                            Some(section),
                            (item, origin),
                            column,
                            window,
                            cx,
                        )
                    }))
                    .into_any_element()
            },
            self.theme,
            self.displayed_ambient_stops(),
            url,
            window,
            cx,
        );
        div()
            .w_full()
            .min_w_0()
            .flex_none()
            .when_some(section.detail.clone(), |parent, detail| {
                parent.child(discovery_message(detail, self.theme).px(inset).pb_2())
            })
            .child(shelf)
    }

    pub(crate) fn music_video_artwork_height(width: f32) -> f32 {
        width / MUSIC_VIDEO_ASPECT
    }

    pub(crate) fn render_music_video_card(
        &self,
        card_key: String,
        video: &DiscoveryLink,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.render_browse_card(
            card_key,
            None,
            (&DiscoveryItem::MusicVideo(video.clone()), None),
            size(px(width), px(Self::music_video_artwork_height(width))),
            window,
            cx,
        )
    }

    fn station_card_aspect(
        &self,
        artwork_key: &str,
        animation_key: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> f32 {
        let aspect = self.browse_card_art(artwork_key).map_or(1., |art| {
            let size = art.image.size();
            size.width.0 as f32 / size.height.0 as f32
        });
        spring(
            ElementId::from(animation_key),
            aspect,
            Spring::new(Duration::from_millis(185))
                .with_damping(1.)
                .with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
    }

    fn render_browse_card(
        &self,
        card_key: String,
        section: Option<&DiscoverySection>,
        (item, origin): (&DiscoveryItem, Option<SongOrigin>),
        column: Size<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let is_artist = matches!(item, DiscoveryItem::Artist(_));
        let is_video = matches!(item, DiscoveryItem::MusicVideo(_));
        let is_station = matches!(item, DiscoveryItem::Station { .. });
        let (id, title, subtitle, glyph, action): (
            &str,
            &str,
            &str,
            CortlandIcon,
            DestinationLinkAction,
        ) = match item {
            DiscoveryItem::Collection { collection, .. } => (
                &collection.id,
                &collection.title,
                if self.shows_collection_tile_subtitle(collection) {
                    &collection.subtitle
                } else {
                    ""
                },
                CortlandIcon::Albums,
                Rc::new(cx.listener({
                    let id = collection.id.clone();
                    move |app, _, _, cx| app.select_collection(&id, cx)
                })),
            ),
            DiscoveryItem::Artist(artist) => (
                &artist.portrait_id,
                &artist.name,
                artist.genre.as_deref().unwrap_or_default(),
                CortlandIcon::Artists,
                Rc::new(cx.listener({
                    let id = artist.id.clone();
                    move |app, _, _, cx| app.select_artist(&id, cx)
                })),
            ),
            DiscoveryItem::Song(track) => (
                &track.id,
                &track.title,
                &track.artist,
                CortlandIcon::Songs,
                Rc::new(cx.listener({
                    let id = track.id.clone();
                    let origin = origin.clone();
                    move |app, _, _, cx| match &origin {
                        Some(origin) => app.play_song_origin(origin, &id, true, cx),
                        None => app.play_or_toggle_track(&id, cx),
                    }
                })),
            ),
            DiscoveryItem::MusicVideo(link) | DiscoveryItem::Station { link, .. } => (
                &link.id,
                &link.title,
                link.subtitle.as_deref().unwrap_or_default(),
                if is_station {
                    CortlandIcon::Radio
                } else {
                    CortlandIcon::Play
                },
                Rc::new(cx.listener({
                    let link = link.clone();
                    move |app, _, _, cx| {
                        if is_station {
                            app.play_station(link.clone(), cx);
                        } else {
                            app.play_music_video(link.clone(), cx);
                        }
                    }
                })),
            ),
            DiscoveryItem::External { link, .. } => (
                &link.id,
                &link.title,
                link.subtitle.as_deref().unwrap_or_default(),
                CortlandIcon::Radio,
                {
                    let url = link.url.clone();
                    Rc::new(move |_, _, cx| cx.open_url(&url))
                },
            ),
        };
        let key = format!("{card_key}:{id}");
        let discovery_layout = section.map(|section| section.layout);
        let natural_station = is_station
            && matches!(
                discovery_layout,
                Some(DiscoveryLayout::Covers | DiscoveryLayout::Stations | DiscoveryLayout::Rows)
            );
        let artwork_key = match section {
            _ if is_video => format!("music-video-{id}"),
            Some(section) => discovery_artwork_key(section, id),
            None => key.clone(),
        };
        let mix = match item {
            DiscoveryItem::Collection {
                collection,
                mix: Some(mix),
                ..
            } if discovery_layout != Some(DiscoveryLayout::Rows) => Some((mix, collection)),
            _ => None,
        };
        let width = column.width;
        let size = match discovery_layout {
            Some(DiscoveryLayout::Rows) => {
                let aspect = if is_video {
                    MUSIC_VIDEO_ASPECT
                } else if natural_station {
                    self.station_card_aspect(&artwork_key, format!("{key}:aspect"), window, cx)
                } else {
                    1.
                };
                size(px(46. * aspect), px(46.))
            }
            _ if natural_station => column,
            _ if is_artist => size(width, width),
            _ if is_video => size(width, width / MUSIC_VIDEO_ASPECT),
            _ if mix.is_some() => size(
                width,
                width * MIX_ARTWORK_SIZE.1 as f32 / MIX_ARTWORK_SIZE.0 as f32,
            ),
            Some(DiscoveryLayout::Feature) => size(width, width * 0.5625),
            Some(DiscoveryLayout::Portrait) => size(width, width * 1.16),
            _ => size(width, width),
        };
        let cover_key = if matches!(
            item,
            DiscoveryItem::MusicVideo(_)
                | DiscoveryItem::Station { .. }
                | DiscoveryItem::External { .. }
        ) {
            artwork_key.as_str()
        } else {
            id
        };
        let feature_card = mix.is_some()
            || is_video
            || natural_station
            || (!is_artist
                && matches!(
                    discovery_layout,
                    Some(DiscoveryLayout::Feature | DiscoveryLayout::Portrait)
                ));
        let feature = match item {
            DiscoveryItem::Collection { feature, .. }
            | DiscoveryItem::Station { feature, .. }
            | DiscoveryItem::External { feature, .. } => feature.as_ref(),
            _ => None,
        };
        let editorial_art = match (mix, discovery_layout) {
            _ if is_artist => None,
            (Some((mix, _)), _) => mix
                .artwork_url
                .as_deref()
                .map(|url| (url, MIX_ARTWORK_SIZE)),
            _ if is_video => {
                discovery_item_artwork(item).map(|url| (url, MUSIC_VIDEO_ARTWORK_SIZE))
            }
            (_, Some(DiscoveryLayout::Portrait)) => {
                discovery_item_artwork(item).map(|url| (url, (384, 448)))
            }
            (_, Some(DiscoveryLayout::Feature)) => feature
                .and_then(|feature| feature.artwork_url.as_deref())
                .map(|url| (url, (576, 324))),
            _ => None,
        };
        let card_art = if natural_station {
            discovery_item_artwork(item).map(|url| (url, STATION_CARD_ARTWORK_SIZE))
        } else {
            editorial_art.map(|(url, size)| (url, CardArtworkSize::Fixed(size)))
        };
        let artwork_intent = match card_art {
            Some((url, size)) => self.demand_browse_card(&artwork_key, url, size, cx),
            None if is_video => None,
            None => self.demand_cover(cover_key, discovery_item_artwork(item), size.width, cx),
        };
        let baked = feature_card
            .then(|| self.browse_card_art(&artwork_key))
            .flatten();
        let fallback_intent = (mix.is_some() && editorial_art.is_some() && baked.is_none())
            .then(|| self.demand_cover(cover_key, discovery_item_artwork(item), size.width, cx))
            .flatten();
        let registered_intent = (!is_video && baked.is_none() && artwork_intent.is_none())
            .then(|| self.demand_registered_cover(cover_key, cx))
            .flatten();
        let artwork = baked.or_else(|| (!is_video).then(|| self.cached_cover(cover_key)).flatten());
        let image_t = spring(
            (ElementId::from(key.clone()), "artwork"),
            f32::from(artwork.is_some()),
            Spring::new(Duration::from_millis(165))
                .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let side = size.width.min(size.height);
        let shape = if is_artist {
            ArtworkShape::Artist
        } else {
            ArtworkShape::Cover(side * ARTWORK_CORNER_FRACTION)
        };
        let radius = shape.radius(side);
        let caption = mix.and_then(|(mix, collection)| {
            mix.description
                .as_deref()
                .or(collection.editorial_notes.as_deref())
        });
        let caption_overlay = caption
            .map(|caption| artwork_caption(key.clone().into(), caption, radius, theme, window, cx));
        let motion = mix
            .filter(|_| !theme.reduce_motion && !cx.reduce_motion())
            .and_then(|(mix, _)| {
                Some(MotionArtwork::in_viewport(
                    key.clone().into(),
                    self.live.as_ref()?.provider.clone(),
                    mix.motion_url.clone()?,
                    MotionArtworkShape::Rounded(radius),
                    0.5,
                    window,
                    cx,
                ))
            });
        let placeholder_glyph_size = rems(1.25).to_pixels(window.rem_size());
        let artwork_frame = div()
            .relative()
            .children(artwork_intent)
            .children(fallback_intent)
            .children(registered_intent)
            .flex_none()
            .w(size.width)
            .h(size.height)
            .flex()
            .justify_center()
            .when_else(
                mix.is_some(),
                |frame| frame.items_start().rounded(radius).bg(theme.glass_frosted),
                |frame| frame.items_center(),
            );
        let image_size = if feature_card && baked.is_none() && artwork.is_some() {
            let side = size.width.min(size.height);
            gpui_kit::size(side, side)
        } else {
            size
        };
        let glyph_size =
            playback_glyph_size(image_size.width.min(image_size.height), window.rem_size());
        let explicit = explicit_item(item);
        let compact_caption = discovery_layout == Some(DiscoveryLayout::Covers) && mix.is_none();
        let label = if matches!(item, DiscoveryItem::Song(_)) {
            SongRowText {
                title: title.to_owned().into(),
                title_weight: FontWeight::MEDIUM,
                title_color: theme.text_primary,
                explicit,
                title_accessory: None,
                subtitle: (!subtitle.is_empty())
                    .then(|| song_row_subtitle(subtitle.to_owned(), &theme).into_any_element()),
            }
            .into_div(&theme)
            .pt_0()
        } else {
            let style = match discovery_layout {
                Some(DiscoveryLayout::Feature) => TileCaptionStyle::Feature,
                _ if compact_caption => TileCaptionStyle::Compact,
                _ => TileCaptionStyle::Browse,
            };
            let subtitle = (mix.is_none() && !subtitle.is_empty()).then(|| {
                let size = style.subtitle_size();
                if let DiscoveryItem::Collection { collection, .. } = item
                    && let Some(id) = album_subtitle_destination(self, collection)
                {
                    return artwork_subtitle(
                        &key,
                        subtitle.to_owned(),
                        None,
                        size,
                        album_subtitle_action(collection, id, cx),
                        &theme,
                        (window, cx),
                    );
                }
                TileCaption::plain_subtitle(subtitle.to_owned(), size, &theme)
            });
            TileCaption {
                title,
                explicit,
                style,
                heading: feature.and_then(|feature| feature.heading.as_deref()),
                subtitle,
                description: feature.and_then(|feature| feature.description.as_deref()),
            }
            .render(&theme)
        };
        let layout = if discovery_layout == Some(DiscoveryLayout::Rows) {
            ArtworkTileLayout::Row
        } else {
            ArtworkTileLayout::Shelf
        };
        let disabled = matches!(item, DiscoveryItem::Song(track) if !self.can_play_song(track));
        let playback = match item {
            DiscoveryItem::Song(track) if !disabled => {
                Some((self.is_current_track(&track.id), self.playback.is_playing))
            }
            DiscoveryItem::MusicVideo(link) | DiscoveryItem::Station { link, .. } => {
                let state = if is_station {
                    self.station_playback(&link.id, cx)
                } else {
                    self.music_video_playback(&link.id, cx)
                };
                Some((
                    state != MusicVideoPlayback::Closed,
                    state == MusicVideoPlayback::Playing,
                ))
            }
            _ => None,
        };
        let accessible_label = if let Some((current, playing)) = playback {
            let action = if current && playing {
                crate::labels::PAUSE.text()
            } else {
                crate::labels::PLAY.text()
            };
            format!("{action} {title}")
        } else if matches!(item, DiscoveryItem::External { .. }) {
            format!("Open {title} in Apple Music")
        } else {
            title.to_owned()
        };
        let accessible_label = if explicit {
            format!("{accessible_label}, Explicit")
        } else {
            accessible_label
        };
        let collection = match item {
            DiscoveryItem::Collection { collection, .. }
                if discovery_layout != Some(DiscoveryLayout::Rows) =>
            {
                Some(collection)
            }
            _ => None,
        };
        let menu = match item {
            DiscoveryItem::Collection { collection, .. } => {
                Some(MenuTarget::collection(collection))
            }
            DiscoveryItem::Artist(artist) => Some(MenuTarget::artist(&artist.id)),
            DiscoveryItem::Song(track) => Some(MenuTarget::song(&track.id).with_origin(origin)),
            DiscoveryItem::MusicVideo(video) => Some(MenuTarget::music_video(video)),
            DiscoveryItem::Station { .. } | DiscoveryItem::External { .. } => None,
        };
        let app = cx.weak_entity();
        destination_link_with_hover(
            key.clone(),
            |hovered| {
                let indicator = playback
                    .map(|(current, playing)| PlaybackGlyph::for_song(current, playing, hovered));
                let thumb = div()
                    .relative()
                    .w(image_size.width)
                    .h(image_size.height)
                    .when_some(artwork, |thumb, art| {
                        thumb.child(
                            if is_artist {
                                shape.image(art.image.clone(), side)
                            } else {
                                img(art.image.clone())
                                    .size_full()
                                    .object_fit(if natural_station {
                                        ObjectFit::Contain
                                    } else {
                                        ObjectFit::Fill
                                    })
                            }
                            .opacity(image_t),
                        )
                    })
                    .children(indicator.map(|glyph| PlaybackArtworkOverlay {
                        id: key.clone().into(),
                        artwork: artwork.cloned(),
                        size: glyph_size,
                        theme,
                        glyph,
                    }));
                let placeholder = div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .bg(theme.glass_frosted)
                    .opacity(1. - image_t)
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(
                        indicator.is_none_or(|glyph| matches!(glyph, PlaybackGlyph::Hidden)),
                        |placeholder| {
                            placeholder.child(icon(glyph, placeholder_glyph_size, theme.text_muted))
                        },
                    );
                let play = collection.map(|collection| {
                    let play = CollectionPlay::new(
                        key,
                        &collection.id,
                        &collection.title,
                        app.clone(),
                        hovered,
                        theme,
                    );
                    if caption.is_some() {
                        play.with_bottom(
                            ARTWORK_CAPTION_INSET
                                + rems(
                                    ARTWORK_CAPTION_LINE_HEIGHT * ARTWORK_CAPTION_LINES as f32
                                        + 0.25,
                                ),
                        )
                    } else {
                        play
                    }
                });
                layout.render(
                    artwork_frame
                        .child(placeholder)
                        .child(thumb)
                        .children(motion)
                        .children(caption_overlay)
                        .children(play),
                    label,
                    &theme,
                )
            },
            (action, accessible_label),
            match item {
                DiscoveryItem::Collection { .. } => {
                    Some(ArtworkIntentTarget::new(cx.weak_entity(), id))
                }
                DiscoveryItem::Artist(artist) => {
                    Some(ArtworkIntentTarget::artist(cx.weak_entity(), &artist.id))
                }
                _ => None,
            },
            &theme,
            window,
            cx,
        )
        .disabled(disabled)
        .when_some(menu, |link, target| target.bind(link, app.clone()))
        .when_some(
            match item {
                DiscoveryItem::Station { link, .. } => Some(link),
                _ => None,
            },
            |card, station| {
                card.on_mouse_down(
                    MouseButton::Right,
                    subject_menu_trigger(app, MenuSubject::Station(Rc::new(station.clone()))),
                )
            },
        )
        .into_any_element()
    }
}

fn discovery_shelf_layout(layout: DiscoveryLayout, stage: f32, gutter: f32) -> ShelfLayout {
    let inner = stage - 2. * gutter;
    match layout {
        DiscoveryLayout::Covers => {
            ShelfLayout::scaled_cards(stage, gutter, inner < 600., BROWSE_COVER_TILE_SCALE)
        }
        DiscoveryLayout::Portrait => ShelfLayout::editorial(stage, gutter, 224.),
        DiscoveryLayout::Feature => {
            ShelfLayout::editorial(stage, gutter, (inner * 0.68).clamp(340., 540.))
        }
        DiscoveryLayout::Stations => ShelfLayout::editorial(stage, gutter, 164.),
        DiscoveryLayout::Rows => ShelfLayout::rows(stage, gutter, inner < 600.),
    }
}

fn shelf_song_queue(scope: TrackPlayback, items: &[&DiscoveryItem]) -> Option<Vec<QueuedTrack>> {
    let tracks = items
        .iter()
        .map(|item| match item {
            DiscoveryItem::Song(track) => Some(track),
            _ => None,
        })
        .collect::<Option<Vec<_>>>()?;
    Some(collect_queue(scope, tracks))
}

fn explicit_item(item: &DiscoveryItem) -> bool {
    match item {
        DiscoveryItem::Collection { collection, .. } => collection.is_explicit(),
        DiscoveryItem::Song(track) => track.explicit,
        _ => false,
    }
}

fn discovery_artwork_key(section: &DiscoverySection, id: &str) -> String {
    format!("discovery-{}-{id}", section.id)
}

fn discovery_item_artwork(item: &DiscoveryItem) -> Option<&str> {
    match item {
        DiscoveryItem::Collection { collection, .. } => collection.artwork_url.as_deref(),
        DiscoveryItem::Artist(artist) => artist.artwork_url.as_deref(),
        DiscoveryItem::Song(track) => track.artwork_url.as_deref(),
        DiscoveryItem::MusicVideo(link)
        | DiscoveryItem::Station { link, .. }
        | DiscoveryItem::External { link, .. } => link.artwork_url.as_deref(),
    }
}

fn discovery_message(text: impl Into<SharedString>, theme: CortlandTheme) -> Div {
    div()
        .text_sm()
        .text_color(theme.text_secondary)
        .child(text.into())
}

#[cfg(test)]
mod tests {
    use super::{
        Batches, DiscoveryItem, DiscoveryLayout, DiscoverySection, DiscoveryState, RETAINED_PAGES,
        Rc, sample_library, shelf_song_queue,
    };

    #[test]
    fn section_geometry_is_kept_for_recent_pages_only() {
        let state = DiscoveryState::default();
        let first = state.section_slots("0".into());
        for page in 1..RETAINED_PAGES {
            state.section_slots(page.to_string().into());
        }
        assert!(Rc::ptr_eq(&first, &state.section_slots("0".into())));
        // The revisit made page 1 the oldest.
        let second = state.section_slots("1".into());
        for page in 0..RETAINED_PAGES {
            state.section_slots(format!("new-{page}").into());
        }
        assert_eq!(state.sections.borrow().len(), RETAINED_PAGES);
        assert!(!Rc::ptr_eq(&second, &state.section_slots("1".into())));
    }

    #[test]
    fn each_delivery_reveals_only_the_shelves_it_added() {
        let section = |id: usize| DiscoverySection {
            id: id.to_string(),
            title: String::new(),
            detail: None,
            recommendation: None,
            layout: DiscoveryLayout::Covers,
            url: None,
            items: Vec::new(),
        };
        let page = |count| (0..count).map(section).collect::<Vec<_>>();
        let mut batches = Batches::default();
        assert_eq!(batches.deliver(&[], &page(1)), 0);
        assert_eq!(batches.deliver(&page(1), &page(3)), 1);
        assert_eq!(batches.deliver(&page(3), &page(4)), 3);
        assert_eq!(
            [0, 1, 2, 3].map(|index| batches.containing(index)),
            [0, 1, 1, 2]
        );
        // Mid-fade, earlier shelves stay opaque while the newest is still arriving.
        assert_eq!(
            [0, 1, 2].map(|batch| Batches::opacity(batch, 1.5)),
            [1., 1., 0.5]
        );
        // A page that no longer extends its preview starts over as one opaque batch.
        assert_eq!(batches.deliver(&page(4), &[section(9), section(1)]), 0);
        assert_eq!((batches.latest(), batches.containing(1)), (0, 0));
    }

    #[test]
    fn only_song_shelves_form_a_source_and_preserve_occurrences() {
        let library = sample_library();
        let track = &library.collections()[0].tracks[0];
        let song = DiscoveryItem::Song(track.clone());
        let mut unavailable = track.clone();
        unavailable.unavailable = true;
        let disabled = DiscoveryItem::Song(unavailable);
        let artist = DiscoveryItem::Artist(library.artists()[0].clone());
        assert!(
            shelf_song_queue(super::TrackPlayback::Standard, &[&song, &artist, &song]).is_none()
        );
        let queue =
            shelf_song_queue(super::TrackPlayback::Standard, &[&song, &disabled, &song]).unwrap();
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[0].source_index, 0);
        assert_eq!(queue[1].source_index, 2);
        assert_eq!(queue[0].id, queue[1].id);
    }
}
