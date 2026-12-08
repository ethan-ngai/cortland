use super::{AppleCatalog, Sections, discovery_item};
use crate::wire::Resource;
use cortland_core::{
    CoreError, DiscoveryFeature, DiscoveryItem, DiscoveryLayout, DiscoverySection,
};
use serde::Deserialize;
use serde_json::{json, value::RawValue};
use std::{collections::HashSet, time::Duration};
use url::Url;

const PAGE_BODY_LIMIT: u64 = 6 * 1024 * 1024;
const WEB_ORIGIN: &str = "https://music.apple.com";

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
struct WebItem {
    content_descriptor: Option<Descriptor>,
    id: String,
    segue: Option<serde_json::Value>,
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
    dictionary: serde_json::Value,
    crop_style: Option<String>,
}

impl WebArtwork {
    fn materialize(mut self, (w, h): (u32, u32)) -> serde_json::Value {
        if let Some(template) = self
            .dictionary
            .get("url")
            .and_then(serde_json::Value::as_str)
        {
            let url = template
                .replace("{w}", &w.to_string())
                .replace("{h}", &h.to_string())
                .replace("{c}", self.crop_style.as_deref().unwrap_or("bb"))
                .replace("{f}", "jpg");
            self.dictionary["url"] = json!(url);
        }
        self.dictionary
    }
}

impl AppleCatalog {
    pub(super) fn discovery_web(&self, page: &str) -> Sections {
        let storefront = self.storefront()?;
        let mut url = Url::parse(WEB_ORIGIN).unwrap();
        url.path_segments_mut().unwrap().extend([&storefront, page]);
        // Apple's public page carries storefront editorial payloads. Send no credentials.
        let html = self
            .agent
            .get(url.as_str())
            .config()
            .timeout_global(Some(Duration::from_secs(5)))
            .build()
            .call()
            .map_err(crate::catalog::map_http_error)?
            .into_body()
            .into_with_config()
            .limit(PAGE_BODY_LIMIT)
            .read_to_string()
            .map_err(|_| CoreError::Network("Couldn't read Apple Music editorial".into()))?;
        editorial_sections(&html)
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
        Some(header) => (header.title, header.url.filter(|url| apple_web_url(url))),
        None if layout == DiscoveryLayout::Feature => ("".into(), None),
        None => return None,
    };
    let mut seen = HashSet::new();
    let items: Vec<_> = shelf
        .items
        .into_iter()
        .filter_map(|item| serde_json::from_str::<WebItem>(item.get()).ok())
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

fn web_item(item: WebItem, layout: DiscoveryLayout) -> Option<DiscoveryItem> {
    let title = item
        .title
        .or_else(|| first_link(item.title_links))
        .or(item.accessibility_label)?;
    let Some(descriptor) = item.content_descriptor else {
        // Explore links carry their public destination in the action metadata.
        let segue = item.segue?;
        let url = segue
            .pointer("/destination/intent/contentDescriptor/url")
            .and_then(serde_json::Value::as_str)
            .and_then(absolute_apple_web_url)
            .or_else(|| {
                let actions = segue.pointer("/actionMetrics/data")?.as_array()?;
                actions.iter().find_map(|action| {
                    absolute_apple_web_url(action.pointer("/fields/actionUrl")?.as_str()?)
                })
            })?;
        return Some(DiscoveryItem::External(cortland_core::DiscoveryLink {
            id: item.id,
            title,
            subtitle: None,
            artwork_url: None,
            url,
        }));
    };
    let kind = match descriptor.kind.as_str() {
        "album" => "albums",
        "artist" => "artists",
        "playlist" => "playlists",
        "song" => "songs",
        "radioStation" | "radioShow" | "radioEpisode" => "stations",
        "musicVideo" | "artistUploadedVideo" => "music-videos",
        "curator" => "curators",
        _ => {
            let url = descriptor.url.filter(|url| apple_web_url(url))?;
            return Some(DiscoveryItem::External(cortland_core::DiscoveryLink {
                id: descriptor.identifiers.catalog_id,
                title,
                subtitle: item.subtitle.or_else(|| first_link(item.subtitle_links)),
                artwork_url: item
                    .artwork
                    .map(|art| art.materialize((480, 480)))
                    .and_then(|art| art.get("url")?.as_str().map(str::to_owned)),
                url,
            }));
        }
    };
    let subtitle = item.subtitle.or_else(|| first_link(item.subtitle_links));
    let is_video = kind == "music-videos";
    let (feature_art, cover_art) = if layout == DiscoveryLayout::Feature && !is_video {
        let feature_art = item
            .artwork
            .map(|art| art.materialize((576, 324)))
            .and_then(|art| art.get("url")?.as_str().map(str::to_owned));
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
            "artwork": cover_art.map(|art| art.materialize(if is_video { (576, 324) } else { (480, 480) })),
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
    if let DiscoveryItem::External(link) | DiscoveryItem::MusicVideo(link) = &mut discovery
        && let Some(headline) = item.headline
    {
        link.subtitle = Some(match link.subtitle.take() {
            Some(subtitle) => format!("{headline} · {subtitle}"),
            None => headline,
        });
    }
    Some(discovery)
}

fn first_link(links: Option<Vec<TextLink>>) -> Option<String> {
    Some(links?.into_iter().next()?.title)
}

fn absolute_apple_web_url(url: &str) -> Option<String> {
    let url = Url::parse(WEB_ORIGIN).ok()?.join(url).ok()?;
    (url.scheme() == "https" && url.host_str() == Some("music.apple.com")).then(|| url.to_string())
}

fn apple_web_url(url: &str) -> bool {
    Url::parse(url)
        .is_ok_and(|url| url.scheme() == "https" && url.host_str() == Some("music.apple.com"))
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
                    { "id": "hero-one", "title": "Featured Album",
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
        let DiscoveryItem::External(link) = &sections[1].items[0] else {
            panic!("expected a public chart link");
        };
        assert_eq!(link.url, "https://music.apple.com/us/new/top-charts");
    }
}
