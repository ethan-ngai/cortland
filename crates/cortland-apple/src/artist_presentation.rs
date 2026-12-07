use super::{AppleCatalog, map_http_error};
use cortland_core::{ArtistConcert, ArtistPresentation, CoreError, CoreResult};
use m3u8_rs::{MediaPlaylist, parse_master_playlist_res, parse_media_playlist_res};
use serde::Deserialize;
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use url::Url;

const UNAVAILABLE: CoreError = CoreError::Unavailable("Artist artwork");
const ARTIST_PAGE_UNAVAILABLE: CoreError = CoreError::Unavailable("Artist page");
const PAGE_LIMIT: u64 = 4 * 1024 * 1024;
const CONCERTS_UNAVAILABLE: CoreError = CoreError::Unavailable("Artist concerts");
const PAGE_TIMEOUT: Duration = Duration::from_secs(5);
const MANIFEST_LIMIT: u64 = 128 * 1024;
const VIDEO_LIMIT: u64 = 12 * 1024 * 1024;

impl AppleCatalog {
    pub(super) fn fetch_artist_presentation(&self, id: &str) -> CoreResult<ArtistPresentation> {
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(ArtistPresentation::default());
        }

        // The public artist page carries the wide artwork, concert preview, and biography.
        let html = self.artist_web_page(id, &["artist"], ARTIST_PAGE_UNAVAILABLE)?;
        artist_from_page(&html, id).ok_or(ARTIST_PAGE_UNAVAILABLE)
    }

    pub(super) fn fetch_artist_concerts(&self, id: &str) -> CoreResult<Vec<ArtistConcert>> {
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(Vec::new());
        }

        let html = self.artist_web_page(id, &["concerts", "artist"], CONCERTS_UNAVAILABLE)?;
        concerts_from_page(&html, id).ok_or(CONCERTS_UNAVAILABLE)
    }

    fn artist_web_page(
        &self,
        id: &str,
        page: &[&str],
        unavailable: CoreError,
    ) -> CoreResult<String> {
        let mut url = Url::parse("https://music.apple.com").unwrap();
        let storefront = self.storefront()?;
        url.path_segments_mut()
            .unwrap()
            .push(&storefront)
            .extend(page)
            .push(id);
        let deadline = Instant::now() + PAGE_TIMEOUT;
        let get = |url: &Url| {
            self.agent
                .get(url.as_str())
                .config()
                .timeout_global(Some(deadline.saturating_duration_since(Instant::now())))
                .build()
                .call()
                .map_err(map_http_error)
        };
        let mut response = get(&url)?;
        if response.status().is_redirection() {
            let location = response
                .headers()
                .get("location")
                .and_then(|value| value.to_str().ok())
                .and_then(|value| url.join(value).ok())
                .filter(|target| target.origin() == url.origin())
                .filter(|target| {
                    target.path_segments().and_then(|mut path| path.next_back()) == Some(id)
                })
                .ok_or(CoreError::Unavailable("Artist page redirect"))?;
            response = get(&location)?;
        }
        response
            .into_body()
            .into_with_config()
            .limit(PAGE_LIMIT)
            .read_to_string()
            .map_err(|_| unavailable)
    }

    pub(super) fn download_artwork_video(&self, url: &str) -> CoreResult<Vec<u8>> {
        let master_url = Url::parse(url).map_err(|_| UNAVAILABLE)?;
        let master = self.motion_bytes(&master_url, MANIFEST_LIMIT)?;
        let manifest = parse_master_playlist_res(&master).map_err(|_| UNAVAILABLE)?;
        let variant = manifest
            .variants
            .iter()
            .filter(|variant| {
                !variant.is_i_frame
                    && variant
                        .codecs
                        .as_deref()
                        .is_some_and(|codec| codec.starts_with("avc1."))
                    && variant
                        .resolution
                        .as_ref()
                        .is_some_and(|size| size.width <= 864 && size.height <= 486)
            })
            .max_by_key(|variant| variant.resolution.as_ref().map(|size| size.width))
            .ok_or(UNAVAILABLE)?;

        let media_url = master_url.join(&variant.uri).map_err(|_| UNAVAILABLE)?;
        let media = self.motion_bytes(&media_url, MANIFEST_LIMIT)?;
        let playlist = parse_media_playlist_res(&media).map_err(|_| UNAVAILABLE)?;
        let file = byte_range_asset(&playlist).ok_or(UNAVAILABLE)?;
        self.motion_bytes(&media_url.join(file).map_err(|_| UNAVAILABLE)?, VIDEO_LIMIT)
    }

    fn motion_bytes(&self, url: &Url, limit: u64) -> CoreResult<Vec<u8>> {
        if !motion_host(url) {
            return Err(UNAVAILABLE);
        }
        self.download_artwork(url, limit)
    }
}

fn motion_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("mvod.itunes.apple.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn byte_range_asset(playlist: &MediaPlaylist) -> Option<&str> {
    let init = playlist.segments.first()?.map.as_ref()?;
    // Apple's VOD renditions reference contiguous byte ranges in one MP4.
    (playlist.end_list
        && playlist.segments.iter().all(|segment| {
            segment.uri == init.uri
                && segment.byte_range.is_some()
                && segment.key.is_none()
                && !segment.discontinuity
        }))
    .then_some(init.uri.as_str())
}

#[derive(Deserialize)]
struct ArtistData<T> {
    data: T,
}

#[derive(Deserialize)]
struct Sections {
    sections: Vec<Section>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Section {
    item_kind: String,
    items: Vec<serde_json::Value>,
}

#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Header {
    artist_logo: Option<serde_json::Value>,
    wide_artwork: Option<Dictionary<Photo>>,
    wide_video_artwork: Option<Dictionary<WideMotion>>,
}

#[derive(Deserialize)]
struct Dictionary<T> {
    dictionary: T,
    #[serde(default)]
    crop_style: Option<String>,
}

#[derive(Deserialize)]
struct Photo {
    url: String,
    width: u32,
    height: u32,
}

impl Photo {
    fn logo_rendition(&self, crop: Option<&str>) -> Option<String> {
        if self.width == 0 || self.height == 0 {
            return None;
        }

        // Fit the title's 3x rendition and keep Apple's transparent edges.
        let scale = (2040. / f64::from(self.width))
            .min(300. / f64::from(self.height))
            .min(1.);
        let width = (f64::from(self.width) * scale).round().max(1.) as u32;
        let height = (f64::from(self.height) * scale).round().max(1.) as u32;
        Some(
            self.url
                .replace("{w}", &width.to_string())
                .replace("{h}", &height.to_string())
                .replace("{c}", crop.unwrap_or("bb"))
                .replace("{f}", "png"),
        )
    }

    fn rendition(&self, crop: Option<&str>) -> Option<String> {
        let width = self.width.min(1600);
        let height = u64::from(self.height) * u64::from(width) / u64::from(self.width.max(1));
        (width > 0 && height > 0).then(|| {
            self.url
                .replace("{w}", &width.to_string())
                .replace("{h}", &height.to_string())
                .replace("{c}", crop.unwrap_or("sr"))
                .replace("{f}", "jpg")
        })
    }
}

#[derive(Deserialize)]
struct WideMotion {
    #[serde(rename = "motionArtistWide16x9")]
    wide: Option<Motion>,
    #[serde(rename = "motionArtistFullscreen16x9")]
    fullscreen: Option<Motion>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Motion {
    video: String,
    preview_frame: Option<Photo>,
}

fn artist_sections(html: &str) -> Option<ArtistData<Vec<ArtistData<Sections>>>> {
    let json = html
        .split_once("id=\"serialized-server-data\">")?
        .1
        .split_once("</script>")?
        .0;
    serde_json::from_str(json).ok()
}

fn artist_from_page(html: &str, id: &str) -> Option<ArtistPresentation> {
    let pages = artist_sections(html)?;
    let (header, bio, sections) = pages.data.into_iter().find_map(|page| {
        let sections = page.data.sections;
        let header = sections
            .iter()
            .filter(|section| section.item_kind == "artistDetailHeader")
            .flat_map(|section| &section.items)
            .find(|item| item["id"].as_str() == Some(id))?;
        let bio = header["bio"]
            .as_str()
            .map(str::trim)
            .filter(|bio| !bio.is_empty())
            .map(str::to_owned);
        let header = Header::deserialize(header).unwrap_or_default();
        Some((header, bio, sections))
    })?;
    let wide_image = header
        .wide_artwork
        .and_then(|artwork| artwork.dictionary.rendition(artwork.crop_style.as_deref()));
    let logo_url = header
        .artist_logo
        .and_then(|logo| serde_json::from_value::<Dictionary<Photo>>(logo).ok())
        .and_then(|logo| logo.dictionary.logo_rendition(logo.crop_style.as_deref()));
    let mut hero = ArtistPresentation {
        logo_url,
        wide_image,
        concerts: artist_concerts(sections),
        bio,
        ..Default::default()
    };
    if let Some(artwork) = header.wide_video_artwork
        && let Some(motion) = artwork.dictionary.wide.or(artwork.dictionary.fullscreen)
    {
        hero.motion_url = Url::parse(&motion.video)
            .ok()
            .filter(motion_host)
            .map(Into::into);
        hero.motion_poster = motion
            .preview_frame
            .and_then(|photo| photo.rendition(artwork.crop_style.as_deref()));
    }
    Some(hero)
}

fn concerts_from_page(html: &str, id: &str) -> Option<Vec<ArtistConcert>> {
    let header_id = format!("artist-concert-detail-header - {id}");
    let page = artist_sections(html)?.data.into_iter().find(|page| {
        page.data
            .sections
            .iter()
            .filter(|section| section.item_kind == "artistConcertsHeaderLockup")
            .flat_map(|section| &section.items)
            .any(|item| item["id"].as_str() == Some(&header_id))
    })?;
    Some(artist_concerts(page.data.sections))
}

#[derive(Deserialize)]
struct ConcertLockup {
    id: String,
    title: String,
    subtitle: String,
}

fn artist_concerts(sections: Vec<Section>) -> Vec<ArtistConcert> {
    let mut seen = HashSet::new();
    sections
        .into_iter()
        .filter(|section| section.item_kind == "calendarEventLockup")
        .flat_map(|section| section.items)
        .filter_map(|item| {
            let event = ConcertLockup::deserialize(&item).ok()?;
            let id = item
                .pointer("/contentDescriptor/identifiers/storeAdamID")
                .and_then(serde_json::Value::as_str)
                .unwrap_or(&event.id);
            if !id.starts_with("ce.")
                || event.title.trim().is_empty()
                || event.subtitle.trim().is_empty()
            {
                return None;
            }
            seen.insert(id.to_owned()).then_some(ArtistConcert {
                id: id.to_owned(),
                city: event.title,
                details: event.subtitle,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn hero_for(fields: serde_json::Value) -> ArtistPresentation {
        let mut header = json!({ "id": "123" });
        header
            .as_object_mut()
            .unwrap()
            .extend(fields.as_object().unwrap().clone());
        let data = json!({ "data": [{ "data": { "sections": [{
            "itemKind": "artistDetailHeader", "items": [header],
        }] } }] });
        let page = format!(r#"<script id="serialized-server-data">{data}</script>"#);
        artist_from_page(&page, "123").unwrap()
    }

    #[test]
    fn concerts_are_scoped_to_the_artist_and_skip_unusable_events() {
        let event = json!({
            "id": "ce.show",
            "title": "Iztacalco",
            "subtitle": "Puerta 9 Estadio GNP Seguros · Mon, Dec 7 · 9 PM",
        });
        let data = json!({ "data": [
            { "data": { "sections": [
                { "itemKind": "artistDetailHeader", "items": [{ "id": "456" }] }
            ] } },
            { "data": { "sections": [
                { "itemKind": "artistDetailHeader", "items": [{ "id": "123", "wideArtwork": {} }] },
                {
                    "itemKind": "calendarEventLockup",
                    "items": [
                        {},
                        {
                            "id": "ce.other",
                            "title": "Elsewhere",
                            "subtitle": ""
                        },
                        event,
                        event
                    ]
                }
            ] } }
        ] });
        let page = format!(r#"<script id="serialized-server-data">{data}</script>"#);
        let artist = artist_from_page(&page, "123").unwrap();
        assert_eq!(
            artist.concerts,
            [ArtistConcert {
                id: "ce.show".into(),
                city: "Iztacalco".into(),
                details: "Puerta 9 Estadio GNP Seguros · Mon, Dec 7 · 9 PM".into(),
            }]
        );
        assert_eq!(artist_from_page(&page, "456").unwrap().concerts, Vec::new());
    }

    #[test]
    fn biography_survives_unavailable_artwork_and_keeps_editorial_markup() {
        let hero = hero_for(json!({
            "bio": "  The album <i>First Light</i> came next.  ",
            "wideArtwork": {},
        }));
        assert_eq!(
            hero.bio.as_deref(),
            Some("The album <i>First Light</i> came next.")
        );
        assert!(hero_for(json!({ "bio": " " })).bio.is_none());
    }

    #[test]
    fn full_schedule_uses_the_catalog_concert_id() {
        let page = json!({ "data": [{ "data": { "sections": [
            {
                "itemKind": "artistConcertsHeaderLockup",
                "items": [{ "id": "artist-concert-detail-header - 123" }]
            },
            {
                "itemKind": "calendarEventLockup",
                "items": [{
                    "id": "all-upcoming-concerts - ce.show",
                    "title": "Iztacalco",
                    "subtitle": "Estadio GNP Seguros · 9 PM",
                    "contentDescriptor": { "identifiers": { "storeAdamID": "ce.show" } }
                }]
            }
        ] } }] });
        let html = format!(r#"<script id="serialized-server-data">{page}</script>"#);
        assert_eq!(concerts_from_page(&html, "123").unwrap()[0].id, "ce.show");
        assert!(concerts_from_page(&html, "456").is_none());
    }

    #[test]
    fn wide_still_is_independent_of_motion() {
        let photo = json!({
            "url": "https://is1-ssl.mzstatic.com/banner/{w}x{h}{c}.{f}",
            "width": 4320,
            "height": 2160,
        });
        let hero = hero_for(json!({ "wideArtwork": { "dictionary": photo, "cropStyle": "sr" } }));
        assert_eq!(
            hero.wide_image.as_deref(),
            Some("https://is1-ssl.mzstatic.com/banner/1600x800sr.jpg")
        );
        assert!(hero.motion_url.is_none());
        assert_eq!(hero_for(json!({})), ArtistPresentation::default());
    }

    #[test]
    fn desktop_motion_uses_matching_preview_frame() {
        let hero = hero_for(json!({
            "wideVideoArtwork": { "dictionary": {
                "motionArtistFullscreen16x9": { "video": "https://mvod.itunes.apple.com/full.m3u8" },
                "motionArtistWide16x9": {
                    "video": "https://mvod.itunes.apple.com/wide.m3u8",
                    "previewFrame": {
                        "url": "https://is1-ssl.mzstatic.com/preview/{w}x{h}{c}.{f}",
                        "width": 3840,
                        "height": 2160,
                    },
                },
            } },
        }));
        assert_eq!(
            hero.motion_url.as_deref(),
            Some("https://mvod.itunes.apple.com/wide.m3u8")
        );
        assert_eq!(
            hero.motion_poster.as_deref(),
            Some("https://is1-ssl.mzstatic.com/preview/1600x900sr.jpg")
        );
    }
}

#[cfg(test)]
mod logo_tests {
    use super::*;

    #[test]
    fn artist_header_uses_a_transparent_logo_rendition() {
        let page = serde_json::json!({
            "data": [{"data": {"sections": [{
                "itemKind": "artistDetailHeader",
                "items": [{
                    "id": "123",
                    "artistLogo": {
                        "dictionary": {
                            "url": "https://is1-ssl.mzstatic.com/image/thumb/logo/{w}x{h}{c}.{f}",
                            "width": 4800,
                            "height": 1200
                        },
                        "cropStyle": "bb"
                    }
                }, {"id": "456"}]
            }]}}]
        });
        let html = format!(r#"<script id="serialized-server-data">{page}</script>"#);
        assert_eq!(
            artist_from_page(&html, "123").unwrap().logo_url.as_deref(),
            Some("https://is1-ssl.mzstatic.com/image/thumb/logo/1200x300bb.png")
        );
        assert!(artist_from_page(&html, "456").unwrap().logo_url.is_none());
    }
}
