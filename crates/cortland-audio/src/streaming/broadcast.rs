use super::{
    Packet, Ready, StreamEvent, StreamEventSender, StreamOutput, StreamReader, failure, stopped,
};
use crate::native::{StreamFormat, WorkerWake, decode::Decoder};
use cortland_core::{AudioQuality, CoreResult};
use m3u8_rs::{KeyMethod, MediaPlaylist, Playlist};
use std::{
    io::{self, BufRead, BufReader, Cursor, Read},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, SyncSender},
    },
    thread,
    time::Duration,
};
use symphonia::core::{
    io::{MediaSourceStream, MediaSourceStreamOptions, ReadOnlySource},
    probe::Hint,
};
use url::Url;

const PLAYLIST_LIMIT: u64 = 512 * 1024;
const SEGMENT_LIMIT: u64 = 4 * 1024 * 1024;

pub(crate) fn open_broadcast(url: &str, wake: WorkerWake) -> CoreResult<StreamReader> {
    let url = Url::parse(url).map_err(|_| failure("Invalid broadcast URL"))?;
    validate_url(&url)?;
    let (event_tx, events) = mpsc::sync_channel(1);
    let (packets_tx, packets) = mpsc::sync_channel(8);
    let cancelled = Arc::new(AtomicBool::new(false));
    let active = cancelled.clone();
    thread::Builder::new()
        .name("cortland-radio".into())
        .spawn(move || {
            let mut producer = BroadcastProducer {
                event: Some(StreamEventSender::new(event_tx, wake)),
                packets: packets_tx,
                cancelled: active,
                format: None,
                aac: rusty_aac::AacDecoder::new(),
            };
            match producer.play(&url) {
                Ok(()) => {
                    let _ = producer.packets.send(Ok(Packet::End));
                }
                Err(error) => {
                    if let Some(event) = producer.event.take() {
                        let _ = event.send(Err(error));
                    } else {
                        let _ = producer.packets.send(Err(error));
                    }
                }
            }
        })
        .map_err(|_| failure("Could not start the broadcast worker"))?;
    Ok(StreamReader {
        prefix: Vec::new(),
        prefix_end: false,
        activation: None,
        events,
        packets,
        cancelled,
        prepared: Arc::default(),
        track: Arc::default(),
    })
}

struct BroadcastProducer {
    event: Option<StreamEventSender>,
    packets: SyncSender<CoreResult<Packet>>,
    cancelled: Arc<AtomicBool>,
    format: Option<StreamFormat>,
    aac: rusty_aac::AacDecoder,
}

impl BroadcastProducer {
    fn play(&mut self, url: &Url) -> CoreResult<()> {
        static AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        static STREAM_AGENT: std::sync::OnceLock<ureq::Agent> = std::sync::OnceLock::new();
        let agent = AGENT.get_or_init(|| {
            ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_global(Some(Duration::from_secs(8)))
                .max_idle_connections(16)
                .max_idle_connections_per_host(8)
                .build()
                .into()
        });
        let stream_agent = STREAM_AGENT.get_or_init(|| {
            ureq::Agent::config_builder()
                .https_only(true)
                .max_redirects(0)
                .timeout_connect(Some(Duration::from_secs(8)))
                .timeout_recv_response(Some(Duration::from_secs(8)))
                .max_idle_connections(16)
                .max_idle_connections_per_host(8)
                .build()
                .into()
        });
        let (url, response) = request(stream_agent, url)?;
        let content_type = response
            .headers()
            .get("Content-Type")
            .and_then(|header| header.to_str().ok())
            .unwrap_or_default();
        let extension = match content_type.split(';').next().unwrap_or_default() {
            "audio/mpeg" => Some("mp3"),
            "audio/aac" | "audio/aacp" => Some("aac"),
            _ => None,
        };
        if let Some(extension) = extension {
            let body = BroadcastBody {
                reader: Mutex::new(response.into_body().into_reader()),
                cancelled: self.cancelled.clone(),
            };
            if extension == "aac" {
                return self.decode_adts(BufReader::new(body));
            }
            let source = ReadOnlySource::new(body);
            return self.decode_source(source, Hint::new().with_extension(extension));
        }
        // Reopen playlist requests with a bounded body deadline.
        drop(response);
        let (url, initial) = get(agent, &url, PLAYLIST_LIMIT)?;
        let (url, mut playlist) = match parse(&initial)? {
            Playlist::MediaPlaylist(media) => (url, media),
            Playlist::MasterPlaylist(master) => {
                let rendition = master
                    .variants
                    .iter()
                    .filter(|r| !r.is_i_frame)
                    .filter(|r| {
                        r.codecs.as_deref().is_none_or(|codec| {
                            matches!(
                                codec,
                                "mp4a.40.2" | "mp4a.40.5" | "mp4a.40.29" | "mp4a.40.34"
                            )
                        })
                    })
                    .max_by_key(|r| r.bandwidth)
                    .ok_or_else(|| failure("Broadcast has no supported AAC or MP3 rendition"))?;
                let rendition = url
                    .join(&rendition.uri)
                    .map_err(|_| failure("Invalid broadcast rendition"))?;
                media_playlist(agent, &rendition)?
            }
        };
        let mut next = playlist.media_sequence
            + if playlist.end_list {
                0
            } else {
                playlist.segments.len().saturating_sub(2) as u64
            };
        let mut empty_polls = 0;
        loop {
            self.check_active()?;
            let first = next.max(playlist.media_sequence);
            empty_polls = if first
                < playlist
                    .media_sequence
                    .saturating_add(playlist.segments.len() as u64)
            {
                0
            } else {
                empty_polls + 1
            };
            for (index, segment) in playlist
                .segments
                .iter()
                .enumerate()
                .skip((first - playlist.media_sequence) as usize)
            {
                self.check_active()?;
                if segment
                    .key
                    .as_ref()
                    .is_some_and(|key| key.method != KeyMethod::None)
                    || segment.map.is_some()
                    || segment.byte_range.is_some()
                {
                    return Err(failure("Unsupported broadcast segment format"));
                }
                let segment_url = url
                    .join(&segment.uri)
                    .map_err(|_| failure("Invalid broadcast segment"))?;
                let (_, bytes) = get(agent, &segment_url, SEGMENT_LIMIT)?;
                self.decode(bytes)?;
                next = playlist.media_sequence.saturating_add(index as u64 + 1);
            }
            if playlist.end_list {
                return Ok(());
            }
            if empty_polls >= 20 {
                return Err(failure("The broadcast stopped updating"));
            }
            for _ in 0..10 {
                self.check_active()?;
                thread::sleep(Duration::from_millis(100));
            }
            playlist = media_playlist(agent, &url)?.1;
        }
    }

    fn check_active(&self) -> CoreResult<()> {
        if self.cancelled.load(Ordering::Relaxed) {
            Err(stopped())
        } else {
            Ok(())
        }
    }

    fn decode(&mut self, bytes: Vec<u8>) -> CoreResult<()> {
        let mut cursor = Cursor::new(bytes);
        skip_id3(&mut cursor)?;
        if rusty_aac::is_adts(
            cursor
                .fill_buf()
                .map_err(|_| failure("Invalid broadcast segment"))?,
        ) {
            self.decode_adts(cursor)
        } else {
            cursor.set_position(0);
            self.decode_source(cursor, &Hint::new())
        }
    }

    fn decode_source(
        &mut self,
        source: impl symphonia::core::io::MediaSource + 'static,
        hint: &Hint,
    ) -> CoreResult<()> {
        let source = MediaSourceStream::new(Box::new(source), MediaSourceStreamOptions::default());
        let mut decoder = Decoder::from_source(source, hint)?;
        let mut format = decoder.format();
        format.duration = Duration::ZERO;
        format.quality = Some(AudioQuality::LossyStereo);
        self.publish_format(format)?;
        let chunk = format.sample_rate as usize * usize::from(format.channels) / 4;
        let mut pending = Vec::with_capacity(chunk);
        while let Some(samples) = decoder.read()? {
            self.check_active()?;
            pending.extend_from_slice(samples);
            if pending.len() >= chunk {
                self.send(std::mem::replace(&mut pending, Vec::with_capacity(chunk)))?;
            }
        }
        if !pending.is_empty() {
            self.send(pending)?;
        }
        Ok(())
    }

    fn decode_adts(&mut self, mut input: impl BufRead) -> CoreResult<()> {
        let mut frame = vec![0; 7];
        let mut pending = Vec::new();
        while !input
            .fill_buf()
            .map_err(|_| failure("Broadcast connection interrupted"))?
            .is_empty()
        {
            self.check_active()?;
            skip_id3(&mut input)?;
            frame.resize(7, 0);
            if let Err(error) = input.read_exact(&mut frame) {
                if error.kind() == io::ErrorKind::UnexpectedEof {
                    break;
                }
                return Err(failure("Broadcast connection interrupted"));
            }
            let mut scanned = 0;
            let header = loop {
                if let Ok(header) = rusty_aac::parse_adts(&frame) {
                    break header;
                }
                if scanned >= 32 * 1024 {
                    return Err(failure("Broadcast has no recognizable AAC frames"));
                }
                scanned += 1;
                frame.rotate_left(1);
                input
                    .read_exact(&mut frame[6..])
                    .map_err(|_| failure("Invalid broadcast AAC frame"))?;
            };
            frame.resize(header.frame_length, 0);
            input
                .read_exact(&mut frame[7..])
                .map_err(|_| failure("Incomplete broadcast AAC frame"))?;
            let audio = self
                .aac
                .decode(&frame, None)
                .map_err(|_| failure("Could not decode broadcast AAC"))?;
            if audio.samples.is_empty() {
                continue;
            }
            let format = StreamFormat {
                channels: audio.channels,
                sample_rate: audio.sample_rate,
                duration: Duration::ZERO,
                quality: Some(AudioQuality::LossyStereo),
            };
            self.publish_format(format)?;
            pending.extend_from_slice(&audio.samples);
            if pending.len() >= format.sample_rate as usize * usize::from(format.channels) / 4 {
                self.send(std::mem::take(&mut pending))?;
            }
        }
        if !pending.is_empty() {
            self.send(pending)?;
        }
        Ok(())
    }

    fn publish_format(&mut self, format: StreamFormat) -> CoreResult<()> {
        if let Some(initial) = self.format {
            if initial.sample_rate != format.sample_rate || initial.channels != format.channels {
                return Err(failure("The broadcast changed its audio format"));
            }
        } else {
            self.format = Some(format);
            if let Some(event) = self.event.take() {
                event.send(Ok(StreamEvent::Ready(Ready {
                    format,
                    start: Duration::ZERO,
                    output: StreamOutput::Pcm,
                    sound_check_gain: 1.0,
                })))?;
            }
        }
        Ok(())
    }

    fn send(&self, samples: Vec<f32>) -> CoreResult<()> {
        self.packets
            .send(Ok(Packet::Audio(samples)))
            .map_err(|_| stopped())
    }
}

fn skip_id3(reader: &mut impl BufRead) -> CoreResult<()> {
    while reader
        .fill_buf()
        .map_err(|_| failure("Could not read broadcast audio"))?
        .starts_with(b"ID3")
    {
        let mut tag = [0; 10];
        reader
            .read_exact(&mut tag)
            .map_err(|_| failure("Incomplete broadcast metadata"))?;
        let bytes = tag[6..]
            .iter()
            .fold(0u64, |length, byte| (length << 7) | u64::from(byte & 127));
        if bytes > PLAYLIST_LIMIT {
            return Err(failure("Broadcast metadata exceeds the size limit"));
        }
        let skip = bytes + if tag[5] & 0x10 != 0 { 10 } else { 0 };
        let read = io::copy(&mut reader.take(skip), &mut io::sink())
            .map_err(|_| failure("Could not read broadcast metadata"))?;
        if read != skip {
            return Err(failure("Incomplete broadcast metadata"));
        }
    }
    Ok(())
}

struct BroadcastBody {
    reader: Mutex<ureq::BodyReader<'static>>,
    cancelled: Arc<AtomicBool>,
}

impl Read for BroadcastBody {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        if self.cancelled.load(Ordering::Relaxed) {
            return Ok(0);
        }
        self.reader
            .get_mut()
            .map_err(|_| io::Error::other("Broadcast reader unavailable"))?
            .read(buffer)
    }
}

fn parse(bytes: &[u8]) -> CoreResult<Playlist> {
    m3u8_rs::parse_playlist_res(bytes).map_err(|_| failure("Invalid broadcast playlist"))
}

fn media_playlist(agent: &ureq::Agent, url: &Url) -> CoreResult<(Url, MediaPlaylist)> {
    let (url, body) = get(agent, url, PLAYLIST_LIMIT)?;
    match parse(&body)? {
        Playlist::MediaPlaylist(playlist) => Ok((url, playlist)),
        Playlist::MasterPlaylist(_) => Err(failure("Expected a broadcast media playlist")),
    }
}

fn validate_url(url: &Url) -> CoreResult<()> {
    if url.scheme() != "https"
        || !url
            .domain()
            .is_some_and(|host| host.contains('.') && !host.ends_with(".local"))
        || !url.username().is_empty()
        || url.password().is_some()
        || url.port_or_known_default() != Some(443)
    {
        return Err(failure("Invalid broadcast media host"));
    }
    Ok(())
}

fn get(agent: &ureq::Agent, url: &Url, limit: u64) -> CoreResult<(Url, Vec<u8>)> {
    let (url, response) = request(agent, url)?;
    let bytes = response
        .into_body()
        .into_with_config()
        .limit(limit)
        .read_to_vec()
        .map_err(|_| failure("Could not read broadcast media"))?;
    Ok((url, bytes))
}

fn request(agent: &ureq::Agent, url: &Url) -> CoreResult<(Url, ureq::http::Response<ureq::Body>)> {
    let mut current = url.clone();
    for _ in 0..5 {
        validate_url(&current)?;
        let response = agent
            .get(current.as_str())
            .call()
            .map_err(|_| failure("Could not fetch broadcast media"))?;
        if response.status().is_redirection() {
            current = response
                .headers()
                .get("Location")
                .and_then(|value| value.to_str().ok())
                .and_then(|location| current.join(location).ok())
                .ok_or_else(|| failure("Invalid broadcast redirect"))?;
            continue;
        }
        return Ok((current, response));
    }
    Err(failure("Too many broadcast redirects"))
}
