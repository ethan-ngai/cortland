use super::{
    ByteRange, RenditionChoice, StreamSource, abortable, header, media_bytes, playback,
    read_for_playback, response_error,
};
use crate::{
    native::decode::Decoder,
    streaming::{Emission, Producer},
};
use cortland_core::{CoreResult, UploadMetadata};
use cortland_native::cloud::Recording;
use std::{
    io::{self, Read, Seek, SeekFrom},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use symphonia::core::io::{MediaSource, MediaSourceStream};
use ureq::http::Response;
use url::Url;

const BLOCK: u64 = 512 * 1024;

trait UploadSource: Send + Sync {
    fn check_session(&self) -> CoreResult<()>;
    fn validate(&self, id: &str) -> CoreResult<UploadMetadata>;
    fn resolve(&self, id: &str, tags: UploadMetadata) -> CoreResult<(Url, Recording)>;
    fn range(&self, url: &Url, range: ByteRange) -> CoreResult<(Url, Response<ureq::Body>)>;
}

impl UploadSource for StreamSource {
    fn check_session(&self) -> CoreResult<()> {
        self.tokens.check_session()
    }

    fn validate(&self, id: &str) -> CoreResult<UploadMetadata> {
        Ok(self.upload_catalog.library_upload(id)?.tags())
    }

    fn resolve(&self, id: &str, tags: UploadMetadata) -> CoreResult<(Url, Recording)> {
        self.cloud.resolve_upload(id, tags)
    }

    fn range(&self, url: &Url, range: ByteRange) -> CoreResult<(Url, Response<ureq::Body>)> {
        self.cdn_request(url.clone(), Some(range))
    }
}

// Keep only one range in memory, including for long uploads and seeks near EOF.
struct CloudFile {
    source: Arc<dyn UploadSource>,
    id: Box<str>,
    recording: Recording,
    url: Url,
    cancelled: Arc<AtomicBool>,
    length: u64,
    position: u64,
    offset: u64,
    bytes: Vec<u8>,
    remaining_blocks: Option<u8>,
}

// A library ID alone can also identify a catalog song. Validate before
// requesting a signed URL, including on renewal. The catalog owns the
// subscriber-scoped read cache so nearby seeks share the same lookup.
fn resolve_upload(
    source: &dyn UploadSource,
    id: &str,
    cancelled: &AtomicBool,
) -> CoreResult<(Url, Recording)> {
    if cancelled.load(Ordering::Relaxed) {
        return Err(crate::streaming::stopped());
    }
    source.check_session()?;
    let tags = source.validate(id)?;
    if cancelled.load(Ordering::Relaxed) {
        return Err(crate::streaming::stopped());
    }
    source.check_session()?;
    source.resolve(id, tags)
}

impl CloudFile {
    fn open(
        source: Arc<dyn UploadSource>,
        id: &str,
        cancelled: Arc<AtomicBool>,
    ) -> CoreResult<Self> {
        let (url, recording) = resolve_upload(source.as_ref(), id, &cancelled)?;
        let mut file = Self {
            source,
            id: id.into(),
            recording,
            url,
            cancelled,
            length: 0,
            position: 0,
            offset: 0,
            bytes: Vec::new(),
            remaining_blocks: None,
        };
        file.fill()?;
        Ok(file)
    }

    fn fill(&mut self) -> CoreResult<()> {
        if let Some(remaining) = &mut self.remaining_blocks {
            *remaining = remaining
                .checked_sub(1)
                .ok_or_else(|| playback("Upload metadata read limit reached"))?;
        }
        let range = ByteRange {
            offset: self.position,
            length: if self.length == 0 {
                BLOCK
            } else {
                BLOCK.min(self.length - self.position)
            },
        };
        let fetch = |url: &Url| {
            let read = || {
                // A signed CDN URL can outlive the session that obtained it.
                self.source.check_session()?;
                let (final_url, response) = self.source.range(url, range)?;
                self.source.check_session()?;
                if !response.status().is_success() {
                    return Err(response_error(&response));
                }
                let length = response
                    .headers()
                    .get(header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok()?.split_once('/')?.1.parse::<u64>().ok())
                    .filter(|&n| n > 0)
                    .ok_or_else(|| playback("Missing library asset length"))?;
                if self.length != 0 && self.length != length {
                    return Err(playback("Library asset length changed during playback"));
                }
                let bytes = media_bytes(
                    response,
                    Some(ByteRange {
                        length: range.length.min(length),
                        ..range
                    }),
                )?;
                self.source.check_session()?;
                Ok((final_url, length, bytes))
            };
            abortable(self.cancelled.clone(), || {
                read_for_playback(&*self.cancelled, read)
            })
        };
        let (url, length, bytes) = match fetch(&self.url) {
            Err(error) if crate::streaming::refresh_signed_urls(&error) => {
                // Resolve only the failed entry. Never send a subscriber token
                // to the CDN, and never splice a different upload into a decoder.
                let (url, recording) =
                    resolve_upload(self.source.as_ref(), &self.id, &self.cancelled)?;
                if self.length != 0 && !self.recording.same_asset(&recording) {
                    return Err(playback("Could not verify the renewed library asset"));
                }
                let block = fetch(&url)?;
                self.recording = recording;
                block
            }
            other => other?,
        };
        self.url = url;
        self.length = length;
        self.bytes = bytes;
        self.offset = self.position;
        Ok(())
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
            self.fill().map_err(io::Error::other)?;
        }
        self.source.check_session().map_err(io::Error::other)?;
        let count = self.bytes[(self.position - self.offset) as usize..]
            .as_ref()
            .read(buf)?;
        self.position += count as u64;
        Ok(count)
    }
}

impl crate::streaming::StreamConfig {
    /// Use the same validated library response as a subsequent media probe.
    pub fn library_upload(&self, id: &str) -> CoreResult<cortland_apple::LibraryUpload> {
        self.source.upload_catalog.library_upload(id)
    }

    /// Explicit, metadata-only request for a personal upload. Never called
    /// while browsing. Reuse this session's decoder probe when available.
    pub fn probe_upload_metadata(
        &self,
        id: &str,
        cancelled: Arc<AtomicBool>,
    ) -> CoreResult<Recording> {
        if !cortland_core::Track::is_cloud_id(id) {
            return Err(cortland_core::CoreError::Unavailable(
                "Apple library song ID",
            ));
        }
        if cancelled.load(Ordering::Relaxed) {
            return Err(crate::streaming::stopped());
        }
        if let Some(recording) = self.source.cloud.cached(id)
            && recording.stream_tags().is_some()
        {
            return Ok(recording);
        }
        let file = CloudFile::open(self.source.clone(), id, cancelled)?;
        file.metadata_only()
    }
}

impl CloudFile {
    fn probe(self) -> CoreResult<symphonia::core::probe::ProbeResult> {
        let recording = self.recording.clone();
        let stream = MediaSourceStream::new(Box::new(self), Default::default());
        recording
            .probe_stream(stream)
            .map_err(|error| playback(&format!("probe upload: {error}")))
    }

    fn metadata_only(mut self) -> CoreResult<Recording> {
        // Eight 512 KiB blocks including the first read in open(). Seeks
        // consume the same budget, including jumps to a trailing MP4 moov.
        self.remaining_blocks = Some(7);
        let recording = self.recording.clone();
        let cancelled = self.cancelled.clone();
        let source = self.source.clone();
        self.probe()?;
        source.check_session()?;
        if cancelled.load(Ordering::Relaxed) {
            return Err(crate::streaming::stopped());
        }
        Ok(recording)
    }
}

// Uploads have one source. Desktop catalog settings do not constrain it,
// but an explicit request must match before we publish any audio.
fn upload_decoder(file: CloudFile, choice: RenditionChoice) -> CoreResult<Decoder> {
    let decoder = Decoder::from_probe(file.probe()?)?;
    if let RenditionChoice::Exact(preference) = choice
        && !decoder.format().matches(preference)
    {
        return Err(cortland_core::CoreError::Unavailable(
            "Requested audio quality",
        ));
    }
    Ok(decoder)
}

impl Producer {
    pub(in crate::streaming) fn play_cloud(
        &mut self,
        source: &Arc<StreamSource>,
        id: &str,
        choice: RenditionChoice,
        position: Duration,
        handoff: bool,
    ) -> CoreResult<()> {
        let file = CloudFile::open(source.clone(), id, self.cancelled.clone())?;
        let mut decoder = upload_decoder(file, choice)?;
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
    use std::sync::atomic::AtomicUsize;

    const HASH: &str = "abcdef1234567890abcdef1234567890";

    struct Fixture {
        bytes: Vec<u8>,
        disconnected: AtomicBool,
        resolutions: AtomicUsize,
        renewed_hash: Option<&'static str>,
        renewed_status: u16,
        length_change: u64,
    }

    impl Fixture {
        fn new(bytes: Vec<u8>) -> Self {
            Self {
                bytes,
                disconnected: AtomicBool::new(false),
                resolutions: AtomicUsize::new(0),
                renewed_hash: Some(HASH),
                renewed_status: 206,
                length_change: 0,
            }
        }
    }

    impl UploadSource for Fixture {
        fn check_session(&self) -> CoreResult<()> {
            if self.disconnected.load(Ordering::Relaxed) {
                return Err(cortland_core::CoreError::AuthRequired("closed".into()));
            }
            Ok(())
        }

        fn validate(&self, id: &str) -> CoreResult<UploadMetadata> {
            if id != "i.test" {
                return Err(cortland_core::CoreError::Unavailable("Personal upload"));
            }
            Ok(UploadMetadata::default())
        }

        fn resolve(&self, id: &str, _: UploadMetadata) -> CoreResult<(Url, Recording)> {
            assert_eq!(id, "i.test");
            let generation = self.resolutions.fetch_add(1, Ordering::Relaxed);
            assert!(generation < 2);
            let mut recording = Recording::default();
            recording.asset_md5 = if generation == 0 {
                Some(HASH)
            } else {
                self.renewed_hash
            }
            .map(str::to_owned);
            Ok((
                Url::parse(&format!("https://store.blobstore.apple.com/{generation}")).unwrap(),
                recording,
            ))
        }

        fn range(&self, url: &Url, range: ByteRange) -> CoreResult<(Url, Response<ureq::Body>)> {
            assert!(!self.disconnected.load(Ordering::Relaxed));
            let renewed = url.path() == "/1";
            let status = if renewed {
                self.renewed_status
            } else if range.offset == 0 {
                206
            } else {
                403
            };
            let length = self.bytes.len() as u64;
            let end = range.end()?.min(length - 1);
            let total = if renewed {
                length + self.length_change
            } else {
                length
            };
            let bytes = self.bytes[range.offset as usize..=end as usize].to_vec();
            let response = Response::builder()
                .status(status)
                .header(
                    header::CONTENT_RANGE,
                    format!("bytes {}-{end}/{total}", range.offset),
                )
                .body(ureq::Body::builder().data(bytes))
                .unwrap();
            Ok((url.clone(), response))
        }
    }

    #[test]
    fn disconnect_blocks_buffered_upload_bytes_and_further_range_requests() {
        let source = Arc::new(Fixture::new(vec![42; BLOCK as usize + 4]));
        let mut file = CloudFile::open(source.clone(), "i.test", Arc::default()).unwrap();
        source.disconnected.store(true, Ordering::Relaxed);
        for position in [0, BLOCK] {
            file.seek(SeekFrom::Start(position)).unwrap();
            let mut bytes = [0; 4];
            assert!(file.read_exact(&mut bytes).is_err());
            assert_eq!(bytes, [0; 4]);
            assert_eq!(file.position, position);
        }
        assert_eq!(source.resolutions.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn unverified_and_cancelled_uploads_never_request_playback() {
        let source = Arc::new(Fixture::new(Vec::new()));
        assert!(CloudFile::open(source.clone(), "i.catalog", Arc::default()).is_err());
        assert!(
            CloudFile::open(source.clone(), "i.test", Arc::new(AtomicBool::new(true))).is_err()
        );
        assert_eq!(source.resolutions.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn explicit_probe_reads_embedded_tags_without_decoding_samples() {
        let source = Arc::new(Fixture::new(tagged_wave(&[1; 16000])));
        let recording = CloudFile::open(source.clone(), "i.test", Arc::default())
            .unwrap()
            .metadata_only()
            .unwrap();
        assert_eq!(recording.stream_duration(), Some(Duration::from_secs(2)));
        let tags = recording.stream_tags().unwrap();
        assert_eq!(tags.composer.as_deref(), Some("Composer"));
        assert_eq!(
            tags.lyrics.as_deref(),
            Some("[00:01.20]First\r\n[00:01.50]Second")
        );
        assert_eq!(source.resolutions.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn metadata_budget_stops_before_renewal_or_another_read() {
        let source = Arc::new(Fixture::new(vec![0; BLOCK as usize * 2]));
        let mut file = CloudFile::open(source.clone(), "i.test", Arc::default()).unwrap();
        file.remaining_blocks = Some(0);
        file.seek(SeekFrom::End(-1)).unwrap();
        assert!(file.read_exact(&mut [0]).is_err());
        assert_eq!(source.resolutions.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn original_file_ignores_catalog_settings_but_honors_exact_quality() {
        use cortland_core::{CoreError, PlaybackPreference::*, StereoQuality};
        for (choice, accepted) in [
            (
                RenditionChoice::Preferred {
                    atmos: true,
                    quality: StereoQuality::HiResLossless,
                },
                true,
            ),
            (RenditionChoice::Exact(Automatic), true),
            (RenditionChoice::Exact(Stereo), true),
            (RenditionChoice::Exact(Lossless), false),
            (RenditionChoice::Exact(HiResLossless), false),
            (RenditionChoice::Exact(DolbyAtmos), false),
        ] {
            let source = Arc::new(Fixture::new(tagged_wave(&[1; 800])));
            let file = CloudFile::open(source.clone(), "i.test", Arc::default()).unwrap();
            let recording = file.recording.clone();
            let result = upload_decoder(file, choice);
            if accepted {
                assert!(result.unwrap().read().unwrap().is_some());
            } else {
                assert!(matches!(
                    result,
                    Err(CoreError::Unavailable("Requested audio quality"))
                ));
            }
            assert!(recording.stream_tags().is_some());
            assert_eq!(source.resolutions.load(Ordering::Relaxed), 1);
        }
    }

    #[test]
    fn renewal_preserves_every_decoded_sample() {
        let samples = (0..BLOCK + 512).map(|i| i as i16).collect::<Vec<_>>();
        let source = Arc::new(Fixture::new(tagged_wave(&samples)));
        let file = CloudFile::open(source.clone(), "i.test", Arc::default()).unwrap();
        let mut decoder = upload_decoder(
            file,
            RenditionChoice::Exact(cortland_core::PlaybackPreference::Automatic),
        )
        .unwrap();
        let mut expected = samples.iter();
        while let Some(packet) = decoder.read().unwrap() {
            for sample in packet {
                assert_eq!(*sample, f32::from(*expected.next().unwrap()) / 32768.0);
            }
        }
        assert!(expected.next().is_none());
        assert_eq!(source.resolutions.load(Ordering::Relaxed), 2);
    }

    #[test]
    fn unsafe_or_repeated_renewal_fails_without_advancing_the_reader() {
        for (hash, status, change) in [
            (None, 206, 0),
            (Some("0123456789abcdef0123456789abcdef"), 206, 0),
            (Some(HASH), 206, 1),
            (Some(HASH), 403, 0),
        ] {
            let source = Arc::new(Fixture {
                renewed_hash: hash,
                renewed_status: status,
                length_change: change,
                ..Fixture::new(vec![42; BLOCK as usize + 4])
            });
            let mut file = CloudFile::open(source.clone(), "i.test", Arc::default()).unwrap();
            file.seek(SeekFrom::End(-2)).unwrap();
            let mut buf = [0; 2];
            assert!(file.read(&mut buf).is_err());
            assert_eq!(buf, [0; 2]);
            assert_eq!(file.stream_position().unwrap(), BLOCK + 2);
            file.rewind().unwrap();
            file.read_exact(&mut buf).unwrap();
            assert_eq!(buf, [42; 2]);
            assert_eq!(source.resolutions.load(Ordering::Relaxed), 2);
        }
    }

    fn first_upload(catalog: &cortland_apple::AppleCatalog) -> CoreResult<cortland_core::Track> {
        use cortland_core::CoreError;

        let mut cursor = None;
        let mut seen = std::collections::HashSet::new();
        loop {
            let page = catalog.library_uploads(cursor.as_deref(), None)?;
            if let Some(upload) = page
                .items
                .into_iter()
                .find(|item| item.track.duration > Duration::from_secs(4))
            {
                return Ok(upload.track);
            }
            let Some(next) = page.next else { break };
            if !seen.insert(next.clone()) {
                return Err(CoreError::LibraryChanged);
            }
            cursor = Some(next);
        }
        Err(CoreError::Unavailable(
            "A personal upload longer than four seconds",
        ))
    }

    #[cfg(profile_tokens)]
    fn saved_session() -> CoreResult<cortland_apple::MusicSession> {
        use cortland_core::TokenProvider;
        use cortland_native::ProfileTokens;
        use std::{env, path::PathBuf};

        let profile =
            PathBuf::from(env::var_os("CORTLAND_APPLE_PROFILE_DIR").expect("profile directory"));
        let saved = ProfileTokens::load(&profile)?;
        cortland_apple::MusicSession::authorize(
            saved.developer_or_web_token()?,
            saved.media_user_token()?.expect("missing subscriber token"),
        )
    }

    #[cfg(profile_tokens)]
    #[test]
    #[ignore = "requires CORTLAND_APPLE_PROFILE_DIR and a personal upload"]
    fn live_token_only_upload() -> CoreResult<()> {
        check_upload(saved_session()?)
    }

    #[cfg(profile_tokens)]
    #[test]
    #[ignore = "requires a saved session, a personal upload and a default output device"]
    fn live_device_saved_upload() -> CoreResult<()> {
        check_upload_device(saved_session()?)
    }

    #[test]
    #[ignore = "requires an injected session, a personal upload and a default output device"]
    fn live_device_injected_upload() -> CoreResult<()> {
        check_upload_device(cortland_apple::MusicSession::from_environment()?)
    }

    fn check_upload_device(session: cortland_apple::MusicSession) -> CoreResult<()> {
        use crate::native::{AudioRenderer, NativePlaybackEngine};
        use cortland_core::{PlaybackEngine, PlaybackState};
        use std::{thread, time::Instant};

        let track = first_upload(&session.catalog())?;
        let config = crate::streaming::StreamConfig::uploads(session.tokens());
        let cloud = config.cloud_library();
        let mut player = NativePlaybackEngine::stream(config)?;
        player.set_volume(0)?;
        let wait = |player: &mut NativePlaybackEngine, ready: fn(&PlaybackState) -> bool| {
            let deadline = Instant::now() + Duration::from_secs(45);
            loop {
                let state = player.refresh()?;
                assert_eq!(state.volume, 0);
                assert!(state.current_track_id.as_deref() == Some(track.id.as_str()));
                if ready(&state) {
                    return Ok::<_, cortland_core::CoreError>(state);
                }
                assert!(
                    !state.finished && Instant::now() < deadline,
                    "upload playback stalled or ended early"
                );
                thread::sleep(Duration::from_millis(25));
            }
        };
        player.play_at(&track.id, Duration::ZERO)?;
        let advancing = wait(&mut player, |state| {
            state.is_playing && state.position >= Duration::from_millis(300)
        })?;
        let format = player.source_format().expect("installed upload decoder");
        assert_eq!(format.renderer, AudioRenderer::SharedPcm);
        let rate = advancing.pcm_rate.expect("device rate");
        assert_eq!(rate.source_hz, format.sample_rate);
        assert!(rate.output_hz > 0);
        assert!(
            cloud
                .cached(&track.id)
                .is_some_and(|recording| recording.stream_tags().is_some())
        );
        eprintln!(
            "upload device: {} Hz -> {} Hz",
            rate.source_hz, rate.output_hz
        );
        player.pause()?;
        let paused = player.state();
        assert!(!paused.is_playing);
        thread::sleep(Duration::from_millis(200));
        assert_eq!(player.refresh()?.position, paused.position);
        let tail = track.duration - Duration::from_secs(2);
        player.seek(tail)?;
        let repositioned = wait(&mut player, |state| state.pcm_rate.is_some())?;
        assert!(!repositioned.is_playing);
        assert!(repositioned.position.abs_diff(tail) < Duration::from_millis(100));
        player.resume()?;
        let end = wait(&mut player, |state| state.finished)?;
        assert!(!end.is_playing && end.position.abs_diff(track.duration) < Duration::from_secs(1));
        player.stop()?;
        assert!(player.state().current_track_id.is_none());
        assert!(player.source_format().is_none());
        Ok(())
    }

    #[cfg(profile_tokens)]
    #[test]
    #[ignore = "requires a saved subscriber grant and live Apple Music access"]
    fn live_web_developer_upload() -> CoreResult<()> {
        use cortland_core::TokenProvider;
        let profile = std::env::var_os("CORTLAND_APPLE_PROFILE_DIR").expect("profile directory");
        let saved = cortland_native::ProfileTokens::load(std::path::Path::new(&profile))?;
        let user = saved.media_user_token()?.expect("missing subscriber token");
        check_upload(cortland_apple::MusicSession::with_web_developer_token(
            user,
        )?)
    }

    #[test]
    #[ignore = "requires an independently authorized Music User Token and a personal upload"]
    fn live_injected_upload() -> CoreResult<()> {
        check_upload(cortland_apple::MusicSession::from_environment()?)
    }

    // Only the rejection is synthetic. Both playback resolutions and
    // the byte ranges before and after expiry come from Apple.
    struct ExpireOnce {
        source: Arc<StreamSource>,
        expired: AtomicBool,
    }

    impl UploadSource for ExpireOnce {
        fn check_session(&self) -> CoreResult<()> {
            self.source.check_session()
        }

        fn validate(&self, id: &str) -> CoreResult<UploadMetadata> {
            self.source.validate(id)
        }

        fn resolve(&self, id: &str, tags: UploadMetadata) -> CoreResult<(Url, Recording)> {
            self.source.resolve(id, tags)
        }

        fn range(&self, url: &Url, range: ByteRange) -> CoreResult<(Url, Response<ureq::Body>)> {
            if range.offset > 0 && !self.expired.swap(true, Ordering::Relaxed) {
                return Err(cortland_core::CoreError::RequestRejected(403));
            }
            self.source.range(url, range)
        }
    }

    fn check_renewal(source: Arc<StreamSource>, id: &str) -> CoreResult<()> {
        let source = Arc::new(ExpireOnce {
            source,
            expired: AtomicBool::new(false),
        });
        let mut file = CloudFile::open(source.clone(), id, Arc::default())?;
        if file.length < BLOCK + 64 || file.recording.asset_md5.is_none() {
            eprintln!("renewal skipped for short or unidentified upload");
            return Ok(());
        }
        let prefix = file.bytes[..64].to_vec();
        file.seek(SeekFrom::End(-64)).unwrap();
        let mut buf = [0; 64];
        file.read_exact(&mut buf).unwrap();
        assert!(source.expired.load(Ordering::Relaxed));
        file.rewind().unwrap();
        file.read_exact(&mut buf).unwrap();
        assert!(prefix == buf);
        eprintln!("renewal: simulated rejection, live seek and prefix match");
        Ok(())
    }

    fn check_upload(session: cortland_apple::MusicSession) -> CoreResult<()> {
        use crate::streaming::{
            Packet, Selection, StreamConfig, StreamEvent, StreamStartMode, WorkerWake, open,
        };
        use cortland_core::{CatalogProvider, CoreError};

        let config = StreamConfig::uploads(session.tokens());
        let catalog = session
            .catalog()
            .with_upload_source(crate::upload_reader(None, Some(config.cloud_library())));
        let track = first_upload(&catalog)?;
        assert!(catalog.upload_revision(&track.id).is_none());
        let probe = config.probe_upload_metadata(&track.id, Arc::default())?;
        assert!(probe.stream_tags().is_some());
        assert!(probe.library_tags().is_some());
        let revision = catalog
            .upload_revision(&track.id)
            .expect("explicit metadata probe");
        config.probe_upload_metadata(&track.id, Arc::default())?;
        assert!(catalog.upload_revision(&track.id) == Some(revision.clone()));
        let mut previous = Some((probe, revision));
        check_renewal(config.source.clone(), &track.id)?;
        let duration = track.duration;
        let tail = duration - Duration::from_secs(2);
        let mut reference = Vec::new();
        for (mode, offset) in [
            (StreamStartMode::Next, Duration::ZERO),
            (StreamStartMode::Immediate(duration / 2), duration / 2),
            (StreamStartMode::Immediate(tail), tail),
            (StreamStartMode::Handoff(duration / 2), tail),
        ] {
            let handoff = matches!(mode, StreamStartMode::Handoff(_));
            let mut reader = open(
                &config,
                &track.id,
                Selection::test_stereo(),
                mode,
                None,
                WorkerWake::default(),
            )?;
            if handoff {
                // Output can advance while the replacement decoder opens.
                // Supply the actual position only once preparation finishes.
                let event = reader
                    .events
                    .recv_timeout(Duration::from_secs(45))
                    .expect("handoff preparation")?;
                let StreamEvent::Prepared(start) = event else {
                    panic!("upload started before handoff")
                };
                assert!(reader.packets.try_recv().is_err());
                start.send(offset).expect("waiting decoder");
            } else {
                reader.activate();
            }
            let event = reader
                .events
                .recv_timeout(Duration::from_secs(45))
                .expect("upload startup")?;
            let StreamEvent::Ready(ready) = event else {
                panic!("expected playback readiness")
            };
            assert_eq!(ready.start, offset);
            let recording = config
                .cloud_library()
                .cached(&track.id)
                .expect("resolved upload");
            let revision = catalog
                .upload_revision(&track.id)
                .expect("probe visible at readiness");
            if let Some((asset, marker)) = previous.replace((recording.clone(), revision.clone())) {
                assert_eq!(asset.same_asset(&recording), marker == revision);
            }
            assert!(recording.library_tags().is_some());
            let snapshot =
                cortland_native::cloud::ResolvedTags::resolve(None, None, Some(&recording));
            assert!(
                snapshot.stream.is_some(),
                "stream tags must be visible at readiness"
            );
            let tags = serde_json::to_value(&snapshot.tags).unwrap();
            for (key, value) in tags.as_object().unwrap() {
                assert_eq!(
                    snapshot.sources.contains_key(key.as_str()),
                    !value.is_null()
                );
            }
            let rate = ready.format.sample_rate;
            let samples_per_second = u64::from(rate) * u64::from(ready.format.channels);
            let mut count = 0_u64;
            loop {
                match reader
                    .packets
                    .recv_timeout(Duration::from_secs(45))
                    .expect("upload stalled")?
                {
                    Packet::Audio(pcm) => {
                        assert!(!pcm.is_empty() && pcm.iter().all(|sample| sample.is_finite()));
                        if handoff {
                            let start = count as usize;
                            assert!(
                                reference.get(start..start + pcm.len()) == Some(pcm.as_slice()),
                                "handoff samples differ from a direct seek"
                            );
                        } else if offset == tail {
                            // Bound the reference even for incorrect library durations.
                            assert!(count + pcm.len() as u64 <= 3 * samples_per_second);
                            reference.extend_from_slice(&pcm);
                        }
                        count += pcm.len() as u64;
                    }
                    Packet::End => break,
                    _ => panic!("unexpected upload packet"),
                }
            }
            if handoff {
                assert_eq!(count, reference.len() as u64);
                eprintln!("handoff matched direct seek through EOF");
            }
            assert!(count > 0 && samples_per_second > 0);
            let decoded = Duration::from_secs_f64(count as f64 / samples_per_second as f64);
            assert!(
                decoded.abs_diff(duration - offset) < Duration::from_secs(1),
                "unexpected decoded duration"
            );
            eprintln!("upload decoded to EOF at {rate} Hz");
        }

        // The upload decoder cannot render Atmos. Verify the worker sends
        // an explicit failure instead of Ready or any lower-quality samples.
        let mut rejected = open(
            &config,
            &track.id,
            config.exact(cortland_core::PlaybackPreference::DolbyAtmos),
            StreamStartMode::Immediate(Duration::ZERO),
            None,
            WorkerWake::default(),
        )?;
        rejected.activate();
        assert!(matches!(
            rejected.events.recv_timeout(Duration::from_secs(45)),
            Ok(Err(CoreError::Unavailable("Requested audio quality")))
        ));
        assert!(rejected.packets.try_recv().is_err());
        eprintln!("incompatible Atmos request rejected before audio");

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
            "playback: artwork={} composer={} year={} track={} disc={} bitrate={} sampleRate={} cloudId={} assetHash={}",
            recording.has_artwork,
            recording.composer_name.is_some(),
            recording.year.is_some(),
            recording.track_number.is_some(),
            recording.disc_number.is_some(),
            recording.bit_rate.is_some(),
            recording.sample_rate.is_some(),
            recording.cloud_id.is_some(),
            recording.asset_md5.is_some()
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

        // Keep the worker and caches alive after the session owner exits.
        drop(session);
        assert!(cloud.cached(&track.id).is_none());
        assert!(catalog.upload_revision(&track.id).is_none());
        assert!(matches!(
            config.probe_upload_metadata(&track.id, Arc::default()),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(matches!(
            catalog.fetch_lyrics(&track.id),
            Err(CoreError::AuthRequired(_))
        ));
        Ok(())
    }

    fn tagged_wave(samples: &[i16]) -> Vec<u8> {
        wave_with_lyrics(
            samples,
            b"USLT",
            b"\0eng\0[00:01.20]First\r\n[00:01.50]Second",
        )
    }

    fn wave_with_lyrics(samples: &[i16], kind: &[u8; 4], frame: &[u8]) -> Vec<u8> {
        // ID3v2.3 preceding mono 8 kHz PCM. Use syncsafe tag length bytes.
        let mut bytes = b"ID3\x03\0\0\0\0\0\0".to_vec();
        for (key, value) in [
            (kind, frame),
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
        let length = std::mem::size_of_val(samples) as u32;
        bytes.extend_from_slice(b"RIFF");
        bytes.extend_from_slice(&(36 + length).to_le_bytes());
        bytes.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        bytes.extend_from_slice(b"\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend(samples.iter().flat_map(|s| s.to_le_bytes()));
        bytes
    }

    #[test]
    fn synchronized_id3_syllables_survive_the_upload_decoder() {
        // ID3v2.3 Latin-1, milliseconds, lyrics, empty descriptor.
        let mut frame = b"\0eng\x02\x01\0".to_vec();
        for (ms, text) in [
            (125_u32, "Sing"),
            (350, "ing"),
            (500, " now"),
            (1100, "\r\nAgain"),
            (1700, ""),
        ] {
            frame.extend(text.as_bytes());
            frame.push(0);
            frame.extend(ms.to_be_bytes());
        }
        let source = Arc::new(Fixture::new(wave_with_lyrics(
            &vec![1; 16_000],
            b"SYLT",
            &frame,
        )));
        let file = CloudFile::open(source.clone(), "i.test", Arc::default()).unwrap();
        let recording = file.recording.clone();
        let mut decoder = upload_decoder(
            file,
            RenditionChoice::Exact(cortland_core::PlaybackPreference::Automatic),
        )
        .unwrap();
        let tags = recording.stream_tags().unwrap();
        let rows = cortland_apple::parse_upload_lyrics(
            tags.lyrics.as_deref().unwrap(),
            recording.stream_duration().unwrap(),
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].text, "Singing now");
        assert_eq!(rows[0].start, Duration::from_millis(125));
        assert_eq!(rows[0].spans.len(), 3);
        assert_eq!(&rows[0].text[rows[0].spans[1].range.clone()], "ing");
        assert_eq!(rows[0].spans[1].start, Duration::from_millis(350));
        assert_eq!(rows[0].spans[1].end, Duration::from_millis(500));
        assert_eq!(rows[1].text, "Again");
        assert_eq!(rows[1].start, Duration::from_millis(1100));
        assert_eq!(rows[1].spans[0].end, Duration::from_millis(1700));
        let mut count = 0;
        while let Some(samples) = decoder.read().unwrap() {
            count += samples.len();
        }
        assert_eq!(count, 16_000);
        assert_eq!(source.resolutions.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn one_probe_recovers_id3_lyrics_and_still_decodes_audio() {
        let bytes = tagged_wave(&vec![1; 16_000]);
        let stream = MediaSourceStream::new(Box::new(io::Cursor::new(bytes)), Default::default());
        let recording = Recording::default();
        let cached = recording.clone();
        assert!(cached.stream_tags().is_none());
        let probe = recording.probe_stream(stream).unwrap();
        let mut decoder = Decoder::from_probe(probe).unwrap();
        let mut count = 0;
        while let Some(samples) = decoder.read().unwrap() {
            count += samples.len();
        }
        assert_eq!(count, 16_000);
        let tags = cached.supplement(Default::default());
        assert_eq!(
            tags.lyrics.as_deref(),
            Some("[00:01.20]First\r\n[00:01.50]Second")
        );
        let duration = cached.stream_duration().unwrap();
        assert_eq!(duration, Duration::from_secs(2));
        let lines = cortland_apple::parse_upload_lyrics(tags.lyrics.as_deref().unwrap(), duration);
        assert_eq!(lines[0].start, Duration::from_millis(1200));
        assert_eq!(lines.len(), 2);
        assert_eq!(lines[0].end, Some(Duration::from_millis(1500)));
        assert_eq!(lines[1].end, Some(duration));
        assert_eq!(tags.composer.as_deref(), Some("Composer"));
        assert_eq!(tags.release_date.as_deref(), Some("2025"));
        assert_eq!(tags.copyright.as_deref(), Some("Rights"));
        let resolved = cortland_native::cloud::ResolvedTags::resolve(None, None, Some(&cached));
        let stream = resolved.stream.unwrap();
        assert_eq!(
            resolved.sources["lyrics"],
            cortland_native::cloud::TagSource::Stream
        );
        assert_eq!(resolved.tags.lyrics, stream.lyrics);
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
        let mut file = CloudFile::open(
            Arc::new(Fixture::new(vec![0, 0, 0, 0, 1, 2, 3, 4])),
            "i.test",
            Arc::default(),
        )
        .unwrap();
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
