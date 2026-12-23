use crate::AppleCatalog;
use cortland_core::traits::{
    ArtworkVideoPreview, HD_ARTWORK_VIDEO_SIZE, UHD_ARTWORK_VIDEO_SIZE,
    artwork_video_dimensions_supported,
};
use cortland_core::{CoreError, CoreResult};
use m3u8_rs::{MediaPlaylist, parse_master_playlist_res, parse_media_playlist_res};
use serde::Deserialize;
use std::{
    io::{self, Read},
    time::Duration,
};
use url::Url;

const UNAVAILABLE: CoreError = CoreError::Unavailable("Motion artwork");
const MANIFEST_LIMIT: u64 = 128 * 1024;
const VIDEO_LIMIT: u64 = 48 * 1024 * 1024;
const PREVIEW_LIMIT: u64 = 5 * 1024 * 1024;
const UHD_PREVIEW_LIMIT: u64 = 8 * 1024 * 1024;
// Leave room for container overhead in Apple's 35-second maximum album loop.
const MAX_AVERAGE_BANDWIDTH: u64 = (VIDEO_LIMIT * 8) / 40;

impl AppleCatalog {
    pub(crate) fn download_artwork_video(
        &self,
        url: &str,
        display_size: (u32, u32),
        preview: Option<ArtworkVideoPreview<'_>>,
    ) -> CoreResult<Vec<u8>> {
        let master_url = Url::parse(url).map_err(|_| UNAVAILABLE)?;
        let master = self.motion_manifest(&master_url)?;
        let manifest = parse_master_playlist_res(&master).map_err(|_| UNAVAILABLE)?;
        let variant = motion_variant(&manifest.variants, display_size).ok_or(UNAVAILABLE)?;

        let preview_limit = if display_size == UHD_ARTWORK_VIDEO_SIZE {
            UHD_PREVIEW_LIMIT
        } else {
            PREVIEW_LIMIT
        };
        let media_url = master_url.join(&variant.uri).map_err(|_| UNAVAILABLE)?;
        if variant
            .resolution
            .as_ref()
            .is_some_and(|size| size.width == size.height)
            && let Some(asset) = direct_motion_asset(&media_url)
            && let Some((mut body, mut bytes)) = self.open_direct_motion(&asset, preview_limit)
        {
            if let Some(publish) = preview {
                publish(&bytes);
            }
            body.read_to_end(&mut bytes)
                .map_err(|_| CoreError::Network("Couldn't read Apple artwork".into()))?;
            return Ok(bytes);
        }

        let media = self.motion_manifest(&media_url)?;
        let playlist = parse_media_playlist_res(&media).map_err(|_| UNAVAILABLE)?;
        let file = byte_range_asset(&playlist).ok_or(UNAVAILABLE)?;
        let asset = media_url.join(file).map_err(|_| UNAVAILABLE)?;
        let Some((preview_end, publish)) = preview_end(&playlist, preview_limit).zip(preview)
        else {
            return self.motion_bytes(&asset, VIDEO_LIMIT);
        };
        if !motion_host(&asset) {
            return Err(UNAVAILABLE);
        }
        let response = self
            .agent
            .get(asset.as_str())
            .call()
            .map_err(crate::catalog::map_http_error)?;
        let body = response.into_body();
        let bytes = crate::catalog::artwork_body_buffer(&body, VIDEO_LIMIT);
        let body = body.into_with_config().limit(VIDEO_LIMIT).reader();
        read_motion_asset(body, bytes, preview_end, publish)
            .map_err(|_| CoreError::Network("Couldn't read Apple artwork".into()))
    }

    fn motion_manifest(&self, url: &Url) -> CoreResult<std::sync::Arc<Vec<u8>>> {
        if !motion_host(url) {
            return Err(UNAVAILABLE);
        }
        self.responses.get_or_fetch(
            url.as_str(),
            None,
            crate::response_cache::CATALOG_TTL,
            || self.download_artwork(url, MANIFEST_LIMIT),
        )
    }

    fn open_direct_motion(
        &self,
        asset: &Url,
        preview_limit: u64,
    ) -> Option<(impl Read + use<>, Vec<u8>)> {
        let body = self
            .agent
            .get(asset.as_str())
            .config()
            .timeout_recv_response(Some(Duration::from_millis(350)))
            .build()
            .call()
            .ok()?
            .into_body();
        let mut bytes = crate::catalog::artwork_body_buffer(&body, VIDEO_LIMIT);
        let mut body = body.into_with_config().limit(VIDEO_LIMIT).reader();
        read_direct_motion_prefix(&mut body, &mut bytes, preview_limit).ok()?;
        Some((body, bytes))
    }

    fn motion_bytes(&self, url: &Url, limit: u64) -> CoreResult<Vec<u8>> {
        if !motion_host(url) {
            return Err(UNAVAILABLE);
        }
        self.download_artwork(url, limit)
    }
}

fn motion_variant(
    variants: &[m3u8_rs::VariantStream],
    display_size: (u32, u32),
) -> Option<&m3u8_rs::VariantStream> {
    let fullscreen = display_size == UHD_ARTWORK_VIDEO_SIZE;
    let limit = if fullscreen {
        UHD_ARTWORK_VIDEO_SIZE
    } else {
        HD_ARTWORK_VIDEO_SIZE
    };
    variants
        .iter()
        .filter_map(|variant| {
            let size = variant.resolution.as_ref()?;
            let (width, height) = (
                u32::try_from(size.width).ok()?,
                u32::try_from(size.height).ok()?,
            );
            let bitrate = variant.average_bandwidth.unwrap_or(variant.bandwidth);
            let codec = variant.codecs.as_deref()?;
            let hevc = codec.starts_with("hvc1.") || codec.starts_with("hev1.");
            let video_range = variant
                .other_attributes
                .as_ref()
                .and_then(|attrs| attrs.get("VIDEO-RANGE"));
            let codec_limit = if hevc { limit } else { HD_ARTWORK_VIDEO_SIZE };
            if variant.is_i_frame
                || !(hevc || codec.starts_with("avc1."))
                || video_range.is_some_and(|range| range.as_str() != "SDR")
                || !artwork_video_dimensions_supported((width, height), codec_limit)
                || bitrate > MAX_AVERAGE_BANDWIDTH
            {
                return None;
            }

            // Protect detail at the layout's device-pixel size. Among equal sizes, favor bit rate.
            let scale = (f64::from(display_size.0) / f64::from(width))
                .max(f64::from(display_size.1) / f64::from(height));
            // About 4 Mbps is enough for most 1080p HEVC loops. UHD gets the full budget.
            let over_target = !fullscreen && hevc && bitrate > 4_000_000;
            Some((scale, hevc, over_target, bitrate, variant))
        })
        .min_by(
            |(left_scale, left_hevc, left_over, left_bitrate, _),
             (right_scale, right_hevc, right_over, right_bitrate, _)| {
                (left_scale > &1.0)
                    .cmp(&(right_scale > &1.0))
                    .then_with(|| {
                        (left_scale - 1.0)
                            .abs()
                            .total_cmp(&(right_scale - 1.0).abs())
                    })
                    .then_with(|| right_hevc.cmp(left_hevc))
                    .then_with(|| left_over.cmp(right_over))
                    .then_with(|| right_bitrate.cmp(left_bitrate))
            },
        )
        .map(|(_, _, _, _, variant)| variant)
}

fn motion_host(url: &Url) -> bool {
    url.scheme() == "https"
        && url.host_str() == Some("mvod.itunes.apple.com")
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
}

fn direct_motion_asset(media: &Url) -> Option<Url> {
    if !motion_host(media) {
        return None;
    }
    let file = media.path_segments()?.next_back()?.strip_suffix(".m3u8")?;
    if !file.contains("_Anull_video_") {
        return None;
    }
    // Apple's square renditions often put the single MP4 beside the media playlist.
    let separator = if file.ends_with('-') { "" } else { "-" };
    let mut asset = media.clone();
    asset
        .path_segments_mut()
        .ok()?
        .pop()
        .push(&format!("{file}{separator}.mp4"));
    Some(asset)
}

fn read_direct_motion_prefix(
    body: &mut impl Read,
    bytes: &mut Vec<u8>,
    limit: u64,
) -> io::Result<()> {
    // Confirm the expected fragmented MP4 before committing to the direct URL.
    for expected in [b"ftyp", b"moov", b"moof", b"mdat"] {
        let mut header = [0_u8; 8];
        body.read_exact(&mut header)?;
        let size = u64::from(u32::from_be_bytes(header[..4].try_into().unwrap()));
        if &header[4..] != expected || size <= 8 || bytes.len() as u64 + size > limit {
            return Err(io::ErrorKind::InvalidData.into());
        }
        bytes.extend_from_slice(&header);
        let payload = size - 8;
        if body.by_ref().take(payload).read_to_end(bytes)? as u64 != payload {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
    }
    Ok(())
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

fn preview_end(playlist: &MediaPlaylist, limit: u64) -> Option<u64> {
    let first = playlist.segments.first()?;
    let init_range = first.map.as_ref()?.byte_range.as_ref()?;
    let media_range = first.byte_range.as_ref()?;
    if init_range.offset == Some(0)
        && init_range.length > 0
        && media_range.offset == Some(init_range.length)
        && media_range.length > 0
    {
        init_range
            .length
            .checked_add(media_range.length)
            .filter(|&end| end <= limit)
    } else {
        None
    }
}

fn read_motion_asset(
    mut body: impl Read,
    mut bytes: Vec<u8>,
    preview_end: u64,
    publish: &mut dyn FnMut(&[u8]),
) -> std::io::Result<Vec<u8>> {
    body.by_ref().take(preview_end).read_to_end(&mut bytes)?;
    if bytes.len() as u64 == preview_end {
        publish(&bytes);
    }
    body.read_to_end(&mut bytes)?;
    Ok(bytes)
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

#[cfg(test)]
mod tests {
    use super::{PREVIEW_LIMIT, byte_range_asset, preview_end, read_motion_asset};
    use crate::artwork_cache::ArtworkCache;
    use m3u8_rs::{ByteRange, Map, MediaPlaylist, MediaSegment};
    use std::{
        io::{self, Read},
        sync::{Arc, mpsc},
    };

    #[test]
    fn rendition_matches_device_size_and_uses_the_best_supported_bitrate() {
        let master = br#"#EXTM3U
#EXT-X-STREAM-INF:BANDWIDTH=300000,RESOLUTION=360x360,CODECS="avc1.64001f"
small.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=1600000,RESOLUTION=486x486,CODECS="avc1.64001f"
sharp-cover.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=800000,RESOLUTION=486x486,CODECS="avc1.64001f"
soft-cover.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6900000,RESOLUTION=1080x1080,CODECS="avc1.640020"
fullscreen.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=4000000,RESOLUTION=1080x1080,CODECS="hvc1.2.4.L123.B0"
hevc.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=5000000,RESOLUTION=1080x1080,CODECS="hvc1.2.4.L123.B0"
hevc-high.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=9000000,RESOLUTION=2160x2160,CODECS="hev1.2.4.L150.B0",VIDEO-RANGE=SDR
uhd.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=9900000,RESOLUTION=2160x2160,CODECS="hvc1.2.4.L150.B0",VIDEO-RANGE=PQ
hdr.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=12000000,RESOLUTION=1080x1080,CODECS="avc1.640020"
over-budget.m3u8
#EXT-X-STREAM-INF:BANDWIDTH=6000000,RESOLUTION=2160x2160,CODECS="avc1.640020"
over-limit.m3u8
"#;
        let master = super::parse_master_playlist_res(master).unwrap();
        let select = |size| {
            super::motion_variant(&master.variants, size)
                .unwrap()
                .uri
                .as_str()
        };
        assert_eq!(select((320, 320)), "small.m3u8");
        assert_eq!(select((472, 472)), "sharp-cover.m3u8");
        assert_eq!(select(super::HD_ARTWORK_VIDEO_SIZE), "hevc.m3u8");
        assert_eq!(select(super::UHD_ARTWORK_VIDEO_SIZE), "uhd.m3u8");
        let avc = master
            .variants
            .into_iter()
            .filter(|variant| {
                variant
                    .codecs
                    .as_deref()
                    .is_some_and(|codec| codec.starts_with("avc1."))
            })
            .collect::<Vec<_>>();
        assert_eq!(
            super::motion_variant(&avc, super::UHD_ARTWORK_VIDEO_SIZE)
                .unwrap()
                .uri,
            "fullscreen.m3u8"
        );
    }

    #[test]
    fn direct_motion_requires_a_known_asset_name_and_complete_fragment() {
        use super::{direct_motion_asset, read_direct_motion_prefix};
        use url::Url;

        for file in [
            "P123_Anull_video_gr210_sdr_486x486",
            "P123_Anull_video_gr210_sdr_486x486_-",
        ] {
            let url = Url::parse(&format!("https://mvod.itunes.apple.com/{file}.m3u8")).unwrap();
            let asset = direct_motion_asset(&url).unwrap();
            assert_eq!(
                asset.path(),
                format!("/{}-.mp4", file.trim_end_matches('-'))
            );
        }
        assert!(
            direct_motion_asset(&Url::parse("https://mvod.itunes.apple.com/master.m3u8").unwrap())
                .is_none()
        );

        let mut video = Vec::new();
        for name in [b"ftyp", b"moov", b"moof", b"mdat"] {
            video.extend_from_slice(&9_u32.to_be_bytes());
            video.extend_from_slice(name);
            video.push(1);
        }
        let mut body = [&video[..], b"tail"].concat();
        let mut received = Vec::new();
        read_direct_motion_prefix(&mut body.as_slice(), &mut received, PREVIEW_LIMIT).unwrap();
        assert_eq!(received, video);
        body.truncate(video.len() - 1);
        assert!(
            read_direct_motion_prefix(&mut body.as_slice(), &mut Vec::new(), PREVIEW_LIMIT)
                .is_err()
        );
        assert!(
            read_direct_motion_prefix(
                &mut b"not an MP4".as_slice(),
                &mut Vec::new(),
                PREVIEW_LIMIT
            )
            .is_err()
        );
    }

    #[test]
    fn preview_requires_bounded_contiguous_ranges_on_the_same_asset() {
        let mut playlist = MediaPlaylist {
            end_list: true,
            segments: vec![MediaSegment {
                uri: "motion.mp4".into(),
                map: Some(Map {
                    uri: "motion.mp4".into(),
                    byte_range: Some(ByteRange {
                        length: 100,
                        offset: Some(0),
                    }),
                    ..Map::default()
                }),
                byte_range: Some(ByteRange {
                    length: 250,
                    offset: Some(100),
                }),
                ..MediaSegment::default()
            }],
            ..MediaPlaylist::default()
        };
        assert_eq!(byte_range_asset(&playlist), Some("motion.mp4"));
        assert_eq!(preview_end(&playlist, PREVIEW_LIMIT), Some(350));

        let range = playlist.segments[0].byte_range.as_mut().unwrap();
        range.offset = None;
        assert_eq!(preview_end(&playlist, PREVIEW_LIMIT), None);
        let range = playlist.segments[0].byte_range.as_mut().unwrap();
        range.offset = Some(100);
        range.length = PREVIEW_LIMIT;
        assert_eq!(preview_end(&playlist, PREVIEW_LIMIT), None);
        assert_eq!(
            preview_end(&playlist, super::UHD_PREVIEW_LIMIT),
            Some(PREVIEW_LIMIT + 100)
        );
        playlist.segments[0].uri = "another.mp4".into();
        assert_eq!(byte_range_asset(&playlist), None);
    }

    #[test]
    fn same_url_followers_see_the_prefix_before_the_tail_finishes() {
        let cache = ArtworkCache::default();
        let (prefix_ready, prefix_received) = mpsc::channel();
        let (follower_ready, follower_received) = mpsc::channel();
        let (tail_ready, tail_wait) = mpsc::channel();
        let timeout = std::time::Duration::from_secs(2);
        std::thread::scope(|scope| {
            let shared = &cache;
            let leader = scope.spawn(move || {
                shared.load_motion("motion", None, |publish| {
                    let mut hold_tail = |bytes: &[u8]| {
                        publish(bytes);
                        prefix_ready.send(bytes.to_owned()).unwrap();
                        tail_wait.recv_timeout(timeout).unwrap();
                    };
                    Ok(read_motion_asset(
                        &[1_u8, 2, 3, 4][..],
                        Vec::with_capacity(4),
                        2,
                        &mut hold_tail,
                    )
                    .unwrap())
                })
            });
            assert_eq!(prefix_received.recv_timeout(timeout).unwrap(), [1, 2]);
            let follower = scope.spawn(move || {
                let mut preview = |bytes: &[u8]| follower_ready.send(bytes.to_vec()).unwrap();
                shared.load_motion("motion", Some(&mut preview), |_| {
                    panic!("duplicate request")
                })
            });
            let early_prefix = follower_received.recv_timeout(timeout);
            tail_ready.send(()).unwrap();
            assert_eq!(early_prefix.unwrap(), [1, 2]);
            let complete = leader.join().unwrap().unwrap();
            assert_eq!(*complete, [1, 2, 3, 4]);
            assert!(Arc::ptr_eq(&complete, &follower.join().unwrap().unwrap()));
            let warm = cache
                .load_motion("motion", None, |_| panic!("warm request"))
                .unwrap();
            assert!(Arc::ptr_eq(&complete, &warm));
        });
    }

    #[test]
    fn short_transfers_publish_no_prefix_and_body_errors_pass_through() {
        let mut publish = |_: &[u8]| panic!("short preview");
        assert_eq!(
            read_motion_asset(&[1_u8, 2][..], Vec::new(), 3, &mut publish).unwrap(),
            [1, 2]
        );
        struct BrokenBody;
        impl Read for BrokenBody {
            fn read(&mut self, _: &mut [u8]) -> io::Result<usize> {
                Err(io::Error::other("failed response"))
            }
        }
        assert_eq!(
            read_motion_asset(BrokenBody, Vec::new(), 3, &mut publish)
                .unwrap_err()
                .kind(),
            io::ErrorKind::Other
        );
    }
}
