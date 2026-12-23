//! Streams clear ALAC through the production reader from a local HTTP server.
//! The scripted key and cipher stand in for the licensed runtime.

use super::*;
use std::{
    io::{BufRead, BufReader, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    ops::Range,
    sync::atomic::{AtomicU64, AtomicUsize},
    time::Instant,
};
use symphonia::core::{formats::FormatReader, io::MediaSourceStream};

const KEY: &str = "skd://itunes.apple.com/fixture";

struct Tokens;

impl TokenProvider for Tokens {
    fn developer_or_web_token(&self) -> CoreResult<String> {
        Ok("fixture".into())
    }

    fn media_user_token(&self) -> CoreResult<Option<String>> {
        Ok(Some("fixture".into()))
    }
}

#[derive(Default)]
struct FixtureKeys {
    latency_ms: AtomicU64,
    opened: AtomicUsize,
}

struct FixtureCatalog {
    keys: Arc<FixtureKeys>,
    license: Mutex<FixtureLicense>,
}

struct FixtureLicense {
    keys: Arc<FixtureKeys>,
    open: Option<(String, String)>,
}

impl FixtureCatalog {
    fn new(keys: Arc<FixtureKeys>) -> Self {
        let license = Mutex::new(FixtureLicense {
            keys: keys.clone(),
            open: None,
        });
        Self { keys, license }
    }
}

impl CatalogPlayback for FixtureCatalog {
    fn independent(&self) -> Arc<dyn CatalogPlayback> {
        Arc::new(Self::new(self.keys.clone()))
    }

    fn prewarm(&self, _: Box<dyn FnOnce(CoreError) + Send>) {}

    fn license(&self) -> &Mutex<dyn SampleLicense> {
        &self.license
    }
}

impl SampleLicense for FixtureLicense {
    fn rebind(&mut self, _: Arc<AtomicBool>) {}

    fn open_key(&mut self, _: &Arc<AtomicBool>, id: &str, key: &str) -> CoreResult<()> {
        let next = Some((id.to_owned(), key.to_owned()));
        if self.open != next {
            let latency = self.keys.latency_ms.load(Ordering::Relaxed);
            thread::sleep(Duration::from_millis(latency));
            self.keys.opened.fetch_add(1, Ordering::Relaxed);
            self.open = next;
        }
        Ok(())
    }

    fn decrypt_batch(&mut self, bytes: &mut [u8], regions: &[Range<usize>]) -> CoreResult<()> {
        assert!(self.open.is_some(), "sample decrypted without its key");
        for region in regions {
            cipher(&mut bytes[region.clone()]);
        }
        Ok(())
    }
}

// CBCS leaves a trailing partial block clear.
fn cipher(sample: &mut [u8]) {
    let whole = sample.len() & !15;
    sample[..whole].iter_mut().for_each(|byte| *byte ^= 0x5a);
}

pub(super) struct Asset {
    bytes: Vec<u8>,
    segments: Vec<(Range<usize>, f64)>,
    init: usize,
    pub(super) pcm: Vec<f32>,
}

fn atom(name: &[u8; 4], data: &[&[u8]]) -> Vec<u8> {
    let size: usize = data.iter().map(|part| part.len()).sum();
    let mut out = Vec::with_capacity(size + 8);
    out.extend((size as u32 + 8).to_be_bytes());
    out.extend(name);
    data.iter().for_each(|part| out.extend(*part));
    out
}

fn word(value: u32) -> [u8; 4] {
    value.to_be_bytes()
}

impl Asset {
    /// Repeat the packets of an ALAC file until the track has `segments`, and
    /// pad each one with unreferenced media bytes up to `size`.
    pub(super) fn new(m4a: Vec<u8>, segments: usize, packets: usize, size: usize) -> Self {
        Self::padded(m4a, segments, packets, size, 0)
    }

    /// Also pad every packet to `packet_size`, which the decoder ignores.
    fn padded(
        m4a: Vec<u8>,
        segments: usize,
        packets: usize,
        size: usize,
        packet_size: usize,
    ) -> Self {
        let source =
            MediaSourceStream::new(Box::new(std::io::Cursor::new(m4a)), Default::default());
        let mut reader =
            symphonia::default::formats::IsoMp4Reader::try_new(source, &Default::default())
                .unwrap();
        let params = reader.tracks()[0].codec_params.clone();
        let rate = params.time_base.unwrap().denom;
        let cookie = params.extra_data.clone().unwrap();
        let mut samples = Vec::new();
        while let Ok(packet) = reader.next_packet() {
            let mut data = packet.data.to_vec();
            data.resize(data.len().max(packet_size), 0);
            samples.push((data, packet.dur as u32));
        }
        // The final packet can hold fewer frames than its duration.
        if samples.len() > 1 {
            samples.pop();
        }

        let tkhd = atom(b"tkhd", &[&[0; 12], &word(1)]);
        let mdhd = atom(b"mdhd", &[&[0; 12], &word(rate)]);
        let hdlr = atom(b"hdlr", &[&[0; 8], b"soun"]);
        let schm = atom(b"schm", &[&[0; 4], b"cbcs"]);
        let tenc = atom(
            b"tenc",
            &[&[1, 0, 0, 0, 0, 0x10, 1, 0], &[0; 16], &[16], &[0; 16]],
        );
        let sinf = atom(
            b"sinf",
            &[&atom(b"frma", &[b"alac"]), &schm, &atom(b"schi", &[&tenc])],
        );
        let config = atom(b"alac", &[&[0; 4], &cookie[..24]]);
        let entry = atom(b"enca", &[&[0; 28], &config, &sinf]);
        let stsd = atom(b"stsd", &[&[0, 0, 0, 0, 0, 0, 0, 1], &entry]);
        let minf = atom(b"minf", &[&atom(b"stbl", &[&stsd])]);
        let mdia = atom(b"mdia", &[&mdhd, &hdlr, &minf]);
        let mut bytes = atom(b"moov", &[&atom(b"trak", &[&tkhd, &mdia])]);

        let init = bytes.len();
        let mut ranges = Vec::new();
        let mut pcm = Vec::new();
        let init_info = Init::parse(&bytes).unwrap();
        let mut decoder = PacketDecoder::new(&init_info, Duration::ZERO, false, || {
            unreachable!("ALAC has no headphone renderer")
        })
        .unwrap();
        let mut next = samples.iter().cycle();
        for _ in 0..segments {
            let chunk: Vec<_> = next.by_ref().take(packets).collect();
            let mut table = Vec::new();
            let mut media = Vec::new();
            let mut ticks = 0;
            for (packet, duration) in &chunk {
                decoder
                    .decode(packet, *duration, |_, samples| {
                        pcm.extend(samples);
                        Ok(())
                    })
                    .unwrap();
                table.extend(word(*duration));
                table.extend(word(packet.len() as u32));
                let first = media.len();
                media.extend(packet);
                cipher(&mut media[first..]);
                ticks += duration;
            }
            let tfhd = atom(b"tfhd", &[&[0, 2, 0, 0], &word(1)]);
            let moof = |offset: u32| {
                let count = word(chunk.len() as u32);
                let trun = atom(b"trun", &[&[0, 0, 3, 1], &count, &word(offset), &table]);
                atom(b"moof", &[&atom(b"traf", &[&tfhd, &trun])])
            };
            let moof = moof(moof(0).len() as u32 + 8);
            let padding = vec![0; size.saturating_sub(moof.len() + 8 + media.len())];
            let start = bytes.len();
            bytes.extend(moof);
            bytes.extend(atom(b"mdat", &[&media, &padding]));
            ranges.push((start..bytes.len(), f64::from(ticks) / f64::from(rate)));
        }
        Self {
            bytes,
            segments: ranges,
            init,
            pcm,
        }
    }

    fn small(segments: usize, size: usize) -> Self {
        let m4a = include_bytes!("../native/testdata/stereo.alac.m4a").to_vec();
        Self::new(m4a, segments, 4, size)
    }

    /// Segments whose audio spans all their bytes.
    fn spread(segments: usize, size: usize) -> Self {
        const PACKETS: usize = 40;
        let m4a = include_bytes!("../native/testdata/stereo.alac.m4a").to_vec();
        Self::padded(m4a, segments, PACKETS, size, size / PACKETS - 16)
    }

    fn playlist(&self, song: &str, signature: usize) -> String {
        let mut out = format!(
            "#EXTM3U\n#EXT-X-MAP:URI=\"/media/{song}?sig={signature}\",BYTERANGE=\"{}@0\"\n\
             #EXT-X-KEY:METHOD=SAMPLE-AES,URI=\"{KEY}\"\n",
            self.init
        );
        for (range, seconds) in &self.segments {
            out += &format!(
                "#EXTINF:{seconds},\n#EXT-X-BYTERANGE:{}@{}\n/media/{song}?sig={signature}\n",
                range.len(),
                range.start
            );
        }
        out
    }
}

/// One finished or abandoned response.
#[derive(Clone, Debug)]
pub(super) struct Served {
    pub(super) path: String,
    pub(super) offset: usize,
    pub(super) sent: usize,
    pub(super) complete: bool,
}

#[derive(Default)]
pub(super) struct Script {
    pub(super) latency_ms: AtomicU64,
    /// Bytes per second across all connections. Zero is unlimited.
    pub(super) bandwidth: AtomicU64,
    /// Send this many media bytes and then nothing.
    pub(super) stall_after: AtomicUsize,
    /// Drop the next media response after this many bytes.
    pub(super) cut_after: AtomicUsize,
    pub(super) signature: AtomicUsize,
    pub(super) held: AtomicUsize,
    served: Mutex<Vec<Served>>,
    link: Mutex<Option<Instant>>,
}

impl Script {
    pub(super) fn take_served(&self) -> Vec<Served> {
        std::mem::take(&mut self.served.lock().unwrap())
    }

    pub(super) fn segments(&self) -> Vec<Served> {
        let served = self.served.lock().unwrap();
        served
            .iter()
            .filter(|entry| entry.path.starts_with("/media/") && entry.offset > 0)
            .cloned()
            .collect()
    }

    fn send(&self, socket: &mut TcpStream, body: &[u8], media: bool) -> (usize, bool) {
        let mut sent = 0;
        let cut = if media {
            self.cut_after.swap(0, Ordering::Relaxed)
        } else {
            0
        };
        for block in body.chunks(16 * 1024) {
            if cut != 0 && sent >= cut {
                return (sent, false);
            }
            let stall = self.stall_after.load(Ordering::Relaxed);
            if media && stall != 0 && sent >= stall {
                // Hold the response open until the client gives up on it.
                socket
                    .set_read_timeout(Some(Duration::from_secs(20)))
                    .unwrap();
                let _ = socket.peek(&mut [0]);
                return (sent, false);
            }
            let bandwidth = self.bandwidth.load(Ordering::Relaxed);
            if bandwidth != 0 {
                let due = {
                    let mut link = self.link.lock().unwrap();
                    let now = Instant::now();
                    let cost = Duration::from_secs_f64(block.len() as f64 / bandwidth as f64);
                    let due = link.map_or(now, |due| due.max(now)) + cost;
                    *link = Some(due);
                    due
                };
                thread::sleep(due.saturating_duration_since(Instant::now()));
            }
            if socket.write_all(block).is_err() {
                return (sent, false);
            }
            sent += block.len();
        }
        (sent, true)
    }

    fn serve(&self, asset: &Asset, mut socket: TcpStream) {
        socket.set_nodelay(true).unwrap();
        let mut input = BufReader::new(socket.try_clone().unwrap());
        loop {
            let mut path = String::new();
            let mut range = None;
            loop {
                let mut line = String::new();
                if !input.read_line(&mut line).is_ok_and(|read| read > 0) {
                    return;
                }
                let line = line.trim().to_ascii_lowercase();
                if line.is_empty() {
                    break;
                }
                if path.is_empty() {
                    path = line.split(' ').nth(1).unwrap().to_owned();
                } else if let Some(value) = line.strip_prefix("range: bytes=") {
                    let (start, end) = value.split_once('-').unwrap();
                    range = Some(start.parse().unwrap()..end.parse::<usize>().unwrap() + 1);
                }
            }
            thread::sleep(Duration::from_millis(
                self.latency_ms.load(Ordering::Relaxed),
            ));
            let signature = self.signature.load(Ordering::Relaxed);
            let song = path
                .split(['/', '?', '.'])
                .rfind(|part| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit()))
                .unwrap_or_default();
            let (status, body): (_, std::borrow::Cow<'_, [u8]>) = if path.starts_with("/v1/") {
                let url = format!("https://fixture.apple.com/master/{song}.m3u8");
                (
                    "200 OK",
                    format!(
                        r#"{{"data":[{{"id":"{song}","attributes":{{"extendedAssetUrls":{{"enhancedHls":"{url}"}}}}}}]}}"#
                    )
                    .into_bytes()
                    .into(),
                )
            } else if path.starts_with("/master/") {
                (
                    "200 OK",
                    format!(
                        "#EXTM3U\n#EXT-X-STREAM-INF:BANDWIDTH=900000,CODECS=\"alac\",SAMPLE-RATE=44100\n\
                         /playlist/{song}.m3u8\n"
                    )
                    .into_bytes()
                    .into(),
                )
            } else if path.starts_with("/playlist/") {
                (
                    "200 OK",
                    asset.playlist(song, signature).into_bytes().into(),
                )
            } else if path.ends_with(&format!("sig={signature}")) {
                (
                    "206 Partial Content",
                    asset.bytes[range.clone().unwrap()].into(),
                )
            } else {
                ("403 Forbidden", Vec::new().into())
            };
            let offset = range.as_ref().map_or(0, |range| range.start);
            let mut head = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n", body.len());
            if let Some(range) = &range {
                head += &format!(
                    "Content-Range: bytes {}-{}/{}\r\n",
                    range.start,
                    range.end - 1,
                    asset.bytes.len()
                );
            }
            head += "\r\n";
            self.held.fetch_add(1, Ordering::Relaxed);
            let (sent, complete) = if socket.write_all(head.as_bytes()).is_ok() {
                self.send(
                    &mut socket,
                    &body,
                    path.starts_with("/media/") && offset > 0,
                )
            } else {
                (0, false)
            };
            self.held.fetch_sub(1, Ordering::Relaxed);
            self.served.lock().unwrap().push(Served {
                path: path.clone(),
                offset,
                sent,
                complete,
            });
            if !complete {
                return;
            }
        }
    }
}

pub(super) struct Fixture {
    pub(super) config: StreamConfig,
    pub(super) script: Arc<Script>,
    pub(super) asset: Arc<Asset>,
    keys: Arc<FixtureKeys>,
}

pub(super) fn lossless() -> Selection {
    Selection {
        rendition: RenditionChoice::Exact(PlaybackPreference::Lossless),
        system_spatial: false,
        custom_selected: false,
    }
}

impl Fixture {
    pub(super) fn new(asset: Asset) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr: SocketAddr = listener.local_addr().unwrap();
        let asset = Arc::new(asset);
        let script = Arc::<Script>::default();
        let (server_script, server_asset) = (script.clone(), asset.clone());
        thread::spawn(move || {
            for socket in listener.incoming() {
                let (script, asset) = (server_script.clone(), server_asset.clone());
                thread::spawn(move || script.serve(&asset, socket.unwrap()));
            }
        });
        let keys = Arc::<FixtureKeys>::default();
        let tokens: Arc<dyn TokenProvider> = Arc::new(Tokens);
        let catalog = Arc::new(FixtureCatalog::new(keys.clone()));
        let mut config =
            StreamConfig::with_tokens(tokens.clone(), Some("us".into()), false, Some(catalog));
        config.source = Arc::new(StreamSource::loopback(tokens, addr));
        Self {
            config,
            script,
            asset,
            keys,
        }
    }

    pub(super) fn set_key_latency(&self, latency_ms: u64) {
        self.keys.latency_ms.store(latency_ms, Ordering::Relaxed);
    }

    pub(super) fn open(
        &self,
        id: &str,
        mode: StreamStartMode,
        previous: Option<&StreamReader>,
    ) -> StreamReader {
        let mut reader = open(
            &self.config,
            id,
            lossless(),
            mode,
            previous,
            WorkerWake::default(),
        )
        .unwrap();
        reader.activate();
        reader
    }

    pub(super) fn play(&self, id: &str) -> StreamReader {
        self.open(id, StreamStartMode::Immediate(Duration::ZERO), None)
    }

    /// Replace a reader the way the output worker does for a seek.
    pub(super) fn seek(&self, id: &str, reader: StreamReader, seconds: f64) -> StreamReader {
        let mode = StreamStartMode::Immediate(Duration::from_secs_f64(seconds));
        let mut next = open(
            &self.config,
            id,
            lossless(),
            mode,
            Some(&reader),
            WorkerWake::default(),
        )
        .unwrap();
        drop(reader);
        next.activate();
        next
    }
}

pub(super) fn first_audio(reader: &mut StreamReader) -> Vec<f32> {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        reader.event().unwrap_or_else(|error| {
            // The channel closes once the reader is ready.
            assert!(error.to_string().contains("disconnected"), "{error}");
            None
        });
        if let Packet::Audio(samples) = reader.read().unwrap() {
            return samples;
        }
        assert!(Instant::now() < deadline, "no audio");
        thread::sleep(Duration::from_micros(100));
    }
}

pub(super) fn drain(reader: &mut StreamReader) -> CoreResult<Vec<f32>> {
    let mut pcm = Vec::new();
    loop {
        match reader.read()? {
            Packet::Audio(samples) => pcm.extend(samples),
            Packet::End => return Ok(pcm),
            _ => thread::sleep(Duration::from_micros(100)),
        }
    }
}

pub(super) fn wait_until(what: &str, mut ready: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(10);
    while !ready() {
        assert!(Instant::now() < deadline, "timed out: {what}");
        thread::sleep(Duration::from_millis(1));
    }
}

#[cfg(test)]
mod tests;
