use crate::AppleCatalog;
use cortland_core::{CoreError, CoreResult};
use m3u8_rs::{MediaPlaylist, parse_master_playlist_res, parse_media_playlist_res};
use serde::Deserialize;
use url::Url;

const UNAVAILABLE: CoreError = CoreError::Unavailable("Motion artwork");
const MANIFEST_LIMIT: u64 = 128 * 1024;
const VIDEO_LIMIT: u64 = 12 * 1024 * 1024;

impl AppleCatalog {
    pub(crate) fn download_artwork_video(&self, url: &str) -> CoreResult<Vec<u8>> {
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
                    && variant.resolution.as_ref().is_some_and(|size| {
                        size.width.max(size.height) <= 864 && size.width.min(size.height) <= 486
                    })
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
pub(crate) struct Photo {
    url: String,
    width: u32,
    height: u32,
}

impl Photo {
    pub(crate) fn logo_rendition(&self, crop: Option<&str>) -> Option<String> {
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

    pub(crate) fn rendition(&self, max_width: u32, crop: Option<&str>) -> Option<String> {
        let width = self.width.min(max_width);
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
#[serde(rename_all = "camelCase")]
pub(crate) struct Motion {
    video: String,
    pub(crate) preview_frame: Option<Photo>,
}

impl Motion {
    pub(crate) fn url(&self) -> Option<String> {
        Url::parse(&self.video)
            .ok()
            .filter(motion_host)
            .map(Into::into)
    }
}
