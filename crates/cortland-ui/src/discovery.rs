use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        collection_play::CollectionPlay,
        destination_link::{DestinationLinkAction, destination_link_with_hover},
        glass::icon,
        shelf::{Shelf, ShelfLayout},
    },
    theme::{ARTWORK_CORNER_FRACTION, CortlandTheme, browse_page_inset, display_font},
};
use cortland_core::{
    CatalogResults, CoreError, DiscoveryFeed, DiscoveryItem, DiscoveryLayout, DiscoveryLink,
    DiscoverySection,
};
use gpui_kit::base::{Spring, spring};
use std::{collections::HashMap, rc::Rc};

#[derive(Clone, Copy)]
enum BrowseCardLayout<'a> {
    Discovery(&'a DiscoverySection),
    MusicVideo,
}

#[derive(Default)]
pub(super) struct DiscoveryState {
    pages: HashMap<DiscoveryPage, DiscoveryLoad>,
}

enum DiscoveryLoad {
    Loading,
    Ready(DiscoveryFeed),
    Failed(CoreError),
}

impl CortlandApp {
    pub(super) fn load_discovery(&mut self, page: DiscoveryPage, cx: &mut Context<Self>) {
        if self.live.is_none() || self.discovery.pages.contains_key(&page) {
            return;
        }
        self.discovery.pages.insert(page, DiscoveryLoad::Loading);
        self.catalog_request(
            cx,
            move |provider| provider.discovery(page),
            move |app, result, _| {
                let load = match result {
                    Ok(feed) => {
                        app.cache_discovery(&feed);
                        DiscoveryLoad::Ready(feed)
                    }
                    Err(error) => DiscoveryLoad::Failed(error),
                };
                app.discovery.pages.insert(page, load);
            },
        );
    }

    pub(super) fn retry_discovery(&mut self, page: DiscoveryPage, cx: &mut Context<Self>) {
        if matches!(
            self.discovery.pages.get(&page),
            Some(DiscoveryLoad::Loading)
        ) {
            return;
        }
        self.discovery.pages.remove(&page);
        self.load_discovery(page, cx);
        cx.notify();
    }

    fn cache_discovery(&mut self, feed: &DiscoveryFeed) {
        if self.live.is_none() {
            return;
        }
        let mut results = CatalogResults::default();
        for section in &feed.sections {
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
                    DiscoveryItem::External(_) => {}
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
            DiscoveryPage::Home => "Home",
            DiscoveryPage::New => "New",
            DiscoveryPage::Radio => "Radio",
            DiscoveryPage::MadeForYou => "Made for You",
        };
        let theme = self.theme;
        let ready = matches!(
            self.discovery.pages.get(&page),
            Some(DiscoveryLoad::Ready(_))
        );
        let reveal = spring(
            (title, "discovery-feed"),
            f32::from(ready),
            Spring::new(Duration::from_millis(220))
                .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let stage = self.viewport_metrics(window).stage_w;
        let inset = browse_page_inset(stage).to_pixels(window.rem_size());
        let content = match self.discovery.pages.get(&page) {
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
            Some(DiscoveryLoad::Failed(error)) => div()
                .px(inset)
                .child(self.catalog_error_status(error, cx))
                .into_any_element(),
            Some(DiscoveryLoad::Ready(feed)) => {
                let mut content = div()
                    .w_full()
                    .min_w_0()
                    .flex_none()
                    .flex()
                    .flex_col()
                    .gap_7()
                    .opacity(reveal);
                for (index, section) in feed.sections.iter().enumerate() {
                    let id = format!("discovery-section:{title}:{index}:{}", section.id);
                    content = content
                        .child(self.render_discovery_section(id, section, stage, window, cx));
                }
                if feed.account_required {
                    content = content.child(
                        discovery_message("Connect Apple Music for personalized listening.", theme)
                            .px(inset),
                    );
                } else if feed.sections.is_empty() {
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
                if feed.incomplete {
                    content = content.child(div().px(inset).child(self.catalog_error_status(
                        &CoreError::Network("Some Apple Music sections couldn’t load".into()),
                        cx,
                    )));
                }
                content.into_any_element()
            }
        };
        self.browse_page_full_width(title, content, window)
    }

    fn render_discovery_section(
        &self,
        section_key: String,
        section: &DiscoverySection,
        stage: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let inset = browse_page_inset(stage).to_pixels(window.rem_size());
        let gutter = f32::from(inset);
        let inner = stage - 2. * gutter;
        let layout = match section.layout {
            DiscoveryLayout::Covers => ShelfLayout::cards(stage, gutter, inner < 600.),
            DiscoveryLayout::Portrait => ShelfLayout::editorial(stage, gutter, 224.),
            DiscoveryLayout::Feature => {
                ShelfLayout::editorial(stage, gutter, (inner * 0.68).clamp(340., 540.))
            }
            DiscoveryLayout::Stations => ShelfLayout::editorial(stage, gutter, 164.),
            DiscoveryLayout::Rows => ShelfLayout::rows(stage, gutter, inner < 600.),
        };
        let rows = if section.layout == DiscoveryLayout::Rows {
            3
        } else {
            1
        };
        let mut columns = Vec::new();
        let mut collection_targets = Vec::new();
        for (column_index, chunk) in section.items.chunks(rows).enumerate() {
            collection_targets.push(chunk.iter().find_map(|item| match item {
                DiscoveryItem::Collection { collection, .. } => Some(collection.id.clone()),
                _ => None,
            }));
            let column = div()
                .flex()
                .flex_col()
                .gap_2()
                .children(chunk.iter().enumerate().map(|(row_index, item)| {
                    // One provider resource can appear repeatedly within a shelf.
                    let card_key =
                        format!("{section_key}:card:{}", column_index * rows + row_index);
                    self.render_browse_card(
                        card_key,
                        BrowseCardLayout::Discovery(section),
                        item,
                        layout.column_width,
                        window,
                        cx,
                    )
                }));
            columns.push(column.into_any_element());
        }
        let url = section.url.clone().map(|url| {
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
                cx.open_url(&url);
            }
        });
        let shelf = Shelf {
            id: section_key.into(),
            title: section.title.clone().into(),
            layout,
            columns,
            collection_targets,
        }
        .render_optional(self.theme, self.displayed_ambient_stops(), url, window, cx);
        div()
            .w_full()
            .min_w_0()
            .flex_none()
            .when_some(section.detail.clone(), |parent, detail| {
                parent.child(discovery_message(detail, self.theme).px(inset).pb_2())
            })
            .child(shelf)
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
            BrowseCardLayout::MusicVideo,
            &DiscoveryItem::External(video.clone()),
            width,
            window,
            cx,
        )
    }

    fn render_browse_card(
        &self,
        card_key: String,
        layout: BrowseCardLayout<'_>,
        item: &DiscoveryItem,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        let is_video = matches!(layout, BrowseCardLayout::MusicVideo)
            || matches!(item, DiscoveryItem::External(link) if link.url.split('/').any(|part| part == "music-video"));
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
                &collection.subtitle,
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
                    move |app, _, _, cx| app.play_or_toggle_track(&id, cx)
                })),
            ),
            DiscoveryItem::External(link) => (
                &link.id,
                &link.title,
                link.subtitle.as_deref().unwrap_or_default(),
                if is_video {
                    CortlandIcon::Play
                } else {
                    CortlandIcon::Radio
                },
                if is_video {
                    let video = link.clone();
                    Rc::new(
                        cx.listener(move |app, _, _, cx| app.play_music_video(video.clone(), cx)),
                    )
                } else {
                    let url = link.url.clone();
                    Rc::new(move |_, _, cx| cx.open_url(&url))
                },
            ),
        };
        let key = format!("{card_key}:{id}");
        let discovery_layout = match layout {
            BrowseCardLayout::Discovery(section) => Some(section.layout),
            BrowseCardLayout::MusicVideo => None,
        };
        let size = match discovery_layout {
            Some(DiscoveryLayout::Rows) => size(px(46.), px(46.)),
            Some(DiscoveryLayout::Feature) | None => size(px(width), px(width * 0.5625)),
            Some(DiscoveryLayout::Portrait) => size(px(width), px(width * 1.16)),
            _ => size(px(width), px(width)),
        };
        let artwork_key = match layout {
            BrowseCardLayout::Discovery(section) => discovery_artwork_key(section, item),
            BrowseCardLayout::MusicVideo => format!("music-video-{id}"),
        };
        let cover_key = if matches!(item, DiscoveryItem::External(_)) {
            artwork_key.as_str()
        } else {
            id
        };
        let feature_card = matches!(
            discovery_layout,
            Some(DiscoveryLayout::Feature | DiscoveryLayout::Portrait) | None
        );
        let feature = match item {
            DiscoveryItem::Collection { feature, .. } => feature.as_ref(),
            _ => None,
        };
        let editorial_art = match discovery_layout {
            None => discovery_item_artwork(item).map(|url| (url, (576, 324))),
            Some(DiscoveryLayout::Portrait) => {
                discovery_item_artwork(item).map(|url| (url, (384, 448)))
            }
            Some(DiscoveryLayout::Feature) => feature
                .and_then(|feature| feature.artwork_url.as_deref())
                .map(|url| (url, (576, 324))),
            _ => None,
        };
        let artwork_intent = match editorial_art {
            Some((url, size)) => self.demand_browse_card(&artwork_key, url, size, cx),
            None => self.demand_cover(cover_key, discovery_item_artwork(item), size.width, cx),
        };
        let baked = feature_card
            .then(|| self.browse_card_image(&artwork_key))
            .flatten();
        let use_cover = baked.is_none();
        let artwork = baked.or_else(|| {
            self.cached_cover(cover_key)
                .map(|cover| cover.image.clone())
        });
        let image_t = spring(
            (ElementId::from(key.clone()), "artwork"),
            f32::from(artwork.is_some()),
            Spring::new(Duration::from_millis(165))
                .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let radius = size.width.min(size.height) * ARTWORK_CORNER_FRACTION;
        let artwork = div()
            .relative()
            .children(artwork_intent)
            .flex_none()
            .w(size.width)
            .h(size.height)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(radius)
                    .bg(theme.glass_frosted)
                    .opacity(1. - image_t)
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        glyph,
                        rems(1.25).to_pixels(window.rem_size()),
                        theme.text_muted,
                    )),
            )
            .when_some(artwork, |parent, artwork| {
                let artwork = img(artwork).opacity(image_t);
                if feature_card && use_cover {
                    let side = size.width.min(size.height);
                    parent
                        .flex()
                        .justify_center()
                        .items_center()
                        .child(artwork.w(side).h(side).object_fit(ObjectFit::Contain))
                } else {
                    parent.child(artwork.size_full().object_fit(ObjectFit::Fill))
                }
            });
        let label = div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap_0p5()
            .when_some(
                feature.and_then(|feature| feature.heading.clone()),
                |label, heading| {
                    label.child(
                        div()
                            .text_xs()
                            .text_color(theme.accent_text)
                            .truncate()
                            .child(heading),
                    )
                },
            )
            .child(
                div()
                    .font_weight(FontWeight::MEDIUM)
                    .truncate()
                    .child(title.to_owned())
                    .when(
                        discovery_layout == Some(DiscoveryLayout::Feature),
                        |label| label.font(display_font()).text_size(rems(1.25)),
                    ),
            )
            .when(!subtitle.is_empty(), |label| {
                label.child(
                    div()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .truncate()
                        .child(subtitle.to_owned()),
                )
            })
            .when_some(
                feature.and_then(|feature| feature.description.clone()),
                |label, description| {
                    label.child(
                        div()
                            .text_sm()
                            .text_color(theme.text_secondary)
                            .truncate()
                            .child(description),
                    )
                },
            );
        let content = div().w_full().min_w_0().flex().when_else(
            discovery_layout == Some(DiscoveryLayout::Rows),
            |content| {
                content
                    .items_center()
                    .gap_3()
                    .pb_2()
                    .border_b_1()
                    .border_color(theme.row_divider)
            },
            |content| content.flex_col().gap_2(),
        );
        let accessible_label = if is_video && self.can_play_music_video() {
            format!("Play {title}")
        } else if matches!(item, DiscoveryItem::External(_)) {
            format!("Open {title} in Apple Music")
        } else {
            title.to_owned()
        };
        let collection = match item {
            DiscoveryItem::Collection { collection, .. }
                if discovery_layout != Some(DiscoveryLayout::Rows) =>
            {
                Some(collection)
            }
            _ => None,
        };
        let app = cx.weak_entity();
        destination_link_with_hover(
            key.clone(),
            |hovered| {
                let play = collection.map(|collection| {
                    CollectionPlay::new(key, &collection.id, &collection.title, app, hovered, theme)
                });
                content.child(artwork.children(play)).child(label)
            },
            Some((action, accessible_label)),
            &theme,
            window,
            cx,
        )
    }
}

fn discovery_item_artwork(item: &DiscoveryItem) -> Option<&str> {
    match item {
        DiscoveryItem::Collection { collection, .. } => collection.artwork_url.as_deref(),
        DiscoveryItem::Artist(artist) => artist.artwork_url.as_deref(),
        DiscoveryItem::Song(track) => track.artwork_url.as_deref(),
        DiscoveryItem::External(link) => link.artwork_url.as_deref(),
    }
}

fn discovery_artwork_key(section: &DiscoverySection, item: &DiscoveryItem) -> String {
    let id = match item {
        DiscoveryItem::Collection { collection, .. } => &collection.id,
        DiscoveryItem::Artist(artist) => &artist.portrait_id,
        DiscoveryItem::Song(track) => &track.id,
        DiscoveryItem::External(link) => &link.id,
    };
    format!("discovery-{}-{id}", section.id)
}

fn discovery_message(text: impl Into<SharedString>, theme: CortlandTheme) -> Div {
    div()
        .text_sm()
        .text_color(theme.text_secondary)
        .child(text.into())
}
