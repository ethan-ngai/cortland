mod hevc;

use crate::{
    artwork::{FullscreenCover, HeroFraming, bake_fullscreen_motion},
    theme::ARTWORK_CORNER_FRACTION,
};
use cortland_core::{
    CatalogProvider,
    traits::{HD_ARTWORK_VIDEO_SIZE, UHD_ARTWORK_VIDEO_SIZE, artwork_video_dimensions_supported},
};
use cortland_platform::video::{self as platform_video, Codec, SampleTime, StreamConfig};
use futures_util::{
    FutureExt,
    future::{LocalBoxFuture, Shared},
};
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use hevc::{Hevc, HevcColor};
use image::{Frame, RgbaImage};
use mp4_demux::{
    boxes::{AvccBox, HvccBox, SampleEntry, UnknownBox},
    demux::{DemuxError, Fmp4FileDemuxer, Input},
};
use openh264::{
    OpenH264API,
    decoder::{DecodedYUV, Decoder, DecoderConfig, Flush},
    formats::YUVSource,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};
use yuv::{YuvPlanarImage, YuvRange, YuvStandardMatrix, yuv420_to_bgra};

const BUFFERED_FRAMES: usize = 2;
/// The fullscreen backdrop samples this many device pixels from each frame.
const BACKDROP_VIDEO_SIDE: f32 = 288.;
const MOTION_REVEAL_SPRING: Spring = Spring::new(Duration::from_millis(90));

#[derive(Clone)]
pub(crate) enum MotionArtworkShape {
    Rounded(Pixels),
    Squircle,
    Fullscreen {
        presented: Entity<Option<FullscreenCover>>,
        /// The visible cover's side, or zero when only the backdrop shows. The viewport
        /// itself spans the whole window.
        side: Pixels,
        portrait: bool,
    },
    Artist(Entity<Option<FullscreenCover>>, Arc<Mutex<HeroFraming>>),
}

pub(crate) struct MotionArtwork {
    frame: Option<Arc<RenderImage>>,
    playing: bool,
    shape: MotionArtworkShape,
    display: Arc<DisplayTarget>,
    _playback: Task<()>,
    _visibility: Subscription,
    _release: Subscription,
}

impl MotionArtwork {
    fn new(
        provider: Arc<dyn CatalogProvider>,
        url: String,
        shape: MotionArtworkShape,
        display: DisplayTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let display = Arc::new(display);
        let visible = Rc::new(Cell::new(window.is_visible()));
        let (resume, resumed) = async_channel::bounded(1);
        let visibility = window.observe_window_visibility({
            let visible = visible.clone();
            move |visibility, _, _| {
                visible.set(visibility.is_visible());
                if visible.get() {
                    let _ = resume.try_send(());
                }
            }
        });
        let squircle = matches!(shape, MotionArtworkShape::Squircle);
        let fullscreen = matches!(shape, MotionArtworkShape::Fullscreen { .. });
        let artist = match &shape {
            MotionArtworkShape::Artist(_, framing) => Some(framing.clone()),
            _ => None,
        };
        let display_size = if fullscreen {
            UHD_ARTWORK_VIDEO_SIZE
        } else {
            HD_ARTWORK_VIDEO_SIZE
        };
        let target = display.clone();
        let playback = cx.spawn_in(window, async move |this, cx| {
            wait_until_visible(&visible, &resumed).await;
            let (frames, incoming) = async_channel::bounded(BUFFERED_FRAMES);
            let (return_slot, slots) = async_channel::bounded(BUFFERED_FRAMES);
            for _ in 0..BUFFERED_FRAMES {
                return_slot.try_send(()).unwrap();
            }
            let frames = Frames {
                frames,
                slots,
                return_slot: return_slot.clone(),
            };
            cx.background_executor()
                .spawn(async { platform_video::prepare() })
                .detach();
            let (downloaded, downloads) = async_channel::bounded(2);
            let _download = cx.background_executor().spawn(async move {
                let mut notified = false;
                let preview = &mut |bytes: &[u8]| {
                    if !notified && !downloaded.is_closed() {
                        notified = true;
                        let _ = downloaded.try_send(MotionBytes::Preview(bytes.to_vec()));
                    }
                };
                if let Ok(bytes) =
                    provider.artwork_video_for_size(&url, display_size, Some(preview))
                {
                    let _ = downloaded.send(MotionBytes::Complete(bytes)).await;
                }
            });
            let _decode = cx.background_executor().spawn(async move {
                let Ok(bytes) = downloads.recv().await else {
                    return;
                };
                let mut video = MotionVideo { bytes, downloads };
                let mut images = FrameImages {
                    fullscreen,
                    artist,
                    ..FrameImages::default()
                };
                let mut prefer_system = true;
                let mut output = FrameOutput {
                    frames: &frames,
                    images: &mut images,
                    display: &target,
                    squircle,
                    skip: 0,
                    shown: 0,
                };
                while decode_with_fallback(&mut video, &mut output, &mut prefer_system)
                    .await
                    .is_some()
                {}
            });
            // The scheduler timer wakes playback directly at its deadline.
            let executor = cx.background_executor().scheduler_executor();
            let mut clock = FrameClock::new(Instant::now());
            loop {
                // Backpressure parks the decoder while preserving its current loop position.
                if wait_until_visible(&visible, &resumed).await {
                    clock = FrameClock::new(Instant::now());
                }
                let Ok((frame, duration)) = incoming.recv().await else {
                    break;
                };
                let _ = return_slot.try_send(());
                let wait = clock.next.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    frame_due(clock.next, || executor.timer(wait)).await;
                }
                if wait_until_visible(&visible, &resumed).await {
                    clock = FrameClock::new(Instant::now());
                }
                if this
                    .update_in(cx, |motion, window, cx| match frame {
                        ArtworkFrame::Fullscreen(frame) => {
                            if let MotionArtworkShape::Fullscreen { presented, .. }
                            | MotionArtworkShape::Artist(presented, _) = &motion.shape
                            {
                                presented.update(cx, |presented, cx| {
                                    *presented = Some(frame);
                                    cx.notify();
                                });
                            }
                        }
                        ArtworkFrame::Image(image) => {
                            if motion
                                .frame
                                .as_ref()
                                .is_some_and(|old| Arc::ptr_eq(old, &image))
                            {
                                return;
                            }
                            if let Some(old) = motion.frame.replace(image) {
                                cx.drop_image(old, Some(window));
                            }
                            motion.playing = true;
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    return;
                }
                clock.presented(duration, Instant::now());
            }
            let _ = this.update_in(cx, |motion, _, cx| {
                motion.playing = false;
                cx.notify();
            });
        });
        let release = cx.on_release_in(window, |motion, window, cx| {
            if let Some(frame) = motion.frame.take() {
                cx.drop_image(frame, Some(window));
            }
        });
        Self {
            frame: None,
            playing: false,
            shape,
            display,
            _playback: playback,
            _visibility: visibility,
            _release: release,
        }
    }

    pub(crate) fn in_viewport(
        id: ElementId,
        provider: Arc<dyn CatalogProvider>,
        url: String,
        shape: MotionArtworkShape,
        minimum_visible_fraction: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let key = (id, SharedString::from(url.clone()));
        let state = window.use_keyed_state(key, cx, |_, _| None::<Entity<Self>>);
        let motion = state.read(cx).clone();
        let running = motion.is_some();
        let visibility = canvas(
            move |bounds, window, cx| {
                let visible = bounds.intersect(&window.content_mask().bounds);
                let scale = window.scale_factor();
                let (display, portrait) = match &shape {
                    MotionArtworkShape::Fullscreen { side, portrait, .. } => {
                        let side = (*side).max(px(BACKDROP_VIDEO_SIDE / scale));
                        (size(side, side), *portrait)
                    }
                    _ => (bounds.size, false),
                };
                if let Some(motion) = state.read(cx) {
                    motion.read(cx).display.set(display, scale, portrait);
                }
                let play = visible.size.width > Pixels::ZERO
                    && visible.size.height > Pixels::ZERO
                    && visible.size.width >= bounds.size.width * minimum_visible_fraction
                    && visible.size.height >= bounds.size.height * minimum_visible_fraction;
                if play != running {
                    let (state, provider, url) = (state.clone(), provider.clone(), url.clone());
                    let shape = shape.clone();
                    window.defer(cx, move |window, cx| {
                        state.update(cx, |motion, cx| {
                            if !play
                                && let MotionArtworkShape::Fullscreen { presented, .. }
                                | MotionArtworkShape::Artist(presented, _) = &shape
                            {
                                presented.update(cx, |presented, cx| {
                                    *presented = None;
                                    cx.notify();
                                });
                            }
                            let next = play.then(|| {
                                let target = DisplayTarget::default();
                                target.set(display, scale, portrait);
                                cx.new(|cx| Self::new(provider, url, shape, target, window, cx))
                            });
                            *motion = next;
                            cx.notify();
                        });
                    });
                }
            },
            |_, (), _, _| {},
        )
        .absolute()
        .inset_0();
        div()
            .absolute()
            .inset_0()
            .child(visibility)
            .children(motion)
    }
}

/// How the artwork is shown. Layout updates it while frames decode.
#[derive(Default)]
struct DisplayTarget {
    /// Width and height in device pixels.
    size: AtomicU64,
    portrait: AtomicBool,
}

impl DisplayTarget {
    fn set(&self, size: Size<Pixels>, scale: f32, portrait: bool) {
        let pixels = |side: Pixels| (f32::from(side) * scale).round().max(0.) as u64;
        self.size.store(
            pixels(size.width) << 32 | pixels(size.height),
            Ordering::Relaxed,
        );
        self.portrait.store(portrait, Ordering::Relaxed);
    }

    /// The smallest frame that covers the artwork without enlarging the video.
    fn fit(&self, (width, height): (u32, u32)) -> (u32, u32) {
        let packed = self.size.load(Ordering::Relaxed);
        let (display_width, display_height) = (packed >> 32, packed & u64::from(u32::MAX));
        let scale = (display_width as f64 / f64::from(width))
            .max(display_height as f64 / f64::from(height));
        if packed == 0 || scale >= 1. {
            return (width, height);
        }
        [width, height]
            .map(|side| ((f64::from(side) * scale).round() as u32).max(1))
            .into()
    }
}

/// Paces one video. Videos with the same frame rate change on the same instants, so
/// several visible at once share each window redraw.
struct FrameClock {
    next: Instant,
    aligned: bool,
}

impl FrameClock {
    fn new(now: Instant) -> Self {
        Self {
            next: now,
            aligned: false,
        }
    }

    fn presented(&mut self, duration: Duration, now: Instant) {
        self.next += duration;
        if self.next <= now {
            // Behind schedule. Show the next frame as soon as it arrives.
            *self = Self::new(now);
        } else if !self.aligned {
            static EPOCH: LazyLock<Instant> = LazyLock::new(Instant::now);
            let elapsed = self.next.saturating_duration_since(*EPOCH).as_nanos();
            let frames = elapsed.div_ceil(duration.as_nanos().max(1));
            self.next = *EPOCH + Duration::from_nanos((frames * duration.as_nanos()) as u64);
            self.aligned = true;
        }
    }
}

type Tick = Shared<LocalBoxFuture<'static, ()>>;

/// Wait on one timer per deadline, so videos due together wake and redraw together.
fn frame_due<T: Future<Output = ()> + 'static>(
    deadline: Instant,
    timer: impl FnOnce() -> T,
) -> Tick {
    thread_local! {
        static PENDING: RefCell<Vec<(Instant, Tick)>> = const { RefCell::new(Vec::new()) };
    }
    PENDING.with_borrow_mut(|pending| {
        if let Some((_, tick)) = pending.iter().find(|(due, _)| *due == deadline) {
            return tick.clone();
        }
        let now = Instant::now();
        pending.retain(|(due, _)| *due > now);
        let tick = timer().boxed_local().shared();
        pending.push((deadline, tick.clone()));
        tick
    })
}

async fn wait_until_visible(visible: &Cell<bool>, resumed: &async_channel::Receiver<()>) -> bool {
    let paused = !visible.get();
    while !visible.get() && resumed.recv().await.is_ok() {}
    paused
}

impl Render for MotionArtwork {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let opacity = spring(
            "motion-artwork",
            f32::from(self.playing),
            MOTION_REVEAL_SPRING,
            window,
            cx,
        )
        .clamp(0., 1.);
        div()
            .size_full()
            .opacity(opacity)
            .children(self.frame.iter().map(|frame| {
                match &self.shape {
                    MotionArtworkShape::Rounded(radius) => img(frame.clone())
                        .size_full()
                        .rounded(*radius)
                        .object_fit(ObjectFit::Cover)
                        .into_any_element(),
                    MotionArtworkShape::Fullscreen { .. } | MotionArtworkShape::Artist(..) => {
                        unreachable!("fullscreen paints its paired frame")
                    }
                    MotionArtworkShape::Squircle => {
                        let frame = frame.clone();
                        canvas(
                            |_, _, _| (),
                            move |bounds, (), window, _| {
                                let radius = bounds.size.width.min(bounds.size.height)
                                    * ARTWORK_CORNER_FRACTION;
                                let image_bounds =
                                    ObjectFit::Cover.get_bounds(bounds, frame.size(0));
                                let _ = window.paint_image(
                                    bounds,
                                    image_bounds,
                                    Corners::all(radius),
                                    frame,
                                    0,
                                    false,
                                );
                            },
                        )
                        .size_full()
                        .into_any_element()
                    }
                }
            }))
    }
}

enum ArtworkFrame {
    Image(Arc<RenderImage>),
    Fullscreen(FullscreenCover),
}

struct Frames {
    frames: async_channel::Sender<(ArtworkFrame, Duration)>,
    slots: async_channel::Receiver<()>,
    return_slot: async_channel::Sender<()>,
}

enum MotionBytes {
    Preview(Vec<u8>),
    Complete(Arc<Vec<u8>>),
}

struct MotionVideo {
    bytes: MotionBytes,
    downloads: async_channel::Receiver<MotionBytes>,
}

impl MotionVideo {
    fn bytes(&self) -> &[u8] {
        match &self.bytes {
            MotionBytes::Preview(bytes) => bytes,
            MotionBytes::Complete(bytes) => bytes,
        }
    }

    async fn complete(&mut self) -> Option<()> {
        if matches!(self.bytes, MotionBytes::Preview(_)) {
            let complete = self.downloads.recv().await.ok()?;
            if !matches!(complete, MotionBytes::Complete(_)) {
                return None;
            }
            self.bytes = complete;
        }
        Some(())
    }

    async fn input(&mut self, position: u64, size: Option<usize>) -> Option<&[u8]> {
        let start = usize::try_from(position).ok()?;
        if let MotionBytes::Preview(bytes) = &self.bytes
            && size.is_none_or(|size| start.saturating_add(size) > bytes.len())
        {
            // A prefix ending at a fragment boundary is not the end of the file.
            self.complete().await?;
        }
        let rest = self.bytes().get(start..)?;
        Some(&rest[..size.unwrap_or(rest.len()).min(rest.len())])
    }

    async fn sample(&mut self, position: u64, size: usize) -> Option<&[u8]> {
        let data = self.input(position, Some(size)).await?;
        (data.len() == size).then_some(data)
    }
}

#[derive(Default)]
struct FrameImages {
    pixels: Vec<u8>,
    previous: Option<Arc<RenderImage>>,
    fullscreen: bool,
    portrait: bool,
    artist: Option<Arc<Mutex<HeroFraming>>>,
}

impl FrameImages {
    fn frame(&mut self, width: u32, height: u32) -> Option<ArtworkFrame> {
        // Reuse the image ID so a repeated frame keeps its atlas entry.
        if !self.fullscreen
            && self.artist.is_none()
            && let Some(previous) = &self.previous
            && previous.size(0) == size(width.into(), height.into())
            && previous.as_bytes(0) == Some(self.pixels.as_slice())
        {
            return Some(ArtworkFrame::Image(previous.clone()));
        }
        let image = RgbaImage::from_raw(width, height, std::mem::take(&mut self.pixels))?;
        if let Some(framing) = &self.artist {
            let framing = *framing.lock().unwrap();
            return Some(ArtworkFrame::Fullscreen(framing.bake(image)));
        }
        if self.fullscreen {
            return Some(ArtworkFrame::Fullscreen(bake_fullscreen_motion(
                image,
                self.portrait,
            )));
        }
        let frame = Arc::new(RenderImage::new([Frame::new(image)]));
        self.previous = Some(frame.clone());
        Some(ArtworkFrame::Image(frame))
    }
}

enum MotionDecoder {
    Avc {
        decoder: Decoder,
        length_size: usize,
        /// Parameter sets to prepend to the next packet.
        headers: Vec<u8>,
    },
    Hevc(Box<Hevc>),
    System(Box<dyn platform_video::Decoder>),
}

impl MotionDecoder {
    fn avc(
        config: &AvccBox,
        fullscreen: bool,
        timescale: u32,
        prefer_system: &mut bool,
    ) -> Option<Self> {
        let parameter_sets: Vec<_> = config
            .sps_list
            .iter()
            .chain(&config.pps_list)
            .map(Vec::as_slice)
            .collect();
        let nal_length = config.length_size_minus_one.get() + 1;
        if let Some(decoder) = Self::system(
            Codec::Avc,
            &parameter_sets,
            nal_length,
            fullscreen,
            timescale,
            prefer_system,
        ) {
            return Some(decoder);
        }
        let mut headers = Vec::new();
        for nal in parameter_sets {
            headers.extend_from_slice(&[0, 0, 0, 1]);
            headers.extend_from_slice(nal);
        }
        let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
        Some(Self::Avc {
            decoder: Decoder::with_api_config(OpenH264API::from_source(), config).ok()?,
            length_size: nal_length.into(),
            headers,
        })
    }

    fn hevc(
        hvcc: &HvccBox,
        boxes: &[UnknownBox],
        fullscreen: bool,
        timescale: u32,
        prefer_system: &mut bool,
    ) -> Option<Self> {
        let parameter_sets: Vec<_> = hvcc
            .nalu_arrays
            .iter()
            .filter(|array| matches!(array.nal_unit_type.get(), 32..=34))
            .flat_map(|array| array.nalus.iter().map(Vec::as_slice))
            .collect();
        Self::system(
            Codec::Hevc,
            &parameter_sets,
            hvcc.length_size_minus_one.get() + 1,
            fullscreen,
            timescale,
            prefer_system,
        )
        .or_else(|| Hevc::new(hvcc, boxes, fullscreen).map(|decoder| Self::Hevc(Box::new(decoder))))
    }

    fn system(
        codec: Codec,
        parameter_sets: &[&[u8]],
        nal_length: u8,
        fullscreen: bool,
        timescale: u32,
        prefer_system: &mut bool,
    ) -> Option<Self> {
        if !*prefer_system {
            return None;
        }
        let max_dimensions = if fullscreen {
            UHD_ARTWORK_VIDEO_SIZE
        } else {
            HD_ARTWORK_VIDEO_SIZE
        };
        let decoder = i32::try_from(timescale).ok().and_then(|timescale| {
            platform_video::system_decoder(StreamConfig {
                codec,
                parameter_sets,
                nal_length,
                max_dimensions,
                timescale,
            })
        });
        *prefer_system = decoder.is_some();
        decoder.map(Self::System)
    }
}

async fn decode_with_fallback(
    video: &mut MotionVideo,
    output: &mut FrameOutput<'_>,
    prefer_system: &mut bool,
) -> Option<()> {
    output.shown = 0;
    output.skip = 0;
    let mut used_system = false;
    let result = decode_loop(video, output, prefer_system, &mut used_system).await;
    if result.is_some() || !used_system || output.frames.frames.is_closed() {
        return result;
    }
    // Restart from a keyframe in the same bytes. Skip frames already queued.
    *prefer_system = false;
    output.skip = output.shown;
    decode_loop(video, output, prefer_system, &mut used_system).await
}

async fn decode_loop(
    video: &mut MotionVideo,
    output: &mut FrameOutput<'_>,
    prefer_system: &mut bool,
    used_system: &mut bool,
) -> Option<()> {
    let mut demux = Fmp4FileDemuxer::new();
    let mut decoder = None;
    let mut packet = Vec::new();
    let mut duration = Duration::from_millis(33);
    let mut decoded = false;

    loop {
        let sample = match demux.next_sample() {
            Ok(Some(sample)) => sample,
            Ok(None) => break,
            Err(DemuxError::InputRequired(input)) => {
                let data = video.input(input.position, input.size).await?;
                demux.handle_input(Input {
                    position: input.position,
                    data,
                });
                continue;
            }
            Err(_) => return None,
        };
        let data = video.sample(sample.data_offset, sample.data_size).await?;
        if let Some(entry) = sample.sample_entry {
            if matches!(decoder, Some(MotionDecoder::System(_))) {
                // Restart in software if a mid-stream format change invalidates this session.
                return None;
            }
            decoder = Some(match entry {
                SampleEntry::Avc1(avc) => MotionDecoder::avc(
                    &avc.avcc_box,
                    output.images.fullscreen,
                    sample.track.timescale.get(),
                    prefer_system,
                )?,
                SampleEntry::Hvc1(hevc) => MotionDecoder::hevc(
                    &hevc.hvcc_box,
                    &hevc.unknown_boxes,
                    output.images.fullscreen,
                    sample.track.timescale.get(),
                    prefer_system,
                )?,
                SampleEntry::Hev1(hevc) => MotionDecoder::hevc(
                    &hevc.hvcc_box,
                    &hevc.unknown_boxes,
                    output.images.fullscreen,
                    sample.track.timescale.get(),
                    prefer_system,
                )?,
                _ => return None,
            });
            *used_system = matches!(decoder, Some(MotionDecoder::System(_)));
        }
        duration = Duration::from_secs_f64(
            f64::from(sample.duration) / f64::from(sample.track.timescale.get()),
        )
        .clamp(Duration::from_millis(16), Duration::from_millis(100));
        match decoder.as_mut()? {
            MotionDecoder::Avc {
                decoder,
                length_size,
                headers,
            } => {
                packet.clear();
                packet.append(headers);
                append_annex_b(data, *length_size, &mut packet)?;
                if let Some(frame) = decoder.decode(&packet).ok()? {
                    output.avc(&frame, duration).await?;
                    decoded = true;
                }
            }
            MotionDecoder::Hevc(hevc) => {
                hevc.decode(data)?;
                while let Some(frame) = hevc.decoder.next_output() {
                    output.hevc(hevc.color, &frame, duration).await?;
                    decoded = true;
                }
            }
            MotionDecoder::System(system) => {
                let decode = i64::try_from(sample.timestamp).ok()?;
                let presentation =
                    decode.checked_add(sample.composition_time_offset.unwrap_or(0))?;
                system
                    .submit(
                        data,
                        SampleTime {
                            decode,
                            presentation,
                            duration: sample.duration,
                        },
                    )
                    .ok()?;
                decoded |= output.system(system.as_mut()).await?;
            }
        }
    }
    match decoder? {
        MotionDecoder::Avc { mut decoder, .. } => {
            for frame in decoder.flush_remaining().ok()? {
                output.avc(&frame, duration).await?;
                decoded = true;
            }
        }
        MotionDecoder::Hevc(mut hevc) => {
            while let Some(frame) = hevc.decoder.flush() {
                output.hevc(hevc.color, &frame, duration).await?;
                decoded = true;
            }
            if hevc.decoder.next_error().is_some() {
                return None;
            }
        }
        MotionDecoder::System(mut system) => {
            system.finish().ok()?;
            decoded |= output.system(system.as_mut()).await?;
        }
    }
    decoded.then_some(())
}

fn take_nal(data: &[u8], length_size: usize) -> Option<(&[u8], &[u8])> {
    let (length, rest) = data.split_at_checked(length_size)?;
    let length = length
        .iter()
        .fold(0usize, |size, &byte| (size << 8) | usize::from(byte));
    rest.split_at_checked(length)
}

fn append_annex_b(mut data: &[u8], length_size: usize, packet: &mut Vec<u8>) -> Option<()> {
    while !data.is_empty() {
        let (nal, next) = take_nal(data, length_size)?;
        packet.extend_from_slice(&[0, 0, 0, 1]);
        packet.extend_from_slice(nal);
        data = next;
    }
    Some(())
}

struct FrameOutput<'a> {
    frames: &'a Frames,
    images: &'a mut FrameImages,
    display: &'a DisplayTarget,
    squircle: bool,
    skip: usize,
    shown: usize,
}

impl FrameOutput<'_> {
    async fn avc(&mut self, frame: &DecodedYUV<'_>, duration: Duration) -> Option<()> {
        let (width, height) = frame.dimensions();
        let size = (width as u32, height as u32);
        self.send(size, size, duration, |pixels| write_bgra(frame, pixels))
            .await
    }

    async fn hevc(
        &mut self,
        color: HevcColor,
        frame: &rust_h265::Frame,
        duration: Duration,
    ) -> Option<()> {
        if frame.chroma_format_idc != 1 {
            return None;
        }
        let size = (frame.width, frame.height);
        self.send(size, size, duration, |pixels| {
            color.write_bgra(frame, pixels)
        })
        .await
    }

    async fn system(&mut self, decoder: &mut dyn platform_video::Decoder) -> Option<bool> {
        let mut decoded = false;
        while let Some(frame) = decoder.next_frame().ok()? {
            let dimensions = frame.dimensions();
            let duration = frame
                .duration()
                .clamp(Duration::from_millis(16), Duration::from_millis(100));
            let target = if self.images.artist.is_some() {
                // The hero crops each frame to its own framing before it scales.
                dimensions
            } else {
                self.display.fit(dimensions)
            };
            self.send(dimensions, target, duration, move |pixels| {
                frame.write_bgra(target, pixels)
            })
            .await?;
            decoded = true;
        }
        Some(decoded)
    }

    async fn send<E>(
        &mut self,
        source: (u32, u32),
        (width, height): (u32, u32),
        duration: Duration,
        write: impl FnOnce(&mut [u8]) -> Result<(), E>,
    ) -> Option<()> {
        let limit = if self.images.fullscreen {
            UHD_ARTWORK_VIDEO_SIZE
        } else {
            HD_ARTWORK_VIDEO_SIZE
        };
        if !artwork_video_dimensions_supported(source, limit)
            || (self.squircle && source.0 != source.1)
        {
            return None;
        }
        if self.skip > 0 {
            self.skip -= 1;
            return Some(());
        }
        // Wait before converting so a full queue does not retain another BGRA frame.
        self.frames.slots.recv().await.ok()?;
        let len = width as usize * height as usize * 4;
        if self.images.pixels.len() != len {
            // Zeroed pages come from the allocator, so nothing writes the frame twice.
            self.images.pixels = vec![0; len];
        }
        self.images.portrait = self.display.portrait.load(Ordering::Relaxed);
        let frame = write(&mut self.images.pixels)
            .ok()
            .and_then(|()| self.images.frame(width, height));
        let sent =
            frame.is_some_and(|frame| self.frames.frames.try_send((frame, duration)).is_ok());
        if sent {
            self.shown += 1;
            Some(())
        } else {
            let _ = self.frames.return_slot.try_send(());
            None
        }
    }
}

fn write_bgra(frame: &DecodedYUV<'_>, target: &mut [u8]) -> Result<(), yuv::YuvError> {
    let (width, height) = frame.dimensions();
    let (y_stride, u_stride, v_stride) = frame.strides();
    let planar = YuvPlanarImage {
        y_plane: frame.y(),
        y_stride: y_stride as u32,
        u_plane: frame.u(),
        u_stride: u_stride as u32,
        v_plane: frame.v(),
        v_stride: v_stride as u32,
        width: width as u32,
        height: height as u32,
    };
    yuv420_to_bgra(
        &planar,
        target,
        planar.width * 4,
        YuvRange::Limited,
        YuvStandardMatrix::Bt601,
    )?;

    // The SIMD converter clips luma footroom to black before applying chroma.
    // Preserve OpenH264's extrapolation for those pixels.
    for (row, pixels) in target.chunks_exact_mut(width * 4).enumerate() {
        let luma = &planar.y_plane[row * y_stride..][..width];
        if !luma.iter().any(|&value| value < 16) {
            continue;
        }
        let u = &planar.u_plane[row / 2 * u_stride..];
        let v = &planar.v_plane[row / 2 * v_stride..];
        for (column, &luma) in luma.iter().enumerate().filter(|&(_, &value)| value < 16) {
            const Y: f32 = 255.0 / 219.0;
            const CHROMA: f32 = 255.0 / 224.0;
            let y = Y * (f32::from(luma) - 16.0);
            let u = f32::from(u[column / 2]) - 128.0;
            let v = f32::from(v[column / 2]) - 128.0;
            let [blue, green, red] = [
                (CHROMA * 1.772).mul_add(u, y),
                (-CHROMA * 1.402 * 0.299 / 0.587)
                    .mul_add(v, (-CHROMA * 1.772 * 0.114 / 0.587).mul_add(u, y)),
                (CHROMA * 1.402).mul_add(v, y),
            ]
            .map(|value| value.clamp(0.0, 255.0) as u8);
            pixels[column * 4..][..4].copy_from_slice(&[blue, green, red, 255]);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{
        ArtworkFrame, Decoder, DisplayTarget, FrameClock, FrameImages, MotionBytes, MotionVideo,
        YUVSource, frame_due, wait_until_visible, write_bgra,
    };
    use std::{
        cell::Cell,
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Waker},
        time::{Duration, Instant},
    };

    #[test]
    fn frames_cover_the_display_without_enlarging_the_video() {
        let display = DisplayTarget::default();
        assert_eq!(display.fit((1080, 1080)), (1080, 1080));
        for (points, video, frame) in [
            ((232., 232.), (1080, 1080), (464, 464)),
            ((240., 320.), (1080, 1920), (480, 853)),
            ((240., 320.), (1440, 1080), (853, 640)),
            ((600., 600.), (1080, 1080), (1080, 1080)),
            ((0., 0.), (1080, 1080), (1080, 1080)),
        ] {
            let [width, height] = [points.0, points.1].map(gpui_kit::px);
            display.set(gpui_kit::size(width, height), 2., false);
            assert_eq!(display.fit(video), frame);
        }
    }

    #[test]
    fn videos_at_one_frame_rate_change_together_after_their_first_frame() {
        let duration = Duration::from_nanos(33_366_667);
        let start = Instant::now();
        let deadline = |offset: u64| {
            let now = start + Duration::from_millis(offset);
            let mut clock = FrameClock::new(now);
            assert_eq!(clock.next, now);
            clock.presented(duration, now);
            let hold = clock.next - now;
            assert!(hold >= duration && hold < duration * 2);
            clock.next
        };
        let first = deadline(0);
        for offset in [5, 11, 32, 700] {
            let distance = deadline(offset) - first;
            assert_eq!(distance.as_nanos() % duration.as_nanos(), 0);
        }
    }

    #[test]
    fn videos_due_together_wait_on_one_timer() {
        let deadline = Instant::now() + Duration::from_secs(60);
        let (fire, fired) = async_channel::bounded::<()>(1);
        let timer = || async move {
            let _ = fired.recv().await;
        };
        let mut context = Context::from_waker(Waker::noop());
        let mut leader = Box::pin(frame_due(deadline, timer));
        let mut follower = pin!(frame_due(deadline, || async { panic!("second timer") }));
        assert_eq!(leader.as_mut().poll(&mut context), Poll::Pending);
        assert_eq!(follower.as_mut().poll(&mut context), Poll::Pending);
        // A video that leaves the screen must not strand the others.
        drop(leader);
        fire.try_send(()).unwrap();
        assert_eq!(follower.as_mut().poll(&mut context), Poll::Ready(()));
    }

    #[test]
    fn late_frames_present_immediately_and_steady_frames_keep_their_cadence() {
        let duration = Duration::from_millis(40);
        let start = Instant::now();
        let mut clock = FrameClock::new(start);
        clock.presented(duration, start);
        let due = clock.next;
        clock.presented(duration, due + Duration::from_millis(3));
        assert_eq!(clock.next, due + duration);
        let late = due + duration * 3;
        clock.presented(duration, late);
        assert_eq!(clock.next, late);
    }

    #[test]
    fn motion_bgra_matches_openh264_with_padded_strides() {
        use openh264::{encoder::Encoder, formats::YUVBuffer};

        for width in [18, 24, 486] {
            let height = 20;
            let yuv = (0..width * height * 3 / 2)
                .map(|index| ((index * 37 + index / width * 11) % 256) as u8)
                .collect();
            let source = YUVBuffer::from_vec(yuv, width, height);
            let mut encoder = Encoder::new().unwrap();
            let packet = encoder.encode(&source).unwrap().to_vec();
            let mut decoder = Decoder::new().unwrap();
            let frame = decoder.decode(&packet).unwrap().unwrap();
            assert_eq!(frame.dimensions(), (width, height));
            let (y_stride, u_stride, v_stride) = frame.strides();
            assert!(y_stride > width && u_stride > width / 2 && v_stride > width / 2);

            let mut expected = vec![0; frame.rgba8_len()];
            frame.write_rgba8(&mut expected);
            for [red, _, blue, _] in expected.as_chunks_mut::<4>().0 {
                std::mem::swap(red, blue);
            }
            let mut actual = vec![0; frame.rgba8_len()];
            write_bgra(&frame, &mut actual).unwrap();
            let delta = actual
                .iter()
                .zip(expected)
                .map(|(&a, b)| a.abs_diff(b))
                .max();
            assert!(
                delta.is_some_and(|delta| delta <= 2),
                "width={width}, delta={delta:?}"
            );
        }
    }

    #[test]
    fn consecutive_frames_reuse_an_image_only_when_size_and_pixels_match() {
        let mut images = FrameImages::default();
        images.pixels.extend([0; 16]);
        let image = |images: &mut FrameImages, width, height| {
            let ArtworkFrame::Image(image) = images.frame(width, height).unwrap() else {
                panic!("expected regular artwork frame");
            };
            image
        };
        let first = image(&mut images, 2, 2);

        images.pixels.extend([0; 16]);
        assert!(Arc::ptr_eq(&first, &image(&mut images, 2, 2)));
        assert!(!Arc::ptr_eq(&first, &image(&mut images, 1, 4)));

        images.pixels.extend([1; 16]);
        let second = image(&mut images, 2, 2);
        images.pixels.extend([0; 16]);
        assert!(!Arc::ptr_eq(&second, &image(&mut images, 2, 2)));
    }

    #[test]
    fn artist_motion_reframes_without_restarting_playback() {
        let framing = Arc::new(std::sync::Mutex::new(super::HeroFraming {
            aspect: 2.,
            scrim: gpui_kit::hsla(0., 0., 0., 0.),
        }));
        let mut images = FrameImages {
            artist: Some(framing.clone()),
            ..FrameImages::default()
        };
        for (aspect, width, color) in [(2., 64, [0, 0, 255, 255]), (1., 32, [255, 0, 0, 255])] {
            framing.lock().unwrap().aspect = aspect;
            images.pixels.extend(color.repeat(64 * 32));
            let ArtworkFrame::Fullscreen(frame) = images.frame(64, 32).unwrap() else {
                panic!("expected paired artist frame");
            };
            assert_eq!(frame.image.size().width.0, width);
            assert_eq!(frame.image.size().height.0, 32);
            let edge = frame.window_edge.as_ref().unwrap();
            let last = edge.size().width.0 as usize * 4;
            assert_eq!(
                &edge.render_image().as_bytes(0).unwrap()[last - 4..last],
                &color
            );
            for image in [&frame.image, &frame.backdrop.spill] {
                let pixels = image.render_image().as_bytes(0).unwrap();
                assert_eq!(&pixels[..4], &color);
                assert_eq!(pixels[image.size().width.0 as usize * 4 - 1], 0);
            }
        }
    }

    #[test]
    fn fullscreen_frames_carry_their_own_cover_and_color_field() {
        let mut images = FrameImages {
            fullscreen: true,
            ..FrameImages::default()
        };
        let mut next = |pixel: [u8; 4]| {
            images.pixels.extend(pixel.repeat(32 * 32));
            let ArtworkFrame::Fullscreen(frame) = images.frame(32, 32).unwrap() else {
                panic!("expected paired fullscreen frame");
            };
            frame
        };
        let red = next([20, 40, 220, 255]);
        let blue = next([220, 80, 20, 255]);
        for (frame, expected_channel) in [(red, 2), (blue, 0)] {
            for image in [&frame.image, &frame.backdrop.spill] {
                let pixel = &image.render_image().as_bytes(0).unwrap()[..3];
                assert_eq!(pixel.iter().max(), Some(&pixel[expected_channel]));
                assert!(pixel[0].abs_diff(pixel[2]) > 20);
            }
        }
    }

    #[test]
    fn preview_waits_for_the_complete_download_at_its_boundary() {
        let (downloaded, downloads) = async_channel::bounded(2);
        let mut video = MotionVideo {
            bytes: MotionBytes::Preview(vec![1, 2]),
            downloads,
        };
        let mut context = Context::from_waker(Waker::noop());
        {
            let mut input = pin!(video.input(0, Some(2)));
            assert_eq!(
                input.as_mut().poll(&mut context),
                Poll::Ready(Some(&[1, 2][..]))
            );
        }
        {
            let mut input = pin!(video.input(2, Some(4)));
            assert_eq!(input.as_mut().poll(&mut context), Poll::Pending);
            assert!(
                downloaded
                    .try_send(MotionBytes::Complete(Arc::new(vec![1, 2, 3])))
                    .is_ok()
            );
            assert_eq!(
                input.as_mut().poll(&mut context),
                Poll::Ready(Some(&[3][..]))
            );
        }
        assert_eq!(video.bytes(), &[1, 2, 3]);
    }

    #[test]
    fn sample_bytes_and_replay_require_a_complete_download_past_the_prefix() {
        let (downloaded, downloads) = async_channel::bounded(2);
        let mut video = MotionVideo {
            bytes: MotionBytes::Preview(vec![1, 2]),
            downloads,
        };
        let mut context = Context::from_waker(Waker::noop());
        {
            let mut sample = pin!(video.sample(1, 3));
            assert_eq!(sample.as_mut().poll(&mut context), Poll::Pending);
            assert!(
                downloaded
                    .try_send(MotionBytes::Complete(Arc::new(vec![1, 2, 3])))
                    .is_ok()
            );
            assert_eq!(sample.as_mut().poll(&mut context), Poll::Ready(None));
        }

        let (downloaded, downloads) = async_channel::bounded(2);
        let mut video = MotionVideo {
            bytes: MotionBytes::Preview(vec![1, 2]),
            downloads,
        };
        let mut complete = pin!(video.complete());
        assert_eq!(complete.as_mut().poll(&mut context), Poll::Pending);
        drop(downloaded);
        assert_eq!(complete.as_mut().poll(&mut context), Poll::Ready(None));
    }

    #[test]
    fn playback_waits_for_visibility_even_after_a_stale_resume_signal() {
        let visible = Cell::new(false);
        let (resume, resumed) = async_channel::bounded(1);
        let mut task_context = Context::from_waker(Waker::noop());
        resume.try_send(()).unwrap();
        let mut wait = pin!(wait_until_visible(&visible, &resumed));
        assert_eq!(wait.as_mut().poll(&mut task_context), Poll::Pending);

        visible.set(true);
        resume.try_send(()).unwrap();
        assert_eq!(wait.as_mut().poll(&mut task_context), Poll::Ready(true));
        let mut wait = pin!(wait_until_visible(&visible, &resumed));
        assert_eq!(wait.as_mut().poll(&mut task_context), Poll::Ready(false));
    }
}
