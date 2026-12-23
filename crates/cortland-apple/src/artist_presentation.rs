use super::{AppleCatalog, map_http_error};
use crate::artwork_motion::{Motion, Photo};
use cortland_core::{AlbumPresentation, ArtistConcert, ArtistPresentation, CoreError, CoreResult};
use serde::Deserialize;
use serde_json::{Value, value::RawValue};
use std::{
    collections::HashSet,
    time::{Duration, Instant},
};
use url::Url;

const ARTIST_PAGE_UNAVAILABLE: CoreError = CoreError::Unavailable("Artist page");
const PAGE_LIMIT: u64 = 4 * 1024 * 1024;
const CONCERTS_UNAVAILABLE: CoreError = CoreError::Unavailable("Artist concerts");
const PAGE_TIMEOUT: Duration = Duration::from_secs(5);

impl AppleCatalog {
    pub(super) fn fetch_artist_presentation(
        &self,
        id: &str,
        web_url: Option<&str>,
    ) -> CoreResult<ArtistPresentation> {
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(ArtistPresentation::default());
        }

        // The public artist page carries the wide artwork, concert preview, and biography.
        let bytes = self.catalog_web_page(id, &["artist"], web_url, ARTIST_PAGE_UNAVAILABLE)?;
        let html = std::str::from_utf8(&bytes).map_err(|_| ARTIST_PAGE_UNAVAILABLE)?;
        artist_from_page(html, id).ok_or(ARTIST_PAGE_UNAVAILABLE)
    }

    pub(super) fn fetch_artist_concerts(&self, id: &str) -> CoreResult<Vec<ArtistConcert>> {
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(Vec::new());
        }

        let bytes =
            self.catalog_web_page(id, &["concerts", "artist"], None, CONCERTS_UNAVAILABLE)?;
        let html = std::str::from_utf8(&bytes).map_err(|_| CONCERTS_UNAVAILABLE)?;
        concerts_from_page(html, id).ok_or(CONCERTS_UNAVAILABLE)
    }

    pub(super) fn album_presentation(
        &self,
        id: &str,
        web_url: Option<&str>,
    ) -> CoreResult<AlbumPresentation> {
        if id.is_empty() || !id.bytes().all(|byte| byte.is_ascii_digit()) {
            return Ok(AlbumPresentation::default());
        }

        // The public album page includes the square motion asset and track popularity.
        let unavailable = CoreError::Unavailable("Album presentation");
        let page = self.catalog_web_page(id, &["album"], web_url, unavailable.clone())?;
        let html = std::str::from_utf8(&page).map_err(|_| unavailable.clone())?;
        album_from_page(html, id).ok_or(unavailable)
    }

    fn catalog_web_page(
        &self,
        id: &str,
        page: &[&str],
        web_url: Option<&str>,
        unavailable: CoreError,
    ) -> CoreResult<std::sync::Arc<Vec<u8>>> {
        let mut url = Url::parse("https://music.apple.com").unwrap();
        let storefront = self.storefront()?;
        url.path_segments_mut()
            .unwrap()
            .push(&storefront)
            .extend(page)
            .push(id);
        // Catalog summaries carry a canonical slug and can skip Apple's ID-only redirect.
        let canonical =
            web_url.and_then(|web_url| canonical_catalog_url(web_url, &url, &storefront, page, id));
        let cache_key = url.as_str().to_owned();
        self.responses
            .get_or_fetch(&cache_key, None, crate::response_cache::CATALOG_TTL, || {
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
                let (mut response, url) = match canonical {
                    Some(canonical) => match get(&canonical) {
                        Ok(response) => (response, canonical),
                        Err(CoreError::NotFound(_)) => (get(&url)?, url),
                        Err(error) => return Err(error),
                    },
                    None => (get(&url)?, url),
                };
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
                        .ok_or(unavailable.clone())?;
                    response = get(&location)?;
                }
                response
                    .into_body()
                    .into_with_config()
                    .limit(PAGE_LIMIT)
                    .read_to_vec()
                    .map_err(|_| unavailable)
            })
    }
}

fn canonical_catalog_url(
    raw: &str,
    base: &Url,
    storefront: &str,
    page: &[&str],
    id: &str,
) -> Option<Url> {
    let mut url = Url::parse(raw).ok()?;
    if url.origin() != base.origin() || !url.username().is_empty() || url.password().is_some() {
        return None;
    }
    let mut path = url.path_segments()?;
    if path.next() != Some(storefront)
        || !page.iter().all(|segment| path.next() == Some(*segment))
        || path.next().is_none_or(str::is_empty)
        || path.next() != Some(id)
        || path.next().is_some()
    {
        return None;
    }
    url.set_query(None);
    url.set_fragment(None);
    Some(url)
}

#[derive(Deserialize)]
struct ArtistData<T> {
    data: T,
}

#[derive(Deserialize)]
struct Sections<'a> {
    #[serde(borrow)]
    sections: Vec<Section<'a>>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Section<'a> {
    id: Option<String>,
    item_kind: String,
    #[serde(borrow)]
    items: Vec<&'a RawValue>,
}

impl Section<'_> {
    fn items(&self) -> impl Iterator<Item = Value> + '_ {
        self.items
            .iter()
            .filter_map(|item| serde_json::from_str(item.get()).ok())
    }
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
struct WideMotion {
    #[serde(rename = "motionArtistWide16x9")]
    wide: Option<Motion>,
    #[serde(rename = "motionArtistFullscreen16x9")]
    fullscreen: Option<Motion>,
}

fn page_sections(html: &str) -> Option<ArtistData<Vec<ArtistData<Sections<'_>>>>> {
    let json = html
        .split_once("id=\"serialized-server-data\">")?
        .1
        .split_once("</script>")?
        .0;
    serde_json::from_str(json).ok()
}

fn album_from_page(html: &str, id: &str) -> Option<AlbumPresentation> {
    let track_list = format!("track-list - {id}");
    let header = format!("album-detail-header - {id}");
    let mut presentation = None::<AlbumPresentation>;
    for section in page_sections(html)?
        .data
        .into_iter()
        .flat_map(|page| page.data.sections)
    {
        match section.item_kind.as_str() {
            "trackLockup" if section.id.as_deref() == Some(&track_list) => {
                let album = presentation.get_or_insert_with(AlbumPresentation::default);
                album
                    .popular_tracks
                    .extend(section.items().filter_map(|item| {
                        let song = &item["contentDescriptor"];
                        if item["showPopularityIndicator"].as_bool() != Some(true)
                            || song["kind"].as_str() != Some("song")
                        {
                            return None;
                        }
                        song["identifiers"]["storeAdamID"]
                            .as_str()
                            .filter(|id| !id.is_empty())
                            .map(str::to_owned)
                    }));
            }
            "containerDetailHeaderLockup" => {
                if let Some(item) = section
                    .items()
                    .find(|item| item["id"].as_str() == Some(&header))
                {
                    let album = presentation.get_or_insert_with(AlbumPresentation::default);
                    album.motion_url = item
                        .pointer("/videoArtwork/dictionary/motionDetailSquare")
                        .and_then(|motion| Motion::deserialize(motion).ok())
                        .and_then(|motion| motion.url());
                }
            }
            _ => {}
        }
    }
    presentation
}

fn artist_from_page(html: &str, id: &str) -> Option<ArtistPresentation> {
    let pages = page_sections(html)?;
    let (header, bio, sections) = pages.data.into_iter().find_map(|page| {
        let sections = page.data.sections;
        let header = sections
            .iter()
            .filter(|section| section.item_kind == "artistDetailHeader")
            .flat_map(Section::items)
            .find(|item| item["id"].as_str() == Some(id))?;
        let bio = header["bio"]
            .as_str()
            .map(str::trim)
            .filter(|bio| !bio.is_empty())
            .map(str::to_owned);
        let header = Header::deserialize(&header).unwrap_or_default();
        Some((header, bio, sections))
    })?;
    let wide_image = header.wide_artwork.and_then(|artwork| {
        artwork
            .dictionary
            .rendition(1600, artwork.crop_style.as_deref())
    });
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
        hero.motion_url = motion.url();
        hero.motion_poster = motion
            .preview_frame
            .and_then(|photo| photo.rendition(1600, artwork.crop_style.as_deref()));
    }
    Some(hero)
}

fn concerts_from_page(html: &str, id: &str) -> Option<Vec<ArtistConcert>> {
    let header_id = format!("artist-concert-detail-header - {id}");
    let page = page_sections(html)?.data.into_iter().find(|page| {
        page.data
            .sections
            .iter()
            .filter(|section| section.item_kind == "artistConcertsHeaderLockup")
            .flat_map(Section::items)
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

fn concert_schedule(
    item: &serde_json::Value,
    subtitle: &str,
) -> Option<cortland_core::ConcertSchedule> {
    let artwork = &item["artwork"];
    let start = chrono::DateTime::parse_from_rfc3339(artwork["date"].as_str()?).ok()?;
    let zone = artwork["timeZone"]
        .as_str()?
        .parse::<chrono_tz::Tz>()
        .ok()?;
    // Split from the end so punctuation inside venue names survives.
    let mut parts = subtitle.rsplitn(3, '·').map(str::trim);
    let local_time = parts.next()?;
    let date = parts.next()?;
    let venue = parts.next()?;
    if venue.is_empty() || date.is_empty() || local_time.is_empty() {
        return None;
    }
    Some(cortland_core::ConcertSchedule {
        local_date: start.with_timezone(&zone).date_naive().to_string(),
        venue: venue.to_owned(),
        local_time: local_time.to_owned(),
    })
}

fn artist_concerts(sections: Vec<Section<'_>>) -> Vec<ArtistConcert> {
    let mut seen = HashSet::new();
    sections
        .iter()
        .filter(|section| section.item_kind == "calendarEventLockup")
        .flat_map(Section::items)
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
                schedule: concert_schedule(&item, &event.subtitle),
                details: event.subtitle,
            })
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn album_presentation_uses_only_the_requested_header_and_tracks() {
        let page = r#"<script id="serialized-server-data">{"data":[{"data":{"sections":[
            {"itemKind":"containerDetailHeaderLockup","items":[
                {"id":"album-detail-header - 41","videoArtwork":{"dictionary":{"motionDetailSquare":
                    {"video":"https://mvod.itunes.apple.com/other.m3u8"}}}},
                {"id":"album-detail-header - 42","videoArtwork":{"dictionary":{"motionDetailSquare":
                    {"video":"https://mvod.itunes.apple.com/cover.m3u8"}}}},
                {"id":"album-detail-header - 44","videoArtwork":{"dictionary":{"motionDetailSquare":
                    {"video":"https://example.com/cover.m3u8"}}}}
            ]},
            {"id":"track-list - 42","itemKind":"trackLockup","items":[
                {"showPopularityIndicator":true,"contentDescriptor":{"kind":"song","identifiers":{"storeAdamID":"7"}}},
                {"showPopularityIndicator":false,"contentDescriptor":{"kind":"song","identifiers":{"storeAdamID":"8"}}},
                {"showPopularityIndicator":true,"contentDescriptor":{"kind":"musicVideo","identifiers":{"storeAdamID":"9"}}}
            ]},
            {"id":"track-list - 43","itemKind":"trackLockup","items":[
                {"showPopularityIndicator":true,"contentDescriptor":{"kind":"song","identifiers":{"storeAdamID":"10"}}}
            ]},
            {"id":"track-list - 44","itemKind":"trackLockup","items":[]}
        ]}}]}</script>"#;

        let album = album_from_page(page, "42").unwrap();
        assert_eq!(album.popular_tracks, HashSet::from(["7".into()]));
        assert_eq!(
            album.motion_url.as_deref(),
            Some("https://mvod.itunes.apple.com/cover.m3u8")
        );
        let static_album = album_from_page(page, "43").unwrap();
        assert_eq!(static_album.popular_tracks, HashSet::from(["10".into()]));
        assert!(static_album.motion_url.is_none());
        let invalid_motion = album_from_page(page, "44").unwrap();
        assert!(invalid_motion.popular_tracks.is_empty());
        assert!(invalid_motion.motion_url.is_none());
        assert!(album_from_page(page, "45").is_none());
    }

    use serde_json::json;

    #[test]
    fn canonical_artist_url_requires_the_active_storefront_and_artist() {
        let base = Url::parse("https://music.apple.com/us/artist/17").unwrap();
        let canonical = "https://music.apple.com/us/artist/some-artist/17";
        assert_eq!(
            canonical_catalog_url(
                &format!("{canonical}?uo=4#artist"),
                &base,
                "us",
                &["artist"],
                "17"
            )
            .unwrap()
            .as_str(),
            canonical
        );
        for invalid in [
            "http://music.apple.com/us/artist/some-artist/17",
            "https://example.com/us/artist/some-artist/17",
            "https://music.apple.com/ca/artist/some-artist/17",
            "https://music.apple.com/us/album/some-artist/17",
            "https://music.apple.com/us/artist/17",
            "https://music.apple.com/us/artist/some-artist/18",
        ] {
            assert!(canonical_catalog_url(invalid, &base, "us", &["artist"], "17").is_none());
        }
    }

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
            "artwork": {"date":"2026-12-08T03:00:00Z", "timeZone":"America/Mexico_City"},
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
                schedule: Some(cortland_core::ConcertSchedule {
                    local_date: "2026-12-07".into(),
                    venue: "Puerta 9 Estadio GNP Seguros".into(),
                    local_time: "9 PM".into(),
                }),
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
