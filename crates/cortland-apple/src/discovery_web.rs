use super::{AppleCatalog, Sections, discovery_item};
use crate::wire::Resource;
use cortland_core::{
    CoreError, DiscoveryFeature, DiscoveryItem, DiscoveryLayout, DiscoveryLink, DiscoverySection,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, value::RawValue};
use std::{collections::HashSet, time::Duration};
use url::Url;

const PAGE_BODY_LIMIT: u64 = 6 * 1024 * 1024;
const WEB_ORIGIN: &str = "https://music.apple.com";
const FEATURE_RENDITION: (u32, u32) = (576, 324);
const COVER_RENDITION: (u32, u32) = (480, 480);

#[derive(Deserialize)]
struct PageEnvelope<'a> {
    #[serde(borrow)]
    data: Vec<PageEntry<'a>>,
}

#[derive(Deserialize)]
struct PageEntry<'a> {
    #[serde(borrow)]
    data: WebPage<'a>,
}

#[derive(Deserialize)]
struct WebPage<'a> {
    #[serde(borrow, default)]
    sections: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebShelf<'a> {
    id: String,
    item_kind: String,
    header: Option<Header>,
    // Keep items independent so one bad entry does not discard its shelf.
    #[serde(borrow, default)]
    items: Vec<&'a RawValue>,
}

#[derive(Deserialize)]
struct Header {
    item: HeaderItem,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HeaderItem {
    title_link: Option<TextLink>,
}

#[derive(Deserialize)]
struct TextLink {
    title: String,
    url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebItem<'a> {
    content_descriptor: Option<Descriptor>,
    id: String,
    // Large analytics payload, read only for items without a destination of their own.
    #[serde(borrow)]
    segue: Option<&'a RawValue>,
    title: Option<String>,
    title_links: Option<Vec<TextLink>>,
    subtitle: Option<String>,
    subtitle_links: Option<Vec<TextLink>>,
    accessibility_label: Option<String>,
    artist_name: Option<String>,
    headline: Option<String>,
    heading: Option<String>,
    description: Option<String>,
    artwork: Option<WebArtwork>,
    cover_artwork: Option<WebArtwork>,
    duration: Option<f64>,
    show_explicit_badge: Option<bool>,
}

#[derive(Deserialize)]
struct Descriptor {
    kind: String,
    identifiers: Identifiers,
    url: Option<String>,
}

#[derive(Deserialize)]
struct Identifiers {
    #[serde(rename = "storeAdamID")]
    catalog_id: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct WebArtwork {
    dictionary: ArtworkDictionary,
    crop_style: Option<String>,
}

/// The parts of Apple's artwork dictionary that catalog resources read.
#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct ArtworkDictionary {
    #[serde(skip_serializing_if = "Option::is_none")]
    url: Option<String>,
    bg_color: Option<String>,
    text_color1: Option<String>,
    text_color2: Option<String>,
}

impl WebArtwork {
    fn url(self, size: (u32, u32)) -> Option<String> {
        self.materialize(size).url
    }

    fn materialize(mut self, (w, h): (u32, u32)) -> ArtworkDictionary {
        if let Some(url) = &mut self.dictionary.url {
            *url = url
                .replace("{w}", &w.to_string())
                .replace("{h}", &h.to_string())
                .replace("{c}", self.crop_style.as_deref().unwrap_or("bb"))
                .replace("{f}", "jpg");
        }
        self.dictionary
    }
}

impl AppleCatalog {
    pub(super) fn editorial_document(
        &self,
        page: &str,
    ) -> Result<(Url, std::sync::Arc<Vec<u8>>), CoreError> {
        let storefront = self.storefront()?;
        let mut url = Url::parse(WEB_ORIGIN).unwrap();
        url.path_segments_mut().unwrap().extend([&storefront, page]);
        // Apple's public page carries storefront editorial payloads. Send no credentials.
        let bytes = self.responses.get_or_fetch(
            url.as_str(),
            None,
            crate::response_cache::CATALOG_TTL,
            || {
                self.agent
                    .get(url.as_str())
                    .config()
                    .timeout_global(Some(Duration::from_secs(5)))
                    .build()
                    .call()
                    .map_err(crate::catalog::map_http_error)?
                    .into_body()
                    .into_with_config()
                    .limit(PAGE_BODY_LIMIT)
                    .read_to_vec()
                    .map_err(|_| CoreError::Network("Couldn't read Apple Music editorial".into()))
            },
        )?;
        Ok((url, bytes))
    }

    pub(super) fn discovery_web(&self, page: &str) -> Sections {
        let (url, bytes) = self.editorial_document(page)?;
        std::str::from_utf8(&bytes)
            .map_err(|_| CoreError::Network("Couldn't read Apple Music editorial".into()))
            .and_then(editorial_sections)
            .inspect_err(|_| self.responses.discard(url.as_str(), None, &bytes))
    }
}

fn editorial_sections(html: &str) -> Sections {
    let document = html
        .split_once("id=\"serialized-server-data\"")
        .and_then(|(_, script)| script.split_once('>'))
        .and_then(|(_, script)| script.split_once("</script>"))
        .map(|(json, _)| json);
    let envelope: PageEnvelope<'_> = document
        .and_then(|json| serde_json::from_str(json).ok())
        .ok_or_else(|| CoreError::Network("Couldn't read Apple Music editorial".into()))?;
    let sections: Vec<_> = envelope
        .data
        .into_iter()
        .flat_map(|entry| entry.data.sections)
        .filter_map(|shelf| serde_json::from_str(shelf.get()).ok())
        .filter_map(web_section)
        .collect();
    if sections.is_empty() {
        return Err(CoreError::Unavailable("Apple Music editorial"));
    }
    Ok(sections)
}

fn web_section(shelf: WebShelf<'_>) -> Option<DiscoverySection> {
    let layout = match shelf.item_kind.as_str() {
        "flowcaseLockup" => DiscoveryLayout::Feature,
        "liveRadioGridLockup" => DiscoveryLayout::Stations,
        "horizontalLockup" | "linkComponentModel" => DiscoveryLayout::Rows,
        "squareLockup" | "verticalVideoLockup" | "trackLockup" => DiscoveryLayout::Covers,
        _ => return None,
    };
    let header = shelf.header.and_then(|header| header.item.title_link);
    let (title, url) = match header {
        Some(header) => (
            header.title,
            header.url.as_deref().and_then(absolute_apple_web_url),
        ),
        None if layout == DiscoveryLayout::Feature => ("".into(), None),
        None => return None,
    };
    let mut seen = HashSet::new();
    let items: Vec<_> = shelf
        .items
        .into_iter()
        .filter_map(|item| serde_json::from_str::<WebItem<'_>>(item.get()).ok())
        .filter(|item| {
            seen.insert(
                item.content_descriptor
                    .as_ref()
                    .map(|descriptor| {
                        (
                            descriptor.kind.clone(),
                            descriptor.identifiers.catalog_id.clone(),
                        )
                    })
                    .unwrap_or_else(|| (String::new(), item.id.clone())),
            )
        })
        .filter_map(|item| web_item(item, layout))
        .collect();
    (!items.is_empty()).then_some(DiscoverySection {
        id: format!("editorial-{}", shelf.id),
        title,
        url,
        detail: None,
        recommendation: None,
        layout,
        items,
    })
}

fn web_item(mut item: WebItem<'_>, layout: DiscoveryLayout) -> Option<DiscoveryItem> {
    let title = item
        .title
        .take()
        .or_else(|| first_link(item.title_links.take()))
        .or_else(|| item.accessibility_label.take())?;
    let Some(descriptor) = item.content_descriptor.take() else {
        return external_web_item(item, title, None, layout);
    };
    let kind = match descriptor.kind.as_str() {
        "album" => "albums",
        "artist" => "artists",
        "playlist" => "playlists",
        "song" => "songs",
        "musicVideo" | "artistUploadedVideo" => "music-videos",
        _ => return external_web_item(item, title, Some(descriptor), layout),
    };
    let subtitle = item.subtitle.or_else(|| first_link(item.subtitle_links));
    let is_video = kind == "music-videos";
    let (feature_art, cover_art) = if layout == DiscoveryLayout::Feature && !is_video {
        let feature_art = item.artwork.and_then(|art| art.url(FEATURE_RENDITION));
        (feature_art, item.cover_artwork)
    } else {
        (None, item.artwork.or(item.cover_artwork))
    };
    let resource: Resource = serde_json::from_value(json!({
        "id": descriptor.identifiers.catalog_id,
        "type": kind,
        "attributes": {
            "name": title,
            "artistName": item.artist_name.or_else(|| subtitle.clone()).unwrap_or_default(),
            "curatorName": subtitle.clone().unwrap_or_default(),
            "artwork": cover_art.map(|art| art.materialize(if is_video { FEATURE_RENDITION } else { COVER_RENDITION })),
            "url": descriptor.url.unwrap_or_default(),
            "durationInMillis": (item.duration.unwrap_or_default() * 1000.0) as u64,
            "contentRating": if item.show_explicit_badge.unwrap_or_default() { "explicit" } else { "" },
        }
    })).ok()?;
    let mut discovery = discovery_item(&resource)?;
    if layout == DiscoveryLayout::Feature
        && let DiscoveryItem::Collection { feature, .. } = &mut discovery
    {
        *feature = Some(DiscoveryFeature {
            heading: item.heading,
            description: item.description,
            artwork_url: feature_art,
        });
    }
    if let DiscoveryItem::MusicVideo(link) = &mut discovery {
        link.subtitle = headline_and_subtitle(item.headline, link.subtitle.take());
    }
    Some(discovery)
}

fn external_web_item(
    item: WebItem<'_>,
    title: String,
    descriptor: Option<Descriptor>,
    layout: DiscoveryLayout,
) -> Option<DiscoveryItem> {
    let url = descriptor
        .as_ref()
        .and_then(|descriptor| descriptor.url.as_deref())
        .and_then(absolute_apple_web_url)
        .or_else(|| segue_url(item.segue.as_ref()?))?;
    let station = descriptor.as_ref().is_some_and(|descriptor| {
        matches!(
            descriptor.kind.as_str(),
            "radioStation" | "radioShow" | "radioEpisode"
        )
    });
    let id = descriptor.map_or(item.id, |descriptor| descriptor.identifiers.catalog_id);
    let subtitle = headline_and_subtitle(
        item.headline,
        item.subtitle.or_else(|| first_link(item.subtitle_links)),
    );
    let artwork = item.artwork.or(item.cover_artwork);
    let (feature, artwork_url) = if layout == DiscoveryLayout::Feature {
        // Station promos can carry only a wide poster and no separate cover.
        (
            Some(DiscoveryFeature {
                heading: item.heading,
                description: item.description,
                artwork_url: artwork.and_then(|art| art.url(FEATURE_RENDITION)),
            }),
            None,
        )
    } else {
        (None, artwork.and_then(|art| art.url(COVER_RENDITION)))
    };
    let link = DiscoveryLink {
        id,
        title,
        subtitle,
        artwork_url,
        url,
    };
    Some(if station {
        DiscoveryItem::Station { link, feature }
    } else {
        DiscoveryItem::External { link, feature }
    })
}

fn segue_url(segue: &RawValue) -> Option<String> {
    let segue: serde_json::Value = serde_json::from_str(segue.get()).ok()?;
    [
        "/destination/contentDescriptor/url",
        "/destination/intent/contentDescriptor/url",
    ]
    .into_iter()
    .find_map(|path| absolute_apple_web_url(segue.pointer(path)?.as_str()?))
    .or_else(|| {
        segue
            .pointer("/actionMetrics/data")?
            .as_array()?
            .iter()
            .find_map(|action| {
                absolute_apple_web_url(action.pointer("/fields/actionUrl")?.as_str()?)
            })
    })
}

fn headline_and_subtitle(headline: Option<String>, subtitle: Option<String>) -> Option<String> {
    match (headline, subtitle) {
        (Some(headline), Some(subtitle)) => Some(format!("{headline} · {subtitle}")),
        (headline, subtitle) => headline.or(subtitle),
    }
}

fn first_link(links: Option<Vec<TextLink>>) -> Option<String> {
    Some(links?.into_iter().next()?.title)
}

fn absolute_apple_web_url(url: &str) -> Option<String> {
    let url = Url::parse(WEB_ORIGIN).ok()?.join(url).ok()?;
    (url.scheme() == "https" && url.host_str() == Some("music.apple.com")).then(|| url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editorial_keeps_catalog_ids_and_resolves_public_explore_links() {
        let page = json!({
            "data": [{ "data": { "sections": [
                { "id": "hero", "itemKind": "flowcaseLockup", "items": [
                    { "id": 405, "title": "Malformed item" },
                    { "id": "hero-one", "title": "Featured Album", "showExplicitBadge": true,
                      "contentDescriptor": { "kind": "album", "identifiers": { "storeAdamID": "42" } },
                      "artwork": { "dictionary": { "url": "https://images.example/{w}x{h}{c}.{f}" }, "cropStyle": "sr" },
                      "description": "An editorial note" },
                    { "id": "hero-video", "title": "Featured Video",
                      "contentDescriptor": { "kind": "musicVideo", "identifiers": { "storeAdamID": "43" },
                        "url": "https://music.apple.com/us/music-video/featured-video/43" },
                      "artwork": { "dictionary": { "url": "https://images.example/{w}x{h}{c}.{f}" }, "cropStyle": "mv" } }
                ] },
                { "id": "links", "itemKind": "linkComponentModel",
                  "header": { "item": { "titleLink": { "title": "Explore" } } },
                  "items": [
                    { "id": "charts", "title": "Charts", "segue": {
                        "destination": { "intent": { "contentDescriptor": { "url": "/us/new/top-charts" } } }
                    } },
                    { "id": "foreign", "title": "Unsafe link", "segue": {
                        "destination": { "intent": { "contentDescriptor": { "url": "//example.net/" } } }
                    } }
                ] }
            ] } }]
        });
        let html = format!(r#"<script id="serialized-server-data">{page}</script>"#);
        let sections = editorial_sections(&html).unwrap();
        let DiscoveryItem::Collection {
            collection,
            feature: Some(feature),
            ..
        } = &sections[0].items[0]
        else {
            panic!("expected an editorial album");
        };
        assert_eq!(collection.id, "42");
        assert!(collection.is_explicit());
        assert_eq!(feature.description.as_deref(), Some("An editorial note"));
        assert_eq!(
            feature.artwork_url.as_deref(),
            Some("https://images.example/576x324sr.jpg")
        );
        let DiscoveryItem::MusicVideo(video) = &sections[0].items[1] else {
            panic!("expected an editorial music video");
        };
        assert_eq!(video.id, "43");
        assert_eq!(
            video.artwork_url.as_deref(),
            Some("https://images.example/576x324mv.jpg")
        );
        assert_eq!(sections[1].items.len(), 1);
        let DiscoveryItem::External { link, .. } = &sections[1].items[0] else {
            panic!("expected a public chart link");
        };
        assert_eq!(link.url, "https://music.apple.com/us/new/top-charts");
    }

    #[test]
    fn radio_cards_keep_artwork_metadata_and_station_destinations() {
        let page = json!({
            "data": [{ "data": { "sections": [
                { "id": "hero", "itemKind": "flowcaseLockup", "items": [
                    { "id": "promo", "title": "Kings of Leon at Apple Music Hall",
                      "heading": "EXCLUSIVE PERFORMANCE", "coverArtwork": null,
                      "artwork": { "dictionary": { "url": "https://images.example/{w}x{h}{c}.{f}" }, "cropStyle": "sr" },
                      "contentDescriptor": { "kind": "radioStation", "identifiers": { "storeAdamID": "ra.6834602124" },
                        "url": "https://music.apple.com/us/station/kings-of-leon-apple-music-live/ra.6834602124" } }
                ] },
                { "id": "live", "itemKind": "liveRadioGridLockup",
                  "header": { "item": { "titleLink": { "title": "Live Radio" } } },
                  "items": [
                    { "id": "live-station", "accessibilityLabel": "Apple Music 1",
                      "artwork": { "dictionary": { "url": "https://images.example/{w}x{h}{c}.{f}" }, "cropStyle": "sr" },
                      "contentDescriptor": { "kind": "radioStation", "identifiers": { "storeAdamID": "ra.978194965" },
                        "url": "/us/station/apple-music-1/ra.978194965" } }
                ] },
                { "id": "episodes", "itemKind": "horizontalLockup",
                  "header": { "item": { "titleLink": { "title": "Episodes", "url": "/us/room/123" } } },
                  "items": [
                    { "id": "episode", "title": "New episode", "headline": "THE SHOW", "subtitle": "A conversation",
                      "contentDescriptor": { "kind": "radioStation", "identifiers": { "storeAdamID": "ra.123" } },
                      "segue": { "destination": { "contentDescriptor": { "url": "/us/station/episode/ra.123" } } } }
                ] }
            ] } }]
        });
        let html = format!(r#"<script id="serialized-server-data">{page}</script>"#);
        let sections = editorial_sections(&html).unwrap();
        let DiscoveryItem::Station {
            link,
            feature: Some(feature),
        } = &sections[0].items[0]
        else {
            panic!("expected a featured station");
        };
        assert_eq!(link.id, "ra.6834602124");
        assert_eq!(
            link.url,
            "https://music.apple.com/us/station/kings-of-leon-apple-music-live/ra.6834602124"
        );
        assert_eq!(feature.heading.as_deref(), Some("EXCLUSIVE PERFORMANCE"));
        assert_eq!(
            feature.artwork_url.as_deref(),
            Some("https://images.example/576x324sr.jpg")
        );

        let DiscoveryItem::Station {
            link,
            feature: None,
        } = &sections[1].items[0]
        else {
            panic!("expected a square station card");
        };
        assert_eq!(link.title, "Apple Music 1");
        assert_eq!(
            link.url,
            "https://music.apple.com/us/station/apple-music-1/ra.978194965"
        );
        assert_eq!(
            link.artwork_url.as_deref(),
            Some("https://images.example/480x480sr.jpg")
        );

        let DiscoveryItem::Station { link, .. } = &sections[2].items[0] else {
            panic!("expected a station episode");
        };
        assert_eq!(
            sections[2].url.as_deref(),
            Some("https://music.apple.com/us/room/123")
        );
        assert_eq!(
            link.url,
            "https://music.apple.com/us/station/episode/ra.123"
        );
        assert_eq!(link.subtitle.as_deref(), Some("THE SHOW · A conversation"));
    }
}
