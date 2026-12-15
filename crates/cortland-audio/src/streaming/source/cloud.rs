use super::{
    ByteRange, MediaResource, StreamSource, header, limited_body, media_bytes, playback,
    response_error, sign_in,
};
use crate::{
    native::decode::Decoder,
    streaming::{Emission, Producer},
};
use cortland_core::{CoreError, CoreResult};
use serde::Deserialize;
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use symphonia::core::{
    io::{MediaSource, MediaSourceStream},
    probe::Hint,
};
use url::Url;

const PLAYBACK: &str = "https://play.music.apple.com/WebObjects/MZPlay.woa/wa/webPlayback";
const BLOCK: u64 = 512 * 1024;

#[derive(Deserialize)]
struct Response {
    #[serde(rename = "songList", default)]
    songs: Vec<Song>,
}
#[derive(Deserialize)]
struct Song {
    #[serde(default)]
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    #[serde(rename = "URL")]
    url: Option<String>,
}

impl StreamSource {
    fn cloud_url(&self, id: &str) -> CoreResult<Url> {
        let developer = self.tokens.developer_or_web_token()?;
        let user = self.tokens.media_user_token()?.ok_or_else(sign_in)?;
        let mut response = self
            .agent
            .post(PLAYBACK)
            .header(header::AUTHORIZATION, format!("Bearer {developer}"))
            .header("X-Apple-Music-User-Token", user)
            .header(header::ORIGIN, "https://music.apple.com")
            .header(header::ACCEPT, "application/json")
            .send_json(serde_json::json!({"universalLibraryId":id}))
            .map_err(|_| {
                CoreError::Network("Apple Music library playback request failed".into())
            })?;
        match response.status().as_u16() {
            200 => {}
            401 | 403 => return Err(sign_in()),
            _ => return Err(response_error(&response)),
        }
        let result: Response = serde_json::from_slice(&limited_body(&mut response, 256 * 1024)?)
            .map_err(|_| playback("Invalid Apple Music library playback response"))?;
        result
            .songs
            .into_iter()
            .next()
            .and_then(|song| {
                song.assets
                    .into_iter()
                    .find_map(|asset| Url::parse(&asset.url?).ok())
            })
            .ok_or(CoreError::Unavailable("A stream for this library song"))
    }
}

// Keep only one range in memory, including for long uploads and seeks near EOF.
struct CloudFile {
    source: Arc<StreamSource>,
    url: Arc<Url>,
    cancelled: Arc<AtomicBool>,
    length: u64,
    position: u64,
    offset: u64,
    bytes: Vec<u8>,
}

impl CloudFile {
    fn open(source: &Arc<StreamSource>, id: &str, cancelled: Arc<AtomicBool>) -> CoreResult<Self> {
        let url = source.cloud_url(id)?;
        let (url, response) = source.cdn_request(
            url,
            Some(ByteRange {
                offset: 0,
                length: BLOCK,
            }),
        )?;
        if !response.status().is_success() {
            return Err(response_error(&response));
        }
        let length = response
            .headers()
            .get(header::CONTENT_RANGE)
            .and_then(|v| v.to_str().ok()?.split_once('/')?.1.parse::<u64>().ok())
            .filter(|&n| n > 0)
            .ok_or_else(|| playback("Missing library asset length"))?;
        let bytes = media_bytes(
            response,
            Some(ByteRange {
                offset: 0,
                length: length.min(BLOCK),
            }),
        )?;
        Ok(Self {
            source: source.clone(),
            url: Arc::new(url),
            cancelled,
            length,
            position: 0,
            offset: 0,
            bytes,
        })
    }
}

impl MediaSource for CloudFile {
    fn is_seekable(&self) -> bool {
        true
    }
    fn byte_len(&self) -> Option<u64> {
        Some(self.length)
    }
}

impl Seek for CloudFile {
    fn seek(&mut self, from: SeekFrom) -> io::Result<u64> {
        self.position = match from {
            SeekFrom::Start(pos) => Some(pos),
            SeekFrom::Current(delta) => self.position.checked_add_signed(delta),
            SeekFrom::End(delta) => self.length.checked_add_signed(delta),
        }
        .ok_or(io::ErrorKind::InvalidInput)?;
        Ok(self.position)
    }
}

impl Read for CloudFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() || self.position >= self.length {
            return Ok(0);
        }
        if self.cancelled.load(Ordering::Relaxed) {
            return Err(io::Error::other("Playback stopped"));
        }
        if !(self.offset..self.offset + self.bytes.len() as u64).contains(&self.position) {
            let range = ByteRange {
                offset: self.position,
                length: BLOCK.min(self.length - self.position),
            };
            self.bytes = super::read_for_playback(&self.cancelled, || {
                self.source.fetch_once(&MediaResource {
                    url: self.url.clone(),
                    byte_range: Some(range),
                })
            })
            .map_err(io::Error::other)?;
            self.offset = self.position;
        }
        let count = self.bytes[(self.position - self.offset) as usize..]
            .as_ref()
            .read(buf)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl Producer {
    pub(in crate::streaming) fn play_cloud(
        &mut self,
        source: &Arc<StreamSource>,
        id: &str,
        position: Duration,
        handoff: bool,
    ) -> CoreResult<()> {
        let file = CloudFile::open(source, id, self.cancelled.clone())?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut decoder = Decoder::from_source(stream, &Hint::new())?;
        let position = if handoff {
            self.await_handoff()?
        } else {
            position
        };
        if !position.is_zero() {
            decoder.seek(position)?;
        }
        let format = decoder.format();
        let mut emission = Emission::new(position, position);
        while let Some(samples) = decoder.read()? {
            self.check_cancelled()?;
            self.send_pcm(format, &mut emission, samples.to_vec())?;
        }
        if self.notify.is_some() {
            return Err(playback("Empty library song"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    struct NoCredentials;
    impl cortland_core::TokenProvider for NoCredentials {
        fn developer_or_web_token(&self) -> CoreResult<String> {
            unreachable!()
        }
        fn media_user_token(&self) -> CoreResult<Option<String>> {
            unreachable!()
        }
    }
    #[test]
    fn buffered_upload_seeks_and_stops_at_eof() {
        let mut file = CloudFile {
            source: Arc::new(StreamSource::new(Arc::new(NoCredentials), None)),
            url: Arc::new(Url::parse("https://store.blobstore.apple.com/song").unwrap()),
            cancelled: Arc::default(),
            length: 8,
            position: 4,
            offset: 4,
            bytes: vec![1, 2, 3, 4],
        };
        file.seek(SeekFrom::End(-2)).unwrap();
        let mut buf = [0; 4];
        assert_eq!(file.read(&mut buf).unwrap(), 2);
        assert_eq!(buf, [3, 4, 0, 0]);
        assert_eq!(file.read(&mut buf).unwrap(), 0);
        assert!(file.seek(SeekFrom::Current(-9)).is_err());
        file.seek(SeekFrom::Start(4)).unwrap();
        file.cancelled.store(true, Ordering::Relaxed);
        assert!(file.read(&mut buf).is_err());
    }
}
