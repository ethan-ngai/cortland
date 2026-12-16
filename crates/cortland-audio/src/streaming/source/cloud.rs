use super::{
    ByteRange, MediaResource, StreamSource, header, media_bytes, playback, response_error,
};
use crate::{
    native::decode::Decoder,
    streaming::{Emission, Producer},
};
use cortland_core::CoreResult;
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

const BLOCK: u64 = 512 * 1024;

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
    fn open(source: &Arc<StreamSource>, url: Url, cancelled: Arc<AtomicBool>) -> CoreResult<Self> {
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
        let (url, recording) = source.cloud.resolve(id)?;
        let file = CloudFile::open(source, url, self.cancelled.clone())?;
        let stream = MediaSourceStream::new(Box::new(file), Default::default());
        let mut probe = Decoder::probe(stream, &Hint::new())?;
        recording.observe_stream(&mut probe);
        let mut decoder = Decoder::from_probe(probe)?;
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

    fn first_upload(
        catalog: &impl cortland_core::CatalogProvider,
    ) -> CoreResult<cortland_core::Track> {
        use cortland_core::{CoreError, LibraryItem, LibrarySection};

        let mut cursor = None;
        for _ in 0..10 {
            let page = catalog.fetch_library_page(LibrarySection::Songs, cursor.as_deref())?;
            if let Some(upload) = page.items.into_iter().find_map(|item| match item {
                LibraryItem::Song(track)
                    if track.cloud_upload && track.duration > Duration::from_secs(4) =>
                {
                    Some(track)
                }
                _ => None,
            }) {
                return Ok(upload);
            }
            cursor = page.next;
            if cursor.is_none() {
                break;
            }
        }
        Err(CoreError::Unavailable(
            "A personal upload longer than four seconds in the first ten library pages",
        ))
    }

    /// Exercise the real stream worker without an output device, Store
    /// session or native helper. Never print identifiers, URLs or tags.
    #[test]
    #[ignore = "requires CORTLAND_APPLE_PROFILE_DIR and a personal upload"]
    fn live_token_only_upload() -> CoreResult<()> {
        use cortland_core::TokenProvider;
        use cortland_native::ProfileTokens;
        use std::{env, path::PathBuf};

        let profile =
            PathBuf::from(env::var_os("CORTLAND_APPLE_PROFILE_DIR").expect("profile directory"));
        let saved = ProfileTokens::load(&profile)?;
        let session = cortland_apple::MusicSession::authorize(
            saved.developer_or_web_token()?,
            saved.media_user_token()?.expect("missing subscriber token"),
        )?;
        check_upload(session)
    }

    #[test]
    #[ignore = "requires an independently authorized Music API token pair and a personal upload"]
    fn live_injected_upload() -> CoreResult<()> {
        check_upload(cortland_apple::MusicSession::from_environment()?)
    }

    fn check_upload(session: cortland_apple::MusicSession) -> CoreResult<()> {
        use crate::streaming::{
            Packet, Selection, StreamConfig, StreamEvent, StreamStartMode, WorkerWake, open,
        };
        use cortland_core::CoreError;

        let config = StreamConfig::uploads(session.tokens());
        let track = first_upload(&session.catalog())?;
        let duration = track.duration;
        for offset in [
            Duration::ZERO,
            duration / 2,
            duration - Duration::from_secs(2),
        ] {
            let mut reader = open(
                &config,
                &track.id,
                Selection::test_stereo(),
                StreamStartMode::Immediate(offset),
                None,
                WorkerWake::default(),
            )?;
            reader.activate();
            let event = reader
                .events
                .recv_timeout(Duration::from_secs(45))
                .expect("upload startup")?;
            let StreamEvent::Ready(ready) = event else {
                panic!("expected immediate playback")
            };
            assert_eq!(ready.start, offset);
            let mut count = 0_u64;
            loop {
                match reader
                    .packets
                    .recv_timeout(Duration::from_secs(45))
                    .expect("upload stalled")?
                {
                    Packet::Audio(pcm) => {
                        assert!(!pcm.is_empty() && pcm.iter().all(|sample| sample.is_finite()));
                        count += pcm.len() as u64;
                    }
                    Packet::End => break,
                    _ => panic!("unexpected upload packet"),
                }
            }
            let rate = ready.format.sample_rate;
            let samples_per_second = u64::from(rate) * u64::from(ready.format.channels);
            assert!(count > 0 && samples_per_second > 0);
            let decoded = Duration::from_secs_f64(count as f64 / samples_per_second as f64);
            assert!(
                decoded.abs_diff(duration - offset) < Duration::from_secs(1),
                "unexpected decoded duration"
            );
            eprintln!("upload decoded to EOF at {rate} Hz");
        }

        let cloud = config.cloud_library();
        let recording = cloud.cached(&track.id).expect("upload tags");
        let tags = recording
            .stream_tags()
            .expect("decoder published stream metadata");
        // Report field availability only. Never print private values or identifiers.
        eprintln!(
            "library: artwork={} composer={} track={} disc={}",
            track.artwork_url.is_some(),
            !track.writers.is_empty(),
            track.number > 0,
            track.disc_number.is_some()
        );
        eprintln!(
            "playback: artwork={} composer={} year={} track={} disc={} bitrate={} sampleRate={} cloudId={}",
            recording.has_artwork,
            recording.composer_name.is_some(),
            recording.year.is_some(),
            recording.track_number.is_some(),
            recording.disc_number.is_some(),
            recording.bit_rate.is_some(),
            recording.sample_rate.is_some(),
            recording.cloud_id.is_some()
        );
        let fields = serde_json::to_value(tags).unwrap();
        let present: Vec<_> = fields
            .as_object()
            .unwrap()
            .iter()
            .filter_map(|(key, value)| (!value.is_null()).then_some(key.as_str()))
            .collect();
        eprintln!("stream fields: {present:?}");
        assert!(matches!(
            cloud.require_cloud_lyrics(&track.id),
            Err(CoreError::AuthRequired(_))
        ));
        Ok(())
    }

    #[test]
    fn one_probe_recovers_id3_lyrics_and_still_decodes_audio() {
        use cortland_native::cloud::Recording;
        // ID3v2.3 preceding mono 8 kHz PCM. Use syncsafe tag length bytes.
        let mut bytes = b"ID3\x03\0\0\0\0\0\0".to_vec();
        for (key, value) in [
            (b"USLT", b"\0eng\0[00:01.20]First".as_slice()),
            (b"TCOM", b"\0Composer"),
            (b"TYER", b"\x002025"),
            (b"TCOP", b"\0Rights"),
            (b"TIT1", b"\0Group"),
            (b"COMM", b"\0eng\0Note"),
            (b"TEXT", b"\0Writer"),
            (b"TBPM", b"\x00124"),
            (b"TRCK", b"\x0003/12"),
            (b"TPOS", b"\x0002"),
            (b"TSRC", b"\0TEST123"),
        ] {
            bytes.extend_from_slice(key);
            bytes.extend_from_slice(&(value.len() as u32).to_be_bytes());
            bytes.extend_from_slice(&[0, 0]);
            bytes.extend_from_slice(value);
        }
        let size = bytes.len() - 10;
        bytes[8] = (size >> 7) as u8;
        bytes[9] = (size & 127) as u8;
        bytes.extend_from_slice(b"RIFF\x28\0\0\0WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend_from_slice(b"\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data\x04\0\0\0\x01\0\x02\0");
        let stream = MediaSourceStream::new(Box::new(io::Cursor::new(bytes)), Default::default());
        let mut probe = Decoder::probe(stream, &Hint::new()).unwrap();
        let recording = Recording::default();
        let cached = recording.clone();
        assert!(cached.stream_tags().is_none());
        recording.observe_stream(&mut probe);
        let mut decoder = Decoder::from_probe(probe).unwrap();
        assert_eq!(decoder.read().unwrap().unwrap().len(), 2);
        let tags = cached.supplement(Default::default());
        assert_eq!(tags.lyrics.as_deref(), Some("[00:01.20]First"));
        assert_eq!(tags.composer.as_deref(), Some("Composer"));
        assert_eq!(tags.release_date.as_deref(), Some("2025"));
        assert_eq!(tags.copyright.as_deref(), Some("Rights"));
        let stream = cached.stream_tags().unwrap();
        assert_eq!(stream.grouping.as_deref(), Some("Group"));
        assert_eq!(stream.comment.as_deref(), Some("Note"));
        assert_eq!(stream.lyricist.as_deref(), Some("Writer"));
        assert_eq!(stream.bpm.as_deref(), Some("124"));
        assert_eq!(stream.track_number.as_deref(), Some("03/12"));
        assert_eq!(stream.disc_number.as_deref(), Some("02"));
        assert_eq!(stream.isrc.as_deref(), Some("TEST123"));
        assert!(
            Recording::default()
                .supplement(Default::default())
                .lyrics
                .is_none()
        );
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
