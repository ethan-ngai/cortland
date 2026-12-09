use super::scroll_edge_blur::{ScrollEdgeSurface, relative_edge_blur};
use crate::theme::{ARTWORK_CORNER_FRACTION, CortlandTheme};
use cortland_core::CatalogProvider;
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use image::{Frame, RgbaImage};
use mp4_demux::{
    boxes::SampleEntry,
    demux::{DemuxError, Fmp4FileDemuxer, Input},
};
use openh264::{
    OpenH264API,
    decoder::{DecodedYUV, Decoder, DecoderConfig, Flush},
    formats::YUVSource,
};
use std::{
    cell::Cell,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};
use yuv::{YuvPlanarImage, YuvRange, YuvStandardMatrix, yuv420_to_bgra};

const BUFFERED_FRAMES: usize = 2;
const MOTION_REVEAL_SPRING: Spring = Spring::new(Duration::from_millis(90));

#[derive(Clone)]
pub(crate) enum MotionArtworkShape {
    Rounded(Pixels),
    Squircle,
    Fullscreen(Rc<FullscreenMotion>),
}

pub(crate) struct FullscreenMotion {
    still: Cell<(CortlandTheme, [Hsla; 2])>,
    frame: Cell<Option<([Hsla; 2], f32)>>,
    stops: Rc<Cell<[Hsla; 2]>>,
}

impl FullscreenMotion {
    pub(crate) fn new(theme: CortlandTheme, still: [Hsla; 2]) -> Self {
        Self {
            still: Cell::new((theme, still)),
            frame: Cell::new(None),
            stops: Rc::new(Cell::new(still)),
        }
    }

    pub(crate) fn set_still(&self, theme: CortlandTheme, stops: [Hsla; 2]) {
        self.still.set((theme, stops));
        self.update_stops();
    }

    pub(crate) fn stops(&self) -> Rc<Cell<[Hsla; 2]>> {
        self.stops.clone()
    }

    fn set_frame(&self, palette: Option<[Hsla; 2]>, opacity: f32) {
        self.frame.set(palette.map(|palette| (palette, opacity)));
        self.update_stops();
    }

    fn update_stops(&self) {
        let (theme, mut stops) = self.still.get();
        if let Some((palette, opacity)) = self.frame.get() {
            for (stop, color) in stops.iter_mut().zip(theme.fullscreen_ambient(palette)) {
                *stop = stop.blend(color.alpha(opacity));
            }
        }
        self.stops.set(stops);
    }
}

pub(crate) struct MotionArtwork {
    frame: Option<Arc<RenderImage>>,
    playing: bool,
    frame_palette: Option<[Hsla; 2]>,
    shape: MotionArtworkShape,
    _playback: Task<()>,
    _visibility: Subscription,
    _release: Subscription,
}

impl MotionArtwork {
    fn new(
        provider: Arc<dyn CatalogProvider>,
        url: String,
        shape: MotionArtworkShape,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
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
        let playback = cx.spawn_in(window, async move |this, cx| {
            wait_until_visible(&visible, &resumed).await;
            let (frames, incoming) = async_channel::bounded(BUFFERED_FRAMES);
            let (return_slot, slots) = async_channel::bounded(BUFFERED_FRAMES);
            for _ in 0..BUFFERED_FRAMES {
                return_slot.try_send(()).unwrap();
            }
            let frames = Frames { frames, slots };
            let (downloaded, downloads) = async_channel::bounded(2);
            let _download = cx.background_executor().spawn(async move {
                let mut notified = false;
                let preview = &mut |bytes: &[u8]| {
                    if !notified && !downloaded.is_closed() {
                        notified = true;
                        let _ = downloaded.try_send(MotionBytes::Preview(bytes.to_vec()));
                    }
                };
                if let Ok(bytes) = provider.artwork_video_with_preview(&url, Some(preview)) {
                    let _ = downloaded.send(MotionBytes::Complete(bytes)).await;
                }
            });
            let _decode = cx.background_executor().spawn(async move {
                let Ok(bytes) = downloads.recv().await else {
                    return;
                };
                let mut video = MotionVideo { bytes, downloads };
                let mut images = FrameImages::default();
                while decode_loop(&mut video, &frames, &mut images, squircle)
                    .await
                    .is_some()
                {}
            });
            // The scheduler timer wakes playback directly at its deadline.
            let executor = cx.background_executor().scheduler_executor();
            let mut next_frame = Instant::now();
            loop {
                // Backpressure parks the decoder while preserving its current loop position.
                if wait_until_visible(&visible, &resumed).await {
                    next_frame = Instant::now();
                }
                let Ok((frame, duration)) = incoming.recv().await else {
                    break;
                };
                let _ = return_slot.try_send(());
                let wait = next_frame.saturating_duration_since(Instant::now());
                if !wait.is_zero() {
                    executor.timer(wait).await;
                }
                if wait_until_visible(&visible, &resumed).await {
                    next_frame = Instant::now();
                }
                if this
                    .update_in(cx, |motion, window, cx| {
                        if motion
                            .frame
                            .as_ref()
                            .is_some_and(|old| Arc::ptr_eq(old, &frame))
                        {
                            return;
                        }
                        if matches!(motion.shape, MotionArtworkShape::Fullscreen(_)) {
                            motion.frame_palette = Some(fullscreen_frame_palette(&frame));
                        }
                        if let Some(old) = motion.frame.replace(frame) {
                            cx.drop_image(old, Some(window));
                        }
                        motion.playing = true;
                        cx.notify();
                    })
                    .is_err()
                {
                    return;
                }
                let now = Instant::now();
                next_frame = (next_frame + duration).max(now);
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
            frame_palette: None,
            shape,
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
                let play = visible.size.width > Pixels::ZERO
                    && visible.size.height > Pixels::ZERO
                    && visible.size.width >= bounds.size.width * minimum_visible_fraction
                    && visible.size.height >= bounds.size.height * minimum_visible_fraction;
                if play != running {
                    let (state, provider, url) = (state.clone(), provider.clone(), url.clone());
                    let shape = shape.clone();
                    window.defer(cx, move |window, cx| {
                        state.update(cx, |motion, cx| {
                            let next = play
                                .then(|| cx.new(|cx| Self::new(provider, url, shape, window, cx)));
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
        if let MotionArtworkShape::Fullscreen(backdrop) = &self.shape {
            backdrop.set_frame(self.frame_palette, opacity);
        }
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
                    MotionArtworkShape::Fullscreen(backdrop) => {
                        let surface = ScrollEdgeSurface::LiveAmbient(backdrop.stops());
                        div()
                            .size_full()
                            .relative()
                            .child(img(frame.clone()).size_full().object_fit(ObjectFit::Cover))
                            .child(relative_edge_blur(Axis::Horizontal, surface.clone(), 0.29))
                            .child(relative_edge_blur(Axis::Vertical, surface, 0.42))
                            .into_any_element()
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

fn fullscreen_frame_palette(frame: &RenderImage) -> [Hsla; 2] {
    let size = frame.size(0);
    let (width, height) = (u32::from(size.width), u32::from(size.height));
    let side = width.min(height);
    let pixels = frame.as_bytes(0).expect("decoded BGRA frame");
    // Sample broad patches inside the centered square crop so detail in a
    // single frame cannot flash across the lyrics.
    [22, 84].map(|center_y| {
        let mut rgb = [0u32; 3];
        for y in [
            center_y - 10,
            center_y - 5,
            center_y,
            center_y + 5,
            center_y + 10,
        ] {
            let y = (height - side) / 2 + side * y / 100;
            for x in [68, 74, 80, 86, 92, 98] {
                let x = (width - side) / 2 + side * x / 100;
                let offset = ((y * width + x) * 4) as usize;
                rgb[0] += u32::from(pixels[offset + 2]);
                rgb[1] += u32::from(pixels[offset + 1]);
                rgb[2] += u32::from(pixels[offset]);
            }
        }
        let [r, g, b] = rgb.map(|sum| sum as f32 / (30. * 255.));
        Hsla::from(Rgba { r, g, b, a: 1. })
    })
}

struct Frames {
    frames: async_channel::Sender<(Arc<RenderImage>, Duration)>,
    slots: async_channel::Receiver<()>,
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
}

impl FrameImages {
    fn image(&mut self, width: u32, height: u32) -> Option<Arc<RenderImage>> {
        // Reuse the image ID so a repeated frame keeps its atlas entry.
        if let Some(previous) = &self.previous
            && previous.size(0) == size(width.into(), height.into())
            && previous.as_bytes(0) == Some(self.pixels.as_slice())
        {
            return Some(previous.clone());
        }
        let image = RgbaImage::from_raw(width, height, std::mem::take(&mut self.pixels))?;
        let next = Arc::new(RenderImage::new([Frame::new(image)]));
        self.previous = Some(next.clone());
        Some(next)
    }
}

async fn decode_loop(
    video: &mut MotionVideo,
    frames: &Frames,
    images: &mut FrameImages,
    squircle: bool,
) -> Option<()> {
    let mut demux = Fmp4FileDemuxer::new();
    let config = DecoderConfig::new().flush_after_decode(Flush::NoFlush);
    let mut decoder = Decoder::with_api_config(OpenH264API::from_source(), config).ok()?;
    let mut packet = Vec::new();
    let mut length_size = None;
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
        packet.clear();
        if let Some(entry) = sample.sample_entry {
            let SampleEntry::Avc1(avc) = entry else {
                return None;
            };
            let avcc = &avc.avcc_box;
            length_size = Some(usize::from(avcc.length_size_minus_one.get()) + 1);
            for nal in avcc.sps_list.iter().chain(&avcc.pps_list) {
                packet.extend_from_slice(&[0, 0, 0, 1]);
                packet.extend_from_slice(nal);
            }
        }
        append_annex_b(data, length_size?, &mut packet)?;
        duration = Duration::from_secs_f64(
            f64::from(sample.duration) / f64::from(sample.track.timescale.get()),
        )
        .clamp(Duration::from_millis(16), Duration::from_millis(100));
        if let Some(frame) = decoder.decode(&packet).ok()? {
            send_frame(&frame, duration, frames, images, squircle).await?;
            decoded = true;
        }
    }
    for frame in decoder.flush_remaining().ok()? {
        send_frame(&frame, duration, frames, images, squircle).await?;
        decoded = true;
    }
    decoded.then_some(())
}

fn append_annex_b(mut data: &[u8], length_size: usize, packet: &mut Vec<u8>) -> Option<()> {
    while !data.is_empty() {
        let (length, rest) = data.split_at_checked(length_size)?;
        let length = length
            .iter()
            .fold(0usize, |size, &byte| (size << 8) | usize::from(byte));
        let (nal, next) = rest.split_at_checked(length)?;
        packet.extend_from_slice(&[0, 0, 0, 1]);
        packet.extend_from_slice(nal);
        data = next;
    }
    Some(())
}

async fn send_frame(
    frame: &DecodedYUV<'_>,
    duration: Duration,
    frames: &Frames,
    images: &mut FrameImages,
    squircle: bool,
) -> Option<()> {
    let (width, height) = frame.dimensions();
    if width.min(height) == 0
        || width.max(height) > 864
        || width.min(height) > 486
        || (squircle && width != height)
    {
        return None;
    }
    // Wait before converting so a full queue does not retain another BGRA frame.
    frames.slots.recv().await.ok()?;
    if images.pixels.is_empty() {
        images.pixels = vec![0; width * height * 4];
    } else {
        images.pixels.resize(width * height * 4, 0);
    }
    write_bgra(frame, &mut images.pixels).ok()?;
    frames
        .frames
        .try_send((images.image(width as u32, height as u32)?, duration))
        .ok()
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
        Decoder, FrameImages, MotionBytes, MotionVideo, YUVSource, wait_until_visible, write_bgra,
    };
    use std::{
        cell::Cell,
        pin::pin,
        sync::Arc,
        task::{Context, Poll, Waker},
    };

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
        let first = images.image(2, 2).unwrap();

        images.pixels.extend([0; 16]);
        assert!(Arc::ptr_eq(&first, &images.image(2, 2).unwrap()));
        assert!(!Arc::ptr_eq(&first, &images.image(1, 4).unwrap()));

        images.pixels.extend([1; 16]);
        let second = images.image(2, 2).unwrap();
        images.pixels.extend([0; 16]);
        assert!(!Arc::ptr_eq(&second, &images.image(2, 2).unwrap()));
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
