use crate::{
    shape::ContinuousRect,
    theme::{ARTWORK_CORNER_FRACTION, AppearanceMode},
};
use cortland_core::ArtworkPalette;
use gpui_kit::{AppContext, DevicePixels, Entity, Hsla, ImageSource, RenderImage, Rgba, Size};
use image::{
    ExtendedColorType, ImageEncoder, Pixel as _,
    codecs::png::{CompressionType, FilterType as PngFilter, PngEncoder},
    imageops::FilterType,
};
use std::{
    borrow::Cow,
    marker::PhantomData,
    ops::Deref,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
};

mod resample;

const ANGEL_COVER: &[u8] = include_bytes!("../assets/artwork/angel.jpg");
const SECRET_OF_US_COVER: &[u8] = include_bytes!("../assets/artwork/secret-of-us.jpg");
const FOUND_HEAVEN_COVER: &[u8] = include_bytes!("../assets/artwork/found-heaven.jpg");
const GUTS_COVER: &[u8] = include_bytes!("../assets/artwork/guts.jpg");
const LATE_NIGHT_DRIVE_COVER: &[u8] = include_bytes!("../assets/artwork/late-night-drive.jpg");
const OLDER_AND_WISER_COVER: &[u8] = include_bytes!("../assets/artwork/older-and-wiser.jpg");
const OLDER_COVER: &[u8] = include_bytes!("../assets/artwork/older.jpg");
const FIVE_SECONDS_FLAT_COVER: &[u8] = include_bytes!("../assets/artwork/five-seconds-flat.jpg");
const WHEN_THE_WORLD_STOPPED_MOVING_COVER: &[u8] =
    include_bytes!("../assets/artwork/when-the-world-stopped-moving.jpg");
const GIVE_ME_A_MINUTE_COVER: &[u8] = include_bytes!("../assets/artwork/give-me-a-minute.jpg");
const LIZZY_MCALPINE_PORTRAIT: &[u8] =
    include_bytes!("../assets/artwork/lizzy-mcalpine-portrait.jpg");

/// Color data for the GPU ambient gradient and matching glass and waveform samples.
#[derive(Clone)]
pub struct BackdropAsset {
    pub(crate) id: u64,
    pub width: usize,
    pub height: usize,
    pub rgb: Arc<Vec<[f32; 3]>>,
    pub gradient_top: Hsla,
    pub gradient_bottom: Hsla,
    pub artwork_tones: [Hsla; 2],
    pub waveform_gradient: [(Hsla, Hsla); 6],
}

impl BackdropAsset {
    pub(crate) fn color_field_id(width: usize, height: usize, colors: &[[f32; 3]]) -> u64 {
        const SEEDS: [u64; 4] = [
            0x9e37_79b9_7f4a_7c15,
            0xc2b2_ae3d_27d4_eb4f,
            0x1656_67b1_9e37_79f9,
            0xd6e8_feb8_6659_fd93,
        ];
        let mix = |state: u64, value: u64, seed: u64| {
            let product = u128::from(state ^ value) * u128::from(seed);
            (product as u64 ^ (product >> 64) as u64).wrapping_add(seed)
        };
        let pack =
            |pair: [f32; 2]| u64::from(pair[0].to_bits()) | u64::from(pair[1].to_bits()) << 32;
        // Independent lanes keep hashing cheap next to the bake itself.
        let mut lanes = SEEDS;
        let (blocks, rest) = colors.as_flattened().as_chunks::<8>();
        for block in blocks {
            let pairs = block.as_chunks::<2>().0;
            for ((lane, pair), seed) in lanes.iter_mut().zip(pairs).zip(SEEDS) {
                *lane = mix(*lane, pack(*pair), seed);
            }
        }
        for &value in rest {
            lanes[0] = mix(lanes[0], u64::from(value.to_bits()), SEEDS[0]);
        }
        let size = (width as u64) << 32 | height as u64;
        lanes
            .into_iter()
            .fold(size, |state, lane| mix(state, lane, SEEDS[1]))
    }

    /// Bilinearly samples the backdrop at normalized window coordinates `u, v ∈ [0, 1]`,
    /// clamped cleanly to the backdrop bounds (per Host Obligation #3).
    pub fn sample_uv(&self, u: f32, v: f32) -> [f32; 3] {
        let fx = (u.clamp(0.0, 1.0) * (self.width - 1) as f32).clamp(0.0, (self.width - 1) as f32);
        let fy =
            (v.clamp(0.0, 1.0) * (self.height - 1) as f32).clamp(0.0, (self.height - 1) as f32);
        let x0 = fx.floor() as usize;
        let y0 = fy.floor() as usize;
        let x1 = (x0 + 1).min(self.width - 1);
        let y1 = (y0 + 1).min(self.height - 1);
        let tx = fx - x0 as f32;
        let ty = fy - y0 as f32;

        let c00 = self.rgb[y0 * self.width + x0];
        let c10 = self.rgb[y0 * self.width + x1];
        let c01 = self.rgb[y1 * self.width + x0];
        let c11 = self.rgb[y1 * self.width + x1];

        let mut out = [0.0_f32; 3];
        for c in 0..3 {
            let top = lerp(c00[c], c10[c], tx);
            let bot = lerp(c01[c], c11[c], tx);
            out[c] = lerp(top, bot, ty);
        }
        out
    }
}

fn bundled_cover_bytes(collection_id: &str) -> Option<&'static [u8]> {
    match collection_id {
        "angel" => Some(ANGEL_COVER),
        "secret-of-us" => Some(SECRET_OF_US_COVER),
        "found-heaven" => Some(FOUND_HEAVEN_COVER),
        "guts" => Some(GUTS_COVER),
        "late-night-drive" => Some(LATE_NIGHT_DRIVE_COVER),
        "older-and-wiser" => Some(OLDER_AND_WISER_COVER),
        "older" => Some(OLDER_COVER),
        "five-seconds-flat" => Some(FIVE_SECONDS_FLAT_COVER),
        "when-the-world-stopped-moving" => Some(WHEN_THE_WORLD_STOPPED_MOVING_COVER),
        "give-me-a-minute" => Some(GIVE_ME_A_MINUTE_COVER),
        "lizzy-mcalpine-portrait" => Some(LIZZY_MCALPINE_PORTRAIT),
        _ => None,
    }
}

#[derive(PartialEq, Eq, Hash)]
pub(crate) struct PaletteBackdropKey {
    // Only bundled images depend on identity. Placeholder fields depend on the palette.
    bundled_id: Option<String>,
    palette: ArtworkPalette,
    mode: AppearanceMode,
}

impl PaletteBackdropKey {
    pub(crate) fn new(id: &str, palette: ArtworkPalette, mode: AppearanceMode) -> Self {
        Self {
            bundled_id: bundled_cover_bytes(id).map(|_| id.to_owned()),
            palette,
            mode,
        }
    }
}

/// Returns an atmospheric, edge-feathered editorial portrait for an artist page:
/// frames head and upper torso cleanly and dissolves its left, bottom, and far-right
/// perimeter into the ambient canvas so it integrates organically with zero circular
/// cutout or hard rectangular box border.
pub fn load_artist_portrait_hero(portrait_id: &str) -> Option<CoverImage> {
    let decoded = decode_bundled_cover(portrait_id)?;
    Some(bake_feathered_portrait(&decoded))
}

const PORTRAIT_WIDTH: u32 = 800;
const PORTRAIT_HEIGHT: u32 = 640;
pub(crate) const PORTRAIT_ASPECT_RATIO: f32 = PORTRAIT_WIDTH as f32 / PORTRAIT_HEIGHT as f32;

fn bake_feathered_portrait(decoded: &image::DynamicImage) -> CoverImage {
    let (out_w, out_h) = (PORTRAIT_WIDTH, PORTRAIT_HEIGHT);
    let (iw, ih) = (decoded.width(), decoded.height());
    // Frame the top ~84% of a square studio portrait so the artist's head, hair,
    // and shoulders sit with editorial breathing room.
    let crop_h = ((ih as f32) * 0.84).round().clamp(1.0, ih as f32) as u32;
    let rgb = resize_artwork_crop(
        decoded,
        (0, 0, iw, crop_h),
        (out_w, out_h),
        FilterType::CatmullRom,
    );

    let columns: [(f32, f32); PORTRAIT_WIDTH as usize] = std::array::from_fn(|x| {
        let nx = x as f32 / (out_w - 1) as f32;
        (nx, 1.0 - smootherstep(0.84, 1.0, nx))
    });
    let mut bgra_raw = vec![0u8; (out_w * out_h * 4) as usize];
    let rgb_raw = rgb.as_raw();
    let row_rgb_stride = (out_w * 3) as usize;
    let row_bgra_stride = (out_w * 4) as usize;
    for y in 0..out_h {
        let ny = y as f32 / (out_h - 1) as f32;
        // Smooth C2 dissolve only along the bottom ~28% so her face, hair, and
        // jacket stay 100% crisp and visible while melting cleanly above the shelves.
        let bot_fade = 1.0 - smootherstep(0.70, 1.0, ny);
        if bot_fade <= 0.002 {
            continue;
        }

        let left_edge = 0.28 + ny * 0.06;
        let rgb_row = &rgb_raw[y as usize * row_rgb_stride..(y as usize + 1) * row_rgb_stride];
        let bgra_row =
            &mut bgra_raw[y as usize * row_bgra_stride..(y as usize + 1) * row_bgra_stride];
        for (x, &(nx, right_fade)) in columns.iter().enumerate() {
            // Smooth C2 dissolve only along the leftmost ~28% and rightmost ~16%,
            // reaching strict 0.0 alpha at both edges with zero hard vertical seams
            // while preserving the full un-dimmed studio portrait across the interior.
            let left_fade = smootherstep(0.0, left_edge, nx);

            let alpha = (left_fade * bot_fade * right_fade).clamp(0.0, 1.0);
            if alpha <= 0.002 {
                continue;
            }

            let src_i = x * 3;
            let dst_i = x * 4;
            let dither = ign_dither(x, y as usize);
            let opacity = (alpha * 255.0 + dither).round().clamp(0.0, 255.0) as u8;
            bgra_row[dst_i] = rgb_row[src_i + 2];
            bgra_row[dst_i + 1] = rgb_row[src_i + 1];
            bgra_row[dst_i + 2] = rgb_row[src_i];
            bgra_row[dst_i + 3] = opacity;
        }
    }

    let bgra = image::RgbaImage::from_raw(out_w, out_h, bgra_raw)
        .expect("portrait buffer matches dimensions");
    CoverImage::from_bgra(bgra)
}

// Zero slope and curvature at each end keep soft artwork edges free of seams.
fn smootherstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

#[derive(Clone)]
pub(crate) struct FullscreenCover {
    pub(crate) image: CoverImage,
    pub(crate) portrait: CoverImage,
    pub(crate) exposure: Option<FullscreenExposure>,
    pub(crate) window_edge: Option<CoverImage>,
    pub(crate) backdrop: FullscreenField,
}

pub(crate) fn load_fullscreen_artwork(id: &str) -> Option<FullscreenCover> {
    Some(bake_fullscreen_artwork(&decode_bundled_cover(id)?))
}

pub(crate) fn bake_remote_fullscreen_artwork(bytes: &[u8]) -> Option<FullscreenCover> {
    Some(bake_fullscreen_artwork(&*decode_remote_artwork(bytes)?))
}

const FULLSCREEN_SPILL_WIDTH: f32 = 1.57;
pub(crate) const FULLSCREEN_SPILL_HEIGHT: f32 = 1.13;

fn bake_fullscreen_artwork(decoded: &image::DynamicImage) -> FullscreenCover {
    const SIDE: u32 = 1024;
    let mut pixels = resize_artwork_to_fill(decoded, SIDE, SIDE).to_rgba8();
    for pixel in pixels.pixels_mut() {
        pixel.0.swap(0, 2);
    }
    let reduced = resample::resize(&pixels, (SIDE / 4, SIDE / 4), FilterType::Triangle);
    finish_fullscreen_cover(pixels, reduced, 144)
}

/// Bakes only the framing on screen. A layout change reaches the next decoded frame.
pub(crate) fn bake_fullscreen_motion(source: image::RgbaImage, portrait: bool) -> FullscreenCover {
    const BLUR_SIDE: u32 = 96;
    let (width, height) = source.dimensions();
    let side = width.min(height);
    let mut sharp = if width == height {
        source
    } else {
        image::imageops::crop_imm(&source, (width - side) / 2, (height - side) / 2, side, side)
            .to_image()
    };
    // Oversample before filtering to retain small accents without scanning a UHD frame.
    let sample_side = (BLUR_SIDE * 3).min(side);
    let sampled = resample::nearest(&sharp, sample_side, sample_side);
    let reduced = resample::resize(&sampled, (BLUR_SIDE, BLUR_SIDE), FilterType::Triangle);
    let (soft, diffuse, sigma) = artwork_blurs(&reduced);
    feather_fullscreen_cover(&mut sharp, &soft, &diffuse, !portrait);
    let image = CoverImage::from_bgra(sharp);
    FullscreenCover {
        portrait: image.clone(),
        image,
        exposure: Some(FullscreenExposure::new(&soft)),
        window_edge: None,
        backdrop: artwork_atmosphere(&diffuse, sigma, BLUR_SIDE, None),
    }
}

fn fullscreen_horizontal_weights(u: f32) -> [f32; 3] {
    [
        smootherstep(0.77, 0.94, u),
        smootherstep(0.82, 0.99, u),
        smootherstep(0.80, 1., u),
    ]
}

fn fullscreen_vertical_weights(v: f32) -> [f32; 3] {
    [
        smootherstep(0.70, 0.94, v),
        smootherstep(0.77, 0.99, v),
        1. - smootherstep(0.70, 1., v),
    ]
}

fn artwork_blurs(reduced: &image::RgbaImage) -> (image::RgbaImage, image::RgbaImage, f32) {
    let sigma = reduced.width() as f32 / 256.;
    let soft = image::imageops::blur(reduced, 4. * sigma);
    let diffuse = image::imageops::blur(&soft, 14. * sigma);
    (soft, diffuse, sigma)
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) struct HeroFraming {
    pub aspect: f32,
    pub scrim: Hsla,
}

impl HeroFraming {
    /// From a native 16:9 banner to a square photo. Taller originals share the cap.
    pub fn portrait_weight(width: u32, height: u32) -> f32 {
        smootherstep(9. / 16., 1., height as f32 / width.max(1) as f32)
    }

    pub fn poster(self, source: &CoverImage) -> FullscreenCover {
        let size = source.size();
        let image = image::RgbaImage::from_raw(
            size.width.0 as u32,
            size.height.0 as u32,
            source.render_image().as_bytes(0).unwrap().to_vec(),
        )
        .unwrap();
        self.bake(image)
    }

    pub fn bake(self, source: image::RgbaImage) -> FullscreenCover {
        // Crop before feathering. ObjectFit::Cover would cut through the baked fade.
        let (w, h) = source.dimensions();
        let width = ((h as f32 * self.aspect).round() as u32).clamp(1, w);
        let height = ((w as f32 / self.aspect).round() as u32).clamp(1, h);
        let mut pixels = if (width, height) == (w, h) {
            source
        } else {
            // Apple's wide artwork can be a full-length square or portrait photo.
            // Keep the headroom in those originals and center landscape banners.
            let top = if h >= w { 0 } else { (h - height) / 2 };
            image::imageops::crop_imm(&source, (w - width) / 2, top, width, height).to_image()
        };
        let sampled = resample::nearest(&pixels, 288, 288);
        let reduced = resample::resize(&sampled, (96, 96), FilterType::Triangle);
        let (soft, diffuse, sigma) = artwork_blurs(&reduced);
        // Keep only the right quarter as a sharp overlay. Both endpoints come
        // from this frame, so the panel spring never waits for another decode.
        let edge_width = width.div_ceil(4);
        let mut edge =
            image::imageops::crop_imm(&pixels, width - edge_width, 0, edge_width, height)
                .to_image();
        let strip = |blur: &image::RgbaImage| {
            let w = blur.width() / 4;
            image::imageops::crop_imm(blur, blur.width() - w, 0, w, blur.height()).to_image()
        };
        feather_fullscreen_cover(&mut edge, &strip(&soft), &strip(&diffuse), false);
        feather_fullscreen_cover(&mut pixels, &soft, &diffuse, true);
        let portrait = Self::portrait_weight(w, h);
        self.shade(&mut pixels, 0, width, portrait);
        self.shade(&mut edge, width - edge_width, width, portrait);
        // Source-over needs only the missing alpha at the bottom corner.
        for (row, base) in edge.rows_mut().zip(pixels.rows()) {
            for (x, (pixel, under)) in row
                .zip(base.skip((width - edge_width) as usize))
                .enumerate()
            {
                let target = f32::from(pixel[3]);
                let alpha = f32::from(under[3]);
                let coverage = if alpha == 255. {
                    1.
                } else {
                    (target - alpha) / (255. - alpha)
                };
                let join = smootherstep(0., 0.08, x as f32 / edge_width as f32);
                pixel[3] = (255. * coverage * join).round() as u8;
            }
        }
        let image = CoverImage::from_bgra(pixels);
        let backdrop = artwork_atmosphere(&diffuse, sigma, 96, Some(image.size()));
        FullscreenCover {
            portrait: image.clone(),
            exposure: None,
            image,
            window_edge: Some(CoverImage::from_bgra(edge)),
            backdrop,
        }
    }

    fn shade(self, pixels: &mut image::RgbaImage, offset: u32, full_width: u32, portrait: f32) {
        let (width, height) = pixels.dimensions();
        // Shade inside the feather's alpha so neither scrim ends in a straight line.
        let Rgba { r, g, b, a } = self.scrim.into();
        let tint = [b, g, r].map(|c| c * 255.);
        let left: Vec<_> = (0..width)
            .map(|x| a * (1. - smootherstep(0., 0.75, (offset + x) as f32 / full_width as f32)))
            .collect();
        for (y, row) in pixels.rows_mut().enumerate() {
            // Group photos can have faces across the full width above the title.
            let v = y as f32 / height as f32;
            let left_strength = lerp(1., smootherstep(0.4, 0.68, v), portrait);
            let bottom = a * smootherstep(lerp(0.32, 0.5, portrait), 1., v);
            for (pixel, &shade) in row.zip(&left) {
                let strength = lerp(shade * left_strength, 1., bottom);
                let [b, g, r, alpha] = pixel.0.map(f32::from);
                let mut shaded = [b, g, r, alpha];
                for (channel, tint) in shaded.iter_mut().zip([tint[0], tint[1], tint[2], alpha]) {
                    *channel = lerp(*channel, tint, strength);
                }
                pixel.0 = shaded.map(|channel| channel.round() as u8);
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct FullscreenExposure {
    pub(crate) dark: CoverImage,
    pub(crate) light: CoverImage,
}

impl FullscreenExposure {
    // Use local averages so fine texture survives. Bake alongside each still or
    // motion frame, keeping resizing and per-pixel work off the render thread.
    fn new(soft: &image::RgbaImage) -> Self {
        const SIDE: u32 = 64;
        let samples = resample::resize(soft, (SIDE, SIDE), FilterType::Triangle);
        let mut dark = image::RgbaImage::new(SIDE, SIDE);
        let mut light = image::RgbaImage::new(SIDE, SIDE);
        for (x, y, pixel) in samples.enumerate_pixels() {
            let u = x as f32 / (SIDE - 1) as f32;
            let v = y as f32 / (SIDE - 1) as f32;
            let [b, g, r, _] = pixel.0.map(|c| f32::from(c) / 255.);
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let falloff = smootherstep(0.22, 0.62, v)
                * (1. - smootherstep(0.88, 1., u))
                * (1. - smootherstep(0.85, 1., v));
            let tone = |mode: AppearanceMode| {
                let Rgba { r, g, b, a } = mode.fullscreen_exposure(luma);
                image::Rgba([b, g, r, a * falloff].map(|c| (c * 255.).round() as u8))
            };
            dark.put_pixel(x, y, tone(AppearanceMode::Dark));
            light.put_pixel(x, y, tone(AppearanceMode::Light));
        }
        Self {
            dark: CoverImage::from_bgra(dark),
            light: CoverImage::from_bgra(light),
        }
    }
}

fn finish_fullscreen_cover(
    mut pixels: image::RgbaImage,
    reduced: image::RgbaImage,
    spill_side: u32,
) -> FullscreenCover {
    let (soft, diffuse, sigma) = artwork_blurs(&reduced);
    // Keep the extra framing bounded for UHD motion. Only the visible image is uploaded.
    const PORTRAIT_SIDE_LIMIT: u32 = 1024;
    let mut portrait = if pixels.width() > PORTRAIT_SIDE_LIMIT {
        let target = PORTRAIT_SIDE_LIMIT;
        if pixels.width() > target * 2 {
            let sampled = resample::nearest(&pixels, target * 2, target * 2);
            resample::resize(&sampled, (target, target), FilterType::Triangle)
        } else {
            resample::resize(&pixels, (target, target), FilterType::Triangle)
        }
    } else {
        pixels.clone()
    };
    feather_fullscreen_cover(&mut pixels, &soft, &diffuse, true);
    feather_fullscreen_cover(&mut portrait, &soft, &diffuse, false);
    FullscreenCover {
        image: CoverImage::from_bgra(pixels),
        portrait: CoverImage::from_bgra(portrait),
        exposure: Some(FullscreenExposure::new(&soft)),
        window_edge: None,
        backdrop: artwork_atmosphere(&diffuse, sigma, spill_side, None),
    }
}

fn feather_fullscreen_cover(
    pixels: &mut image::RgbaImage,
    soft: &image::RgbaImage,
    diffuse: &image::RgbaImage,
    fade_right: bool,
) {
    let width = pixels.width();
    let blur_height = soft.height();
    // Expand only the columns. Sample the two neighboring blur rows as each output row is baked.
    let [soft, diffuse] = [soft, diffuse].map(|blur| -> Vec<f32> {
        resample::resize(blur, (width, blur_height), FilterType::Triangle)
            .as_raw()
            .iter()
            .map(|&channel| f32::from(channel))
            .collect()
    });
    let row_bytes = width as usize * 4;
    let span = width.saturating_sub(1).max(1) as f32;
    let vertical_span = pixels.height().saturating_sub(1).max(1) as f32;
    let row_scale = blur_height as f32 / pixels.height() as f32;
    let last_blur_row = (blur_height - 1) as usize;
    let horizontal: Vec<_> = (0..width)
        .map(|x| {
            if fade_right {
                fullscreen_horizontal_weights(x as f32 / span)
            } else {
                [0.; 3]
            }
        })
        .collect();
    let sharp_columns = horizontal.partition_point(|weights| weights[0] == 0.);
    // One weight per channel lets each row blend as a flat run of floats.
    let channels =
        |weight: usize| -> Vec<f32> { horizontal.iter().flat_map(|w| [w[weight]; 4]).collect() };
    let (softness, diffusion) = (channels(0), channels(1));
    let mut blended = vec![0_f32; row_bytes];
    let mut target = vec![0_f32; row_bytes];
    let pixels: &mut [u8] = pixels.as_mut();
    for (y, row) in pixels.chunks_exact_mut(row_bytes).enumerate() {
        let [vertical_soft, vertical_diffuse, vertical_alpha] =
            fullscreen_vertical_weights(y as f32 / vertical_span);
        let first_column = if vertical_soft == 0. {
            sharp_columns
        } else {
            0
        };
        let blur_y = ((y as f32 + 0.5) * row_scale - 0.5).clamp(0., last_blur_row as f32);
        let top = blur_y as usize;
        let bottom = (top + 1).min(last_blur_row);
        let row_mix = blur_y - top as f32;
        let start = first_column * 4;
        let row = &mut row[start..];
        let blended = &mut blended[start..];
        let target = &mut target[start..];
        for (blended, &channel) in blended.iter_mut().zip(&*row) {
            *blended = f32::from(channel);
        }
        for (blur, weights, floor) in [
            (&soft, &softness, vertical_soft),
            (&diffuse, &diffusion, vertical_diffuse),
        ] {
            let [above, below] = [top, bottom].map(|row| &blur[row * row_bytes..][..row_bytes]);
            lerp_rows(target, &above[start..], &below[start..], row_mix);
            soften_row(blended, target, &weights[start..], floor);
        }
        for ((blended, pixel), [_, _, fade]) in blended
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(row.as_chunks::<4>().0)
            .zip(&horizontal[first_column..])
        {
            blended[3] = f32::from(pixel[3]) * (vertical_alpha * (1. - fade));
        }
        for (channel, blended) in row.iter_mut().zip(blended) {
            *channel = blended.round() as u8;
        }
    }
}

// Separate passes over few slices let the compiler prove they don't overlap.
fn lerp_rows(output: &mut [f32], above: &[f32], below: &[f32], mix: f32) {
    for ((output, &above), &below) in output.iter_mut().zip(above).zip(below) {
        *output = lerp(above, below, mix);
    }
}

fn soften_row(row: &mut [f32], target: &[f32], weights: &[f32], floor: f32) {
    for ((channel, &target), &weight) in row.iter_mut().zip(target).zip(weights) {
        *channel = lerp(*channel, target, lerp(weight, 1., floor));
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct FullscreenField {
    pub(crate) tones: [Hsla; 2],
    pub(crate) spill: CoverImage,
    pub(crate) spill_width: f32,
    pub(crate) artist_size: Option<Size<DevicePixels>>,
    pub(crate) window_spill: Option<CoverImage>,
}

fn artwork_atmosphere(
    diffuse: &image::RgbaImage,
    sigma: f32,
    side: u32,
    artist_size: Option<Size<DevicePixels>>,
) -> FullscreenField {
    let spill_width = if artist_size.is_some() {
        1.
    } else {
        FULLSCREEN_SPILL_WIDTH
    };
    let far = image::imageops::blur(diffuse, 23. * sigma);
    let sample = |image: &image::RgbaImage, x: f32, y: f32| {
        image::imageops::sample_bilinear(image, x, y)
            .expect("normalized coordinates")
            .0
    };
    let tones = [0.22, 0.84].map(|v| {
        let [b, g, r, _] = sample(&far, 0.82, v).map(|c| f32::from(c) / 255.);
        Hsla::from(Rgba { r, g, b, a: 1. })
    });

    // Share the cover's coordinates until its bounds. Stretch the diffuse
    // edge beyond them instead of enlarging a second copy of the subject.
    let extend = |p: f32| {
        if p <= 0.84 {
            p
        } else if p <= 1. {
            let t = (p - 0.84) / 0.16;
            0.84 + 0.16 * (t + t * t * (1. - t))
        } else {
            1. - 0.12 * smootherstep(1., FULLSCREEN_SPILL_WIDTH, p)
        }
    };
    let mut window_spill = artist_size
        .is_some()
        .then(|| image::RgbaImage::new(side, side));
    let spill = image::RgbaImage::from_fn(side, side, |x, y| {
        let u = x as f32 / (side - 1) as f32 * spill_width;
        let v = y as f32 / (side - 1) as f32 * FULLSCREEN_SPILL_HEIGHT;
        let near = sample(diffuse, extend(u), extend(v));
        let distant = sample(&far, extend(u), extend(v));
        let spread = smootherstep(0.87, 1.43, u.max(v));
        let right = smootherstep(0.74, spill_width, u);
        let bottom = 1. - smootherstep(0.62, FULLSCREEN_SPILL_HEIGHT, v);
        let opacity = (1. - right) * bottom;
        let pixel = image::Rgba([
            lerp(f32::from(near[0]), f32::from(distant[0]), spread).round() as u8,
            lerp(f32::from(near[1]), f32::from(distant[1]), spread).round() as u8,
            lerp(f32::from(near[2]), f32::from(distant[2]), spread).round() as u8,
            (255. * opacity).round() as u8,
        ]);
        if let Some(extra) = &mut window_spill {
            let mut overlay = pixel;
            overlay[3] = (255. * right * bottom).round() as u8;
            extra.put_pixel(x, y, overlay);
        }
        pixel
    });
    FullscreenField {
        artist_size,
        window_spill: window_spill.map(CoverImage::from_bgra),
        tones,
        spill: CoverImage::from_bgra(spill),
        spill_width,
    }
}

/// Baked artwork pixels and the lifetime of their uploaded atlas entries.
#[derive(Clone)]
pub struct CoverImage(Arc<CoverPixels>);

struct CoverPixels {
    image: Arc<RenderImage>,
    atlas_owner: OnceLock<Entity<()>>,
    last_visible: AtomicU64,
    evicted: AtomicBool,
}

pub(crate) fn cover_usage_stamp() -> u64 {
    static SEQUENCE: AtomicU64 = AtomicU64::new(1);
    SEQUENCE.fetch_add(1, Ordering::Relaxed)
}

impl CoverImage {
    pub(crate) fn from_rgba(mut rgba: image::RgbaImage) -> Self {
        for pixel in rgba.pixels_mut() {
            pixel.0.swap(0, 2);
        }
        Self::from_bgra(rgba)
    }

    fn from_bgra(bgra: image::RgbaImage) -> Self {
        Self::from_render_image(Arc::new(RenderImage::new([image::Frame::new(bgra)])))
    }

    fn from_render_image(image: Arc<RenderImage>) -> Self {
        Self(Arc::new(CoverPixels {
            image,
            atlas_owner: OnceLock::new(),
            last_visible: AtomicU64::new(0),
            evicted: AtomicBool::new(false),
        }))
    }

    pub(crate) fn mark_visible(&self) {
        self.0
            .last_visible
            .store(cover_usage_stamp(), Ordering::Relaxed);
    }

    pub(crate) fn last_visible(&self) -> u64 {
        self.0.last_visible.load(Ordering::Relaxed)
    }

    pub(crate) fn mark_evicted(&self) {
        self.0.evicted.store(true, Ordering::Relaxed);
    }

    pub(crate) fn mark_resident(&self) {
        self.0.evicted.store(false, Ordering::Relaxed);
    }

    pub(crate) fn is_evicted(&self) -> bool {
        self.0.evicted.load(Ordering::Relaxed)
    }

    pub(crate) fn size(&self) -> Size<DevicePixels> {
        self.0.image.size(0)
    }

    pub(crate) fn render_image(&self) -> &Arc<RenderImage> {
        &self.0.image
    }

    pub(crate) fn for_paint(&self, cx: &mut gpui_kit::App) -> Arc<RenderImage> {
        let pixels = &self.0;
        pixels.atlas_owner.get_or_init(|| {
            let owner = cx.new(|_| ());
            let image = pixels.image.clone();
            // Keep atlas entries alive for every retained cover, including outgoing fades.
            cx.observe_release(&owner, move |_, cx| cx.drop_image(image, None))
                .detach();
            owner
        });
        pixels.image.clone()
    }

    pub(crate) fn pixel_bytes(&self) -> usize {
        self.0.image.as_bytes(0).map_or(0, <[u8]>::len)
    }
}

impl PartialEq for CoverImage {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }
}

impl From<CoverImage> for ImageSource {
    fn from(cover: CoverImage) -> Self {
        Self::Custom(Arc::new(move |_, cx| Some(Ok(cover.for_paint(cx)))))
    }
}

#[derive(Clone)]
pub(crate) struct CoverArt {
    pub(crate) image: CoverImage,
    pub(crate) shade: Arc<RenderImage>,
    pub(crate) waveform_gradient: [(Hsla, Hsla); 6],
}

pub(crate) struct ColdImage {
    width: u32,
    height: u32,
    bgra: Box<[u8]>,
}

impl ColdImage {
    pub(crate) fn encode(image: &CoverImage) -> Option<Self> {
        let size = image.size();
        let (width, height) = (size.width.0 as u32, size.height.0 as u32);
        let pixels = image.0.image.as_bytes(0)?;
        // Treat the baked BGRA as four opaque channels to preserve exact texture bytes.
        let encoded = qoi::encode_to_vec(pixels, width, height).ok()?;
        (encoded.len() < pixels.len()).then(|| Self {
            width,
            height,
            bgra: encoded.into_boxed_slice(),
        })
    }

    pub(crate) fn restore(&self) -> Option<CoverImage> {
        let (_, pixels) = qoi::decode_to_vec(&*self.bgra).ok()?;
        let bgra = image::RgbaImage::from_raw(self.width, self.height, pixels)?;
        Some(CoverImage::from_bgra(bgra))
    }

    pub(crate) fn bytes(&self) -> usize {
        self.bgra.len()
    }
}

pub(crate) struct ColdCover {
    image: ColdImage,
    waveform_gradient: [(Hsla, Hsla); 6],
}

impl ColdCover {
    pub(crate) fn encode(cover: &CoverArt) -> Option<Self> {
        Some(Self {
            image: ColdImage::encode(&cover.image)?,
            waveform_gradient: cover.waveform_gradient,
        })
    }

    pub(crate) fn side(&self) -> u32 {
        self.image.width
    }

    pub(crate) fn restore(&self) -> Option<CoverArt> {
        Some(CoverArt {
            image: self.image.restore()?,
            shade: squircle_mask((self.side(), self.side())).shade.clone(),
            waveform_gradient: self.waveform_gradient,
        })
    }

    pub(crate) fn bytes(&self) -> usize {
        self.image.bytes()
    }
}

#[cfg(test)]
#[test]
fn cold_image_restores_nonsquare_transparent_bgra() {
    let pixels = image::RgbaImage::from_fn(27, 18, |x, y| {
        image::Rgba([180, x as u8, 75, if y < 3 { 0 } else { 200 }])
    });
    let original = CoverImage::from_rgba(pixels);
    let restored = ColdImage::encode(&original).unwrap().restore().unwrap();

    assert_eq!(original.size(), restored.size());
    assert_eq!(original.0.image.as_bytes(0), restored.0.image.as_bytes(0));
}

#[cfg(test)]
#[test]
fn cold_cover_restores_baked_pixels_and_metadata() {
    let bytes = bundled_cover_bytes("angel").unwrap();
    let original = bake_remote_cover(bytes, 288).unwrap();
    let restored = ColdCover::encode(&original).unwrap().restore().unwrap();

    assert_eq!(
        original.image.0.image.as_bytes(0),
        restored.image.0.image.as_bytes(0)
    );
    assert!(Arc::ptr_eq(&original.shade, &restored.shade));
    assert_eq!(original.waveform_gradient, restored.waveform_gradient);
}

pub(crate) fn load_cover_image(collection_id: &str, palette: ArtworkPalette) -> CoverArt {
    let size = bundled_cover_size(collection_id);
    if let Some(decoded) = decode_bundled_cover(collection_id) {
        bake_squircle_cover(&decoded, size)
    } else {
        bake_fallback_cover(&generate_fallback_backdrop(palette, true), size)
    }
}

pub(crate) fn load_cover_with_artist_portrait(
    id: &str,
    palette: ArtworkPalette,
) -> (CoverArt, Option<CoverImage>) {
    let size = bundled_cover_size(id);
    if let Some(decoded) = decode_bundled_cover(id) {
        (
            bake_squircle_cover(&decoded, size),
            Some(bake_feathered_portrait(&decoded)),
        )
    } else {
        (
            bake_fallback_cover(&generate_fallback_backdrop(palette, true), size),
            None,
        )
    }
}

pub(crate) fn load_cover_with_backdrop(
    collection_id: &str,
    palette: ArtworkPalette,
) -> (CoverArt, BackdropAsset) {
    let size = bundled_cover_size(collection_id);
    if let Some(decoded) = decode_bundled_cover(collection_id) {
        (
            bake_squircle_cover(&decoded, size),
            artwork_backdrop(&decoded, true),
        )
    } else {
        let backdrop = generate_fallback_backdrop(palette, true);
        (bake_fallback_cover(&backdrop, size), backdrop)
    }
}

fn decode_bundled_cover(collection_id: &str) -> Option<image::DynamicImage> {
    image::load_from_memory(bundled_cover_bytes(collection_id)?).ok()
}

fn bundled_cover_size(collection_id: &str) -> u32 {
    if collection_id.is_empty() {
        96
    } else {
        COVER_SIZE
    }
}

fn bake_fallback_cover(backdrop: &BackdropAsset, size: u32) -> CoverArt {
    let image = image::RgbImage::from_fn(backdrop.width as u32, backdrop.height as u32, |x, y| {
        let dither = ign_dither(x as usize, y as usize);
        let rgb = backdrop.rgb[y as usize * backdrop.width + x as usize];
        image::Rgb(rgb.map(|value| (value * 255. + dither).round() as u8))
    });
    bake_squircle_cover(&image.into(), size)
}

pub(crate) fn bake_remote_cover(bytes: &[u8], side: u32) -> Option<CoverArt> {
    let decoded = decode_remote_artwork(bytes)?;
    let decoded = resize_artwork_to_fill(&decoded, side, side);
    Some(bake_squircle_cover(&decoded, side))
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum CardArtworkSize {
    Fixed((u32, u32)),
    Natural(u32),
}

impl CardArtworkSize {
    pub(crate) fn longest_side(self) -> u32 {
        match self {
            Self::Fixed((width, height)) => width.max(height),
            Self::Natural(side) => side,
        }
    }
}

pub(crate) fn bake_remote_card(bytes: &[u8], size: CardArtworkSize) -> Option<CoverArt> {
    let decoded = decode_remote_artwork(bytes)?;
    let card = match size {
        CardArtworkSize::Fixed((width, height)) => resize_artwork_to_fill(&decoded, width, height),
        CardArtworkSize::Natural(side) if decoded.width().max(decoded.height()) > side => {
            Cow::Owned(decoded.resize(side, side, FilterType::Triangle))
        }
        CardArtworkSize::Natural(_) => Cow::Borrowed(&*decoded),
    };
    let (width, height) = (card.width(), card.height());
    let waveform_gradient = extract_waveform_gradient(&card, true);
    let mut bgra = card.to_rgba8();
    let mask = squircle_mask((width, height));
    for (pixel, &alpha) in bgra
        .as_flat_samples_mut()
        .samples
        .as_chunks_mut::<4>()
        .0
        .iter_mut()
        .zip(&mask.alpha)
    {
        pixel.swap(0, 2);
        pixel[3] = ((u16::from(pixel[3]) * u16::from(alpha) + 127) / 255) as u8;
    }
    Some(CoverArt {
        image: CoverImage::from_bgra(bgra),
        shade: mask.shade.clone(),
        waveform_gradient,
    })
}

pub(crate) fn bake_remote_backdrops(bytes: &[u8]) -> Option<[BackdropAsset; 2]> {
    let decoded = decode_remote_artwork(bytes)?;
    Some(artwork_backdrops(&decoded))
}

pub(crate) fn bake_remote_portrait(bytes: &[u8]) -> Option<CoverImage> {
    Some(bake_feathered_portrait(&*decode_remote_artwork(bytes)?))
}

pub(crate) fn hero_fits_budget(bytes: &[u8], budget: usize) -> bool {
    let dimensions = || {
        image::ImageReader::new(std::io::Cursor::new(bytes))
            .with_guessed_format()
            .ok()?
            .into_dimensions()
            .ok()
    };
    dimensions().is_some_and(|(width, height)| {
        let fields = 2 * BACKDROP_WIDTH * BACKDROP_HEIGHT * size_of::<[f32; 3]>();
        u64::from(width) * u64::from(height) <= (budget.saturating_sub(fields) / 4) as u64
    })
}

pub(crate) fn bake_remote_hero(bytes: &[u8]) -> Option<(CoverImage, [BackdropAsset; 2])> {
    let decoded = decode_remote_artwork(bytes)?;
    let backdrops = artwork_backdrops(&decoded);
    Some((CoverImage::from_rgba(decoded.to_rgba8()), backdrops))
}

#[derive(Clone)]
pub(crate) struct ArtworkWithBleed {
    pub image: CoverImage,
    /// Pixels on each edge excluded from layout.
    pub bleed: u32,
}

pub(crate) fn bake_remote_avatar(bytes: &[u8]) -> Option<ArtworkWithBleed> {
    let decoded = decode_remote_artwork(bytes)?;
    let avatar = resize_artwork_to_fill(&decoded, 96, 96);
    Some(ArtworkWithBleed {
        image: CoverImage::from_rgba(avatar.to_rgba8()),
        bleed: 0,
    })
}

pub(crate) fn bake_remote_wordmark(bytes: &[u8]) -> Option<ArtworkWithBleed> {
    let logo = decode_remote_image(bytes)?.into_rgba8();
    if !logo.pixels().any(|pixel| pixel[3] != 0) {
        return None;
    }

    let layout_padding = (logo.height() / 20).max(2);
    let sigma = (logo.height() as f32 * 0.042).max(1.5);
    // Leave room for the Gaussian tail without counting it toward the fitted logo size.
    let inset = (3. * sigma).ceil() as u32;
    let (width, height) = (logo.width() + 2 * inset, logo.height() + 2 * inset);
    let offset = inset as usize;
    let mut mask = image::GrayImage::new(width, height);
    for (mask_row, logo_row) in mask.rows_mut().skip(offset).zip(logo.rows()) {
        for (dest, source) in mask_row.skip(offset).zip(logo_row) {
            dest.0[0] = source.0[3];
        }
    }
    let shadow = image::imageops::blur(&mask, sigma);
    let mut result = image::RgbaImage::from_fn(width, height, |x, y| {
        let alpha = shadow.get_pixel(x, y)[0];
        image::Rgba([0, 0, 0, alpha.saturating_mul(2).saturating_add(alpha / 2)])
    });
    // The black shadow is already BGRA. Only the composited logo needs a swizzle.
    for (result_row, logo_row) in result.rows_mut().skip(offset).zip(logo.rows()) {
        for (dest, source) in result_row.skip(offset).zip(logo_row) {
            dest.blend(source);
            dest.0.swap(0, 2);
        }
    }
    Some(ArtworkWithBleed {
        image: CoverImage::from_bgra(result),
        bleed: inset - layout_padding,
    })
}

// Sample native channels without allocating a copy of the crop.
fn resize_artwork_crop(
    decoded: &image::DynamicImage,
    (crop_x, crop_y, crop_w, crop_h): (u32, u32, u32, u32),
    (out_w, out_h): (u32, u32),
    filter: FilterType,
) -> image::RgbImage {
    let crop = (crop_x, crop_y, crop_w, crop_h);
    match decoded {
        image::DynamicImage::ImageRgb8(rgb) => {
            resample::resize_crop(rgb, crop, (out_w, out_h), filter)
        }
        image::DynamicImage::ImageRgba8(rgba) => image::DynamicImage::ImageRgba8(
            resample::resize_crop(rgba, crop, (out_w, out_h), filter),
        )
        .into_rgb8(),
        _ => decoded
            .crop_imm(crop_x, crop_y, crop_w, crop_h)
            .resize_exact(out_w, out_h, filter)
            .into_rgb8(),
    }
}

fn resize_artwork_to_fill(
    decoded: &image::DynamicImage,
    width: u32,
    height: u32,
) -> Cow<'_, image::DynamicImage> {
    let (source_width, source_height) = (decoded.width(), decoded.height());
    if (source_width, source_height) == (width, height) {
        Cow::Borrowed(decoded)
    } else if u64::from(source_width) * u64::from(height)
        == u64::from(source_height) * u64::from(width)
    {
        Cow::Owned(resample::resize_exact(
            decoded,
            (width, height),
            FilterType::Triangle,
        ))
    } else {
        // Cover the target, then trim the longer side evenly.
        let scale = (f64::from(width) / f64::from(source_width))
            .max(f64::from(height) / f64::from(source_height));
        let [scaled_width, scaled_height] = [source_width, source_height]
            .map(|side| (f64::from(side) * scale).round().max(1.) as u32);
        let scaled =
            resample::resize_exact(decoded, (scaled_width, scaled_height), FilterType::Triangle);
        let left = scaled_width.saturating_sub(width) / 2;
        let top = scaled_height.saturating_sub(height) / 2;
        Cow::Owned(scaled.crop_imm(left, top, width, height))
    }
}

/// Decoded pixels shared by the jobs currently baking the same download.
struct DecodedArtwork<'a> {
    image: Arc<OnceLock<Option<image::DynamicImage>>>,
    // The address identifies the download only while its bytes stay borrowed.
    bytes: PhantomData<&'a [u8]>,
}

impl Deref for DecodedArtwork<'_> {
    type Target = image::DynamicImage;

    fn deref(&self) -> &Self::Target {
        self.image.get().unwrap().as_ref().unwrap()
    }
}

/// A cover and its backdrop arrive together. Overlapping bakes wait for one decode,
/// and the pixels are freed with the last of them.
fn decode_remote_artwork(bytes: &[u8]) -> Option<DecodedArtwork<'_>> {
    type Decode = OnceLock<Option<image::DynamicImage>>;
    static ACTIVE: Mutex<Vec<(usize, usize, Weak<Decode>)>> = Mutex::new(Vec::new());

    let (address, length) = (bytes.as_ptr().addr(), bytes.len());
    let image = {
        let mut active = ACTIVE.lock().unwrap();
        active.retain(|(_, _, decode)| decode.strong_count() > 0);
        let shared = active
            .iter()
            .find(|(start, len, _)| (*start, *len) == (address, length))
            .and_then(|(_, _, decode)| decode.upgrade());
        shared.unwrap_or_else(|| {
            let decode = Arc::new(OnceLock::new());
            active.push((address, length, Arc::downgrade(&decode)));
            decode
        })
    };
    image
        .get_or_init(|| decode_remote_image(bytes).map(trim_letterbox))
        .is_some()
        .then_some(DecodedArtwork {
            image,
            bytes: PhantomData,
        })
}

fn trim_letterbox(mut image: image::DynamicImage) -> image::DynamicImage {
    let (top, bottom) = black_bands(&image, true);
    if top != 0 {
        image = image.crop_imm(0, top, image.width(), image.height() - top - bottom);
    }
    let (left, right) = black_bands(&image, false);
    if left != 0 {
        image = image.crop_imm(left, 0, image.width() - left - right, image.height());
    }
    image
}

fn black_bands(image: &image::DynamicImage, horizontal: bool) -> (u32, u32) {
    use image::GenericImageView as _;

    let (width, height) = image.dimensions();
    let (along, across) = if horizontal {
        (height, width)
    } else {
        (width, height)
    };
    if along < 32 || across < 32 {
        return (0, 0);
    }
    let dark_fraction = |line| {
        let samples = across.min(96);
        let dark = (0..samples)
            .filter(|sample| {
                let cross = sample * across / samples;
                let [r, g, b, a] = if horizontal {
                    image.get_pixel(cross, line).0
                } else {
                    image.get_pixel(line, cross).0
                };
                a >= 250 && r.max(g).max(b) <= 16
            })
            .count();
        dark as f32 / samples as f32
    };
    let limit = along / 3;
    let start = (0..limit)
        .take_while(|&line| dark_fraction(line) >= 0.98)
        .count() as u32;
    let end = (0..limit)
        .take_while(|&line| dark_fraction(along - 1 - line) >= 0.98)
        .count() as u32;
    // Paired band edges distinguish padding from a dark area in a photograph.
    if start.min(end) < (along / 50).max(2) || start.max(end) == limit {
        return (0, 0);
    }

    // Resampling and compression can soften the transition from padding to artwork.
    let transition = (along / 50).max(2);
    let start =
        (start..=(start + transition).min(limit - 1)).find(|&line| dark_fraction(line) <= 0.85);
    let end = (end..=(end + transition).min(limit - 1))
        .find(|&line| dark_fraction(along - 1 - line) <= 0.85);
    match (start, end) {
        (Some(start), Some(end)) if start.abs_diff(end) <= (along / 20).max(2) => (start, end),
        _ => (0, 0),
    }
}

fn decode_remote_image(bytes: &[u8]) -> Option<image::DynamicImage> {
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(128 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().ok()
}

// 2× Retina for the 236pt hero cover.
const COVER_SIZE: u32 = 480;

struct SquircleMask {
    alpha: Vec<u8>,
    shade: Arc<RenderImage>,
}

type Masks = std::collections::HashMap<(u32, u32), Arc<OnceLock<Arc<SquircleMask>>>>;

/// Trimmed artwork comes in arbitrary shapes, so idle masks only stay within a budget.
fn release_unused_masks(masks: &mut Masks) {
    const MASK_BUDGET: usize = 16 * 1024 * 1024;
    let bytes: usize = masks
        .values()
        .filter_map(|slot| Some(slot.get()?.alpha.len() * 5))
        .sum();
    if bytes > MASK_BUDGET {
        masks.retain(|_, slot| {
            slot.get().is_none_or(|mask| {
                Arc::strong_count(mask) > 1 || Arc::strong_count(&mask.shade) > 1
            })
        });
    }
}

fn squircle_mask((width, height): (u32, u32)) -> Arc<SquircleMask> {
    static MASKS: OnceLock<Mutex<Masks>> = OnceLock::new();
    let slot = {
        let mut masks = MASKS.get_or_init(Mutex::default).lock().unwrap();
        if let Some(slot) = masks.get(&(width, height)) {
            if let Some(mask) = slot.get() {
                return mask.clone();
            }
            slot.clone()
        } else {
            release_unused_masks(&mut masks);
            masks.entry((width, height)).or_default().clone()
        }
    };
    // Share a single build per size while allowing other sizes to build concurrently.
    slot.get_or_init(|| {
        let w = width as usize;
        let h = height as usize;
        let area = w * h;
        let mut alpha = vec![255u8; area];
        let mut shade = vec![0u8; area * 4];

        let half_width = width as f32 * 0.5;
        let half_height = height as f32 * 0.5;
        let radius = width.min(height) as f32 * ARTWORK_CORNER_FRACTION;
        let shape = ContinuousRect::new(half_width, half_height, radius);
        let inner_x = (half_width - radius - 2.0).max(0.0);
        let inner_y = (half_height - radius - 2.0).max(0.0);
        let safe_x = (half_width - 2.0).max(0.0);
        let safe_y = (half_height - 2.0).max(0.0);
        let half_w = w.div_ceil(2);
        let half_h = h.div_ceil(2);

        for y in 0..half_h {
            let py = y as f32 + 0.5 - half_height;
            let abs_py = py.abs();
            let my = h - 1 - y;
            let row = y * w;
            let mrow = my * w;
            for x in 0..half_w {
                let px = x as f32 + 0.5 - half_width;
                let abs_px = px.abs();
                if (abs_px <= inner_x && abs_py <= safe_y)
                    || (abs_py <= inner_y && abs_px <= safe_x)
                {
                    continue;
                }
                let (distance, _, _) = shape.distance_and_normal(px, py);
                let coverage = ((0.5 - distance / 1.2).clamp(0.0, 1.0) * 255.0).round() as u8;
                let mx = w - 1 - x;
                alpha[row + x] = coverage;
                alpha[row + mx] = coverage;
                alpha[mrow + x] = coverage;
                alpha[mrow + mx] = coverage;
            }
        }

        // Black is identical in RGBA and GPUI's BGRA layout.
        for (pixel, &a) in shade.as_chunks_mut::<4>().0.iter_mut().zip(&alpha) {
            pixel[3] = a;
        }
        let shade = image::RgbaImage::from_raw(width, height, shade)
            .expect("shade buffer matches mask dimensions");
        Arc::new(SquircleMask {
            alpha,
            shade: Arc::new(RenderImage::new([image::Frame::new(shade)])),
        })
    })
    .clone()
}

/// Masks cover artwork with a shared antialiased squircle.
fn bake_squircle_cover(decoded: &image::DynamicImage, size: u32) -> CoverArt {
    let rgb = match decoded.as_rgb8() {
        Some(rgb) if rgb.dimensions() == (size, size) => Cow::Borrowed(rgb),
        _ if decoded.width() == size && decoded.height() == size => Cow::Owned(decoded.to_rgb8()),
        _ if size <= 144 => Cow::Owned(decoded.thumbnail_exact(size, size).into_rgb8()),
        _ => Cow::Owned(
            resample::resize_exact(decoded, (size, size), FilterType::Triangle).into_rgb8(),
        ),
    };
    let mask = squircle_mask((size, size));
    let mut bgra_raw = vec![0u8; (size as usize) * (size as usize) * 4];
    for ((src, dst), &alpha) in rgb
        .as_raw()
        .as_chunks::<3>()
        .0
        .iter()
        .zip(bgra_raw.as_chunks_mut::<4>().0.iter_mut())
        .zip(&mask.alpha)
    {
        // Transparent corners stay zeroed. A mask keeps the loop free of branches.
        let covered = if alpha == 0 { 0 } else { 255 };
        *dst = [src[2] & covered, src[1] & covered, src[0] & covered, alpha];
    }
    let bgra =
        image::RgbaImage::from_raw(size, size, bgra_raw).expect("cover buffer matches dimensions");
    let waveform_gradient = extract_waveform_gradient_rgb(&rgb, true);

    CoverArt {
        image: CoverImage::from_bgra(bgra),
        shade: mask.shade.clone(),
        waveform_gradient,
    }
}

/// Interleaved Gradient Noise (Jorge Jimenez) normalized to [-0.45, +0.45] LSB.
/// Eliminates 8-bit dark-mode gradient banding without regular Bayer moire under
/// Retina scaling or low-resolution random blotches.
#[inline]
fn ign_dither(x: usize, y: usize) -> f32 {
    let v = (52.982_918 * ((x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract())).fract();
    (v - 0.5) * 0.9
}

/// Builds the atmospheric colors sampled from the actual album cover.
pub fn generate_ambient_backdrop(
    collection_id: &str,
    palette: ArtworkPalette,
    dark: bool,
) -> BackdropAsset {
    let Some(decoded) = decode_bundled_cover(collection_id) else {
        return generate_fallback_backdrop(palette, dark);
    };
    artwork_backdrop(&decoded, dark)
}

fn artwork_backdrop(decoded: &image::DynamicImage, dark: bool) -> BackdropAsset {
    grade_backdrop(
        &blurred_backdrop_field(decoded),
        &waveform_field(decoded),
        dark,
    )
}

fn artwork_backdrops(decoded: &image::DynamicImage) -> [BackdropAsset; 2] {
    let field = blurred_backdrop_field(decoded);
    let waveform = waveform_field(decoded);
    [true, false].map(|dark| grade_backdrop(&field, &waveform, dark))
}

const BACKDROP_WIDTH: usize = 96;
const BACKDROP_HEIGHT: usize = 60;

fn blurred_backdrop_field(decoded: &image::DynamicImage) -> Vec<[f32; 3]> {
    // Blur heavily in full floating-point at compact optical resolution so
    // high-contrast cover details dissolve into a broad, cohesive color wash
    // rather than patchy blobs.
    let (blur_w, blur_h) = (BACKDROP_WIDTH, BACKDROP_HEIGHT);
    let small = resample::resize_exact(
        decoded,
        (blur_w as u32, blur_h as u32),
        FilterType::Triangle,
    )
    .into_rgb8();

    let mut rgb: Vec<_> = small.pixels().map(|px| px.0.map(f32::from)).collect();
    blur_field(&mut rgb, (blur_w, blur_h), (24, 16), 6);
    rgb
}

fn grade_backdrop(rgb: &[[f32; 3]], waveform: &[[f32; 3]], dark: bool) -> BackdropAsset {
    let (blur_w, blur_h) = (BACKDROP_WIDTH, BACKDROP_HEIGHT);
    let base = if dark {
        [12.0_f32, 12.0, 14.0]
    } else {
        [244.0_f32, 242.0, 238.0]
    };

    // Keep compact graded RGB field for Liquid Glass Snell backdrop sampling
    let graded_rgb: Vec<_> = rgb
        .iter()
        .zip(backdrop_mix(dark))
        .map(|(&color, &mix)| {
            grade_backdrop_pixel(color, base, mix).map(|channel| (channel / 255.0).clamp(0.0, 1.0))
        })
        .collect();

    // Extract 6-column 2D spatial color gradient directly from the blurred album cover
    // (preserving left-to-right and top-to-bottom cover color geography like Alcove).
    let waveform_gradient = waveform_gradient(waveform, dark);

    // Derive clean top & bottom stops for a native GPU linear_gradient background
    // (full Retina resolution, native shader dithering, zero PNG stretch artifacts).
    let sample_stop = |u: f32, v: f32| -> Hsla {
        let c = bicubic_sample(&graded_rgb, blur_w, blur_h, u, v);
        Rgba {
            r: c[0],
            g: c[1],
            b: c[2],
            a: 1.0,
        }
        .into()
    };
    let gradient_top = sample_stop(0.32, 0.16);
    let gradient_bottom = sample_stop(0.68, 0.88);
    let artwork_tones =
        [(blur_w / 3, blur_h / 6), (blur_w * 2 / 3, blur_h * 7 / 8)].map(|(x, y)| {
            let [r, g, b] = rgb[y * blur_w + x];
            Rgba {
                r: r / 255.0,
                g: g / 255.0,
                b: b / 255.0,
                a: 1.0,
            }
            .into()
        });

    BackdropAsset {
        id: BackdropAsset::color_field_id(blur_w, blur_h, &graded_rgb),
        width: blur_w,
        height: blur_h,
        rgb: Arc::new(graded_rgb),
        gradient_top,
        gradient_bottom,
        artwork_tones,
        waveform_gradient,
    }
}

const WAVEFORM_WIDTH: usize = 24;
const WAVEFORM_HEIGHT: usize = 15;

fn extract_waveform_gradient(decoded: &image::DynamicImage, dark: bool) -> [(Hsla, Hsla); 6] {
    waveform_gradient(&waveform_field(decoded), dark)
}

fn extract_waveform_gradient_rgb(rgb: &image::RgbImage, dark: bool) -> [(Hsla, Hsla); 6] {
    let small = resample::resize_crop(
        rgb,
        waveform_crop(rgb.dimensions()),
        (WAVEFORM_WIDTH as u32, WAVEFORM_HEIGHT as u32),
        FilterType::Triangle,
    );
    waveform_gradient(&blurred_waveform(&small), dark)
}

fn waveform_field(decoded: &image::DynamicImage) -> Vec<[f32; 3]> {
    blurred_waveform(&resize_artwork_crop(
        decoded,
        waveform_crop((decoded.width(), decoded.height())),
        (WAVEFORM_WIDTH as u32, WAVEFORM_HEIGHT as u32),
        FilterType::Triangle,
    ))
}

// Aspect-fill center crop (24x15, matching the waveform's ~1.6:1 horizontal frame)
// just like Alcove's masked artwork layer: naturally crops out top title text
// (e.g. Secret of Us) and extreme bottom corner borders (e.g. Angel).
fn waveform_crop((width, height): (u32, u32)) -> resample::Crop {
    let crop_height = ((width as f32 * WAVEFORM_HEIGHT as f32) / WAVEFORM_WIDTH as f32)
        .round()
        .clamp(1.0, height as f32) as u32;
    (0, (height - crop_height) / 2, width, crop_height)
}

fn blurred_waveform(small: &image::RgbImage) -> Vec<[f32; 3]> {
    let mut grid: Vec<_> = small
        .pixels()
        .map(|px| px.0.map(|channel| f32::from(channel) / 255.0))
        .collect();
    // Smooth cover blur (3 passes of r=5 on 24x15): dissolves dark silhouettes
    // cleanly while preserving each cover's real 2D spatial gradient.
    blur_field(&mut grid, (WAVEFORM_WIDTH, WAVEFORM_HEIGHT), (5, 5), 3);
    grid
}

fn waveform_gradient(grid: &[[f32; 3]], dark: bool) -> [(Hsla, Hsla); 6] {
    let (gw, gh) = (WAVEFORM_WIDTH, WAVEFORM_HEIGHT);
    // Single album-level exposure gain anchored to Alcove's exact measured mean
    // luminance (~0.42 across Angel 0.40, Found Heaven 0.42, Secret of Us 0.43),
    // preserving full 2D spatial contrast across all 6 bars and top-to-bottom.
    let mean_luma = (grid
        .iter()
        .map(|px| 0.2126 * px[0] + 0.7152 * px[1] + 0.0722 * px[2])
        .sum::<f32>()
        / grid.len() as f32)
        .max(0.10);
    let target_mean = if dark { 0.42_f32 } else { 0.36_f32 };
    let exposure = (target_mean / mean_luma).clamp(0.65, 1.85);

    let sample_toned = |u: f32, v: f32| -> Hsla {
        let raw = bicubic_sample(grid, gw, gh, u, v);
        let mut c = [raw[0] * exposure, raw[1] * exposure, raw[2] * exposure];
        // Hue-preserving soft shoulder so bright/high-key covers never clip or shift hue.
        let peak = c[0].max(c[1]).max(c[2]);
        if peak > 0.90 {
            let compressed = 0.90 + (peak - 0.90) / (1.0 + (peak - 0.90) * 5.0);
            let scale = compressed.min(0.96) / peak;
            for ch in &mut c {
                *ch *= scale;
            }
        }

        // Restrained vibrancy lift (+20%) matching Alcove's warm, non-neon glow.
        let luma = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        for ch in &mut c {
            *ch = (luma + (*ch - luma) * 1.20).clamp(0.0, 1.0);
        }

        // Gentle dark floor so deep night covers stay legible without erasing gradients.
        let luma2 = 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let floor = if dark { 0.24_f32 } else { 0.18_f32 };
        if luma2 < floor && luma2 > 1e-4 {
            let lift = (floor + (luma2 - floor) * 0.45) / luma2;
            for ch in &mut c {
                *ch = (*ch * lift).clamp(0.0, 1.0);
            }
        } else if luma2 <= 1e-4 {
            c = if dark {
                [0.36, 0.36, 0.38]
            } else {
                [0.28, 0.28, 0.30]
            };
        }

        Rgba {
            r: c[0],
            g: c[1],
            b: c[2],
            a: 1.0,
        }
        .into()
    };

    std::array::from_fn(|i| {
        let u = 0.18 + (i as f32 / 5.0) * 0.68;
        (sample_toned(u, 0.14), sample_toned(u, 0.86))
    })
}

fn grade_backdrop_pixel(mut color: [f32; 3], base: [f32; 3], mix: f32) -> [f32; 3] {
    let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
    for c in &mut color {
        *c = (luma + (*c - luma) * 1.22).clamp(0.0, 255.0);
    }
    [
        lerp(base[0], color[0], mix),
        lerp(base[1], color[1], mix),
        lerp(base[2], color[2], mix),
    ]
}

/// How much artwork color each backdrop pixel keeps over the canvas.
fn backdrop_mix(dark: bool) -> &'static [f32] {
    static MIX: [OnceLock<Vec<f32>>; 2] = [const { OnceLock::new() }; 2];
    MIX[usize::from(dark)].get_or_init(|| {
        (0..BACKDROP_HEIGHT)
            .flat_map(|y| (0..BACKDROP_WIDTH).map(move |x| (x, y)))
            .map(|(x, y)| {
                let nx = x as f32 / (BACKDROP_WIDTH - 1) as f32;
                let ny = y as f32 / (BACKDROP_HEIGHT - 1) as f32;
                let vertical_calm = (1.0 - ny * 0.56).clamp(0.28, 1.0);
                let hero_boost =
                    1.0 + smooth_falloff(((nx - 0.34) * 1.1).hypot(ny - 0.24), 0.72) * 0.35;
                if dark {
                    (0.28 * vertical_calm * hero_boost).clamp(0.08, 0.42)
                } else {
                    (0.16 * vertical_calm * hero_boost).clamp(0.04, 0.24)
                }
            })
            .collect()
    })
}

fn generate_fallback_backdrop(palette: ArtworkPalette, dark: bool) -> BackdropAsset {
    let width: usize = BACKDROP_WIDTH;
    let height: usize = BACKDROP_HEIGHT;
    let mut graded_rgb = vec![[0.0_f32; 3]; width * height];
    let base = if dark {
        [13.0_f32, 13.0, 15.0]
    } else {
        [244.0_f32, 242.0, 238.0]
    };
    let dom = palette.dominant_rgb.map(f32::from);
    let sec = palette.secondary_rgb.map(f32::from);

    for y in 0..height {
        let ny = y as f32 / (height - 1) as f32;
        for x in 0..width {
            let nx = x as f32 / (width - 1) as f32;
            let w1 = smooth_falloff(((nx - 0.32) * 1.1).hypot(ny - 0.22), 0.78);
            let w2 = smooth_falloff(((nx - 0.78) * 1.1).hypot(ny - 0.30), 0.80);
            let calm = (1.0 - ny * 0.5).clamp(0.3, 1.0);
            let mut out = [0.0_f32; 3];
            for c in 0..3 {
                let mut v = lerp(base[c], dom[c], w1 * calm * if dark { 0.30 } else { 0.16 });
                v = lerp(v, sec[c], w2 * calm * if dark { 0.22 } else { 0.12 });
                out[c] = (v / 255.0).clamp(0.0, 1.0);
            }
            graded_rgb[y * width + x] = out;
        }
    }

    let fallback_stop = |rgb: [f32; 3]| -> Hsla {
        Rgba {
            r: (rgb[0] / 255.0).clamp(0.0, 1.0),
            g: (rgb[1] / 255.0).clamp(0.0, 1.0),
            b: (rgb[2] / 255.0).clamp(0.0, 1.0),
            a: 1.0,
        }
        .into()
    };
    let top_fb = fallback_stop(dom);
    let bot_fb = fallback_stop(sec);
    let sample_fb = |u: f32, v: f32| -> Hsla {
        let c = bicubic_sample(&graded_rgb, width, height, u, v);
        Rgba {
            r: c[0],
            g: c[1],
            b: c[2],
            a: 1.0,
        }
        .into()
    };

    let gradient_top = sample_fb(0.32, 0.16);
    let gradient_bottom = sample_fb(0.68, 0.88);

    BackdropAsset {
        id: BackdropAsset::color_field_id(width, height, &graded_rgb),
        width,
        height,
        rgb: Arc::new(graded_rgb),
        gradient_top,
        gradient_bottom,
        artwork_tones: [top_fb, bot_fb],
        waveform_gradient: [(top_fb, bot_fb); 6],
    }
}

fn bicubic_sample(src: &[[f32; 3]], w: usize, h: usize, u: f32, v: f32) -> [f32; 3] {
    let fx = u.clamp(0.0, 1.0) * (w - 1) as f32;
    let fy = v.clamp(0.0, 1.0) * (h - 1) as f32;
    let ix = fx.floor() as isize;
    let iy = fy.floor() as isize;
    let tx = fx - ix as f32;
    let ty = fy - iy as f32;

    let mut rows = [[0.0_f32; 3]; 4];
    for (r_idx, dy) in (-1..=2).enumerate() {
        let sy = (iy + dy).clamp(0, (h - 1) as isize) as usize;
        let p0 = src[sy * w + (ix - 1).clamp(0, (w - 1) as isize) as usize];
        let p1 = src[sy * w + ix.clamp(0, (w - 1) as isize) as usize];
        let p2 = src[sy * w + (ix + 1).clamp(0, (w - 1) as isize) as usize];
        let p3 = src[sy * w + (ix + 2).clamp(0, (w - 1) as isize) as usize];
        for c in 0..3 {
            rows[r_idx][c] = catmull_rom(p0[c], p1[c], p2[c], p3[c], tx);
        }
    }

    let mut out = [0.0_f32; 3];
    for c in 0..3 {
        out[c] = catmull_rom(rows[0][c], rows[1][c], rows[2][c], rows[3][c], ty).clamp(0.0, 1.0);
    }
    out
}

fn catmull_rom(p0: f32, p1: f32, p2: f32, p3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let t3 = t2 * t;
    0.5 * ((2.0 * p1)
        + (-p0 + p2) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t2
        + (-p0 + 3.0 * p1 - 3.0 * p2 + p3) * t3)
}

fn blur_field(
    field: &mut [[f32; 3]],
    (width, height): (usize, usize),
    (horizontal_radius, vertical_radius): (usize, usize),
    passes: usize,
) {
    let mut scratch = vec![[0.; 3]; field.len()];
    for _ in 0..passes {
        box_blur_lines(
            field,
            &mut scratch,
            height,
            width,
            width,
            1,
            horizontal_radius,
        );
        box_blur_lines(&scratch, field, width, height, 1, width, vertical_radius);
    }
}

fn box_blur_lines(
    src: &[[f32; 3]],
    dst: &mut [[f32; 3]],
    lines: usize,
    length: usize,
    line_stride: usize,
    pixel_stride: usize,
    radius: usize,
) {
    let inv = 1. / (2 * radius + 1) as f64;
    for line in 0..lines {
        let offset = line * line_stride;
        let sample =
            |index: usize| src[offset + index.min(length - 1) * pixel_stride].map(f64::from);
        let mut sum = sample(0).map(|channel| channel * radius as f64);
        for index in 0..=radius {
            let pixel = sample(index);
            for channel in 0..3 {
                sum[channel] += pixel[channel];
            }
        }
        // Slide the box window by one pixel while repeating the edge samples.
        for index in 0..length {
            dst[offset + index * pixel_stride] = sum.map(|channel| (channel * inv) as f32);
            let leaving = sample(index.saturating_sub(radius));
            let entering = sample(index + radius + 1);
            for channel in 0..3 {
                sum[channel] += entering[channel] - leaving[channel];
            }
        }
    }
}

fn smooth_falloff(distance: f32, radius: f32) -> f32 {
    let t = (1.0 - distance / radius).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let mut png = Vec::with_capacity(rgba.len());
    PngEncoder::new_with_quality(&mut png, CompressionType::Uncompressed, PngFilter::NoFilter)
        .write_image(rgba, width, height, ExtendedColorType::Rgba8)
        .expect("valid RGBA dimensions and an in-memory output buffer");
    png
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::{Image, ImageFormat};

    #[test]
    fn fullscreen_spill_preserves_local_color_and_feathers_its_bounds() {
        let diffuse = image::RgbaImage::from_fn(256, 256, |_, y| {
            image::Rgba(if y < 128 {
                [44, 32, 210, 255]
            } else {
                [211, 94, 29, 255]
            })
        });
        let atmosphere = artwork_atmosphere(&diffuse, 1., 144, None);
        let field = atmosphere.spill.0.image.as_bytes(0).unwrap();
        let size = atmosphere.spill.size().width.0 as usize;
        let pixel = |x, y| -> [u8; 4] {
            let start = (y * size + x) * 4;
            field[start..start + 4].try_into().unwrap()
        };
        let [blue_top, _, red_top, top_alpha] = pixel(size * 2 / 3, size / 4);
        let [blue_bottom, _, red_bottom, bottom_alpha] = pixel(size * 2 / 3, size * 2 / 3);
        assert!(atmosphere.tones.iter().all(|tone| tone.l > 0.15));
        assert!(red_top > blue_top.saturating_add(100));
        assert!(blue_bottom > red_bottom.saturating_add(100));
        assert!(top_alpha > bottom_alpha && bottom_alpha > 0);
        assert_eq!(pixel(size - 1, size / 4)[3], 0);
        assert_eq!(pixel(size / 4, size - 1)[3], 0);
    }

    #[test]
    fn fullscreen_spill_is_registered_to_the_cover_in_the_feather() {
        let diffuse =
            image::RgbaImage::from_fn(256, 256, |x, y| image::Rgba([y as u8, 0, x as u8, 255]));
        let atmosphere = artwork_atmosphere(&diffuse, 1., 144, None);
        let side = atmosphere.spill.size().width.0 as usize;
        let x = (0.80 / FULLSCREEN_SPILL_WIDTH * (side - 1) as f32).round() as usize;
        let y = (0.42 / FULLSCREEN_SPILL_HEIGHT * (side - 1) as f32).round() as usize;
        let pixels = atmosphere.spill.0.image.as_bytes(0).unwrap();
        let offset = (y * side + x) * 4;
        assert!(pixels[offset].abs_diff(107) <= 2);
        assert!(pixels[offset + 2].abs_diff(204) <= 2);
        assert!(pixels[offset + 3] > 240);
    }

    #[test]
    fn artist_spill_reaches_transparency_before_the_stage_clips_it() {
        let framing = HeroFraming {
            aspect: 2.,
            scrim: gpui_kit::hsla(0., 0., 0., 0.8),
        };
        let source = image::RgbaImage::from_pixel(320, 160, image::Rgba([220, 150, 80, 255]));
        let poster = CoverImage::from_bgra(source.clone());
        for frame in [framing.poster(&poster), framing.bake(source)] {
            assert_eq!(frame.backdrop.spill_width, 1.);
            for layer in [&frame.image, &frame.backdrop.spill] {
                let width = layer.size().width.0 as usize;
                let bytes = layer.render_image().as_bytes(0).unwrap();
                for row in bytes.chunks_exact(width * 4) {
                    assert_eq!(row[width * 4 - 1], 0);
                    assert!(row[(width - 1) * 4 - 1] <= 1);
                }
                let alpha = |x: usize| bytes[x * 4 + 3];
                assert_eq!(alpha(width / 2), 255);
                assert!((1..255).contains(&alpha(width * 9 / 10)));
            }
        }
    }

    #[test]
    fn artist_window_border_preserves_detail_and_bottom_fade() {
        let framing = HeroFraming {
            aspect: 2.,
            scrim: gpui_kit::hsla(0., 0., 0., 0.8),
        };
        let source = image::RgbaImage::from_fn(320, 160, |x, _| {
            image::Rgba([if x % 2 == 0 { 255 } else { 0 }, 80, 150, 255])
        });
        let poster = CoverImage::from_bgra(source.clone());
        for frame in [framing.poster(&poster), framing.bake(source)] {
            let sharp = frame.window_edge.as_ref().unwrap();
            let bytes = sharp.render_image().as_bytes(0).unwrap();
            assert_eq!(
                &bytes[78 * 4..80 * 4],
                &[255, 80, 150, 255, 0, 80, 150, 255]
            );
            for layer in [sharp, frame.backdrop.window_spill.as_ref().unwrap()] {
                let width = layer.size().width.0 as usize;
                let pixels = layer.render_image().as_bytes(0).unwrap();
                assert_eq!(pixels[width * 4 - 1], 255);
                assert_eq!(pixels.last(), Some(&0));
            }
        }
    }

    #[test]
    fn artist_edge_interpolates_on_the_same_frame_without_doubling_the_bottom_fade() {
        let frame = HeroFraming {
            aspect: 2.,
            scrim: gpui_kit::hsla(0., 0., 0., 0.8),
        }
        .bake(image::RgbaImage::from_pixel(
            320,
            160,
            image::Rgba([20, 90, 180, 255]),
        ));
        let edge = frame
            .window_edge
            .as_ref()
            .unwrap()
            .render_image()
            .as_bytes(0)
            .unwrap();
        let base = frame.image.render_image().as_bytes(0).unwrap();
        for y in 0..160 {
            let target = f32::from(base[y * 320 * 4 + 3]);
            for x in 0..80 {
                let under = f32::from(base[(y * 320 + 240 + x) * 4 + 3]);
                let over = f32::from(edge[(y * 80 + x) * 4 + 3]);
                for progress in [0., 0.25, 0.75, 0.5, 1.] {
                    let composed = under + over * (1. - progress) * (1. - under / 255.);
                    assert!((composed - lerp(target, under, progress)).abs() <= 1.);
                }
            }
        }
    }

    #[test]
    fn artist_frame_keeps_the_top_of_square_and_portrait_photos() {
        let framing = HeroFraming {
            aspect: 2.,
            scrim: gpui_kit::hsla(0., 0., 0., 0.),
        };
        for height in [200, 300] {
            let source =
                image::RgbaImage::from_fn(200, height, |_, y| image::Rgba([y as u8, 0, 0, 255]));
            let frame = framing.poster(&CoverImage::from_bgra(source));
            let pixels = frame.image.render_image().as_bytes(0).unwrap();
            assert_eq!(pixels.len(), 200 * 100 * 4);
            assert_eq!(pixels[0], 0);
            assert_eq!(pixels[40 * 200 * 4], 40);
        }
    }

    #[test]
    fn square_artist_photo_keeps_faces_lit_and_shades_the_title() {
        let frame = HeroFraming {
            aspect: 1.6,
            scrim: gpui_kit::hsla(0., 0., 0., 0.82),
        }
        .bake(image::RgbaImage::from_pixel(
            320,
            320,
            image::Rgba([200, 200, 200, 255]),
        ));
        let pixels = frame.image.render_image().as_bytes(0).unwrap();
        let left = |y: usize| pixels[4 * (y * 320 + 32)];
        assert_eq!(left(80), 200);
        assert!(left(130) < 60);
    }

    #[test]
    fn artist_frame_crops_before_feathering_and_tracks_live_color() {
        let framing = HeroFraming {
            aspect: 2.,
            scrim: gpui_kit::hsla(0., 0., 0., 0.),
        };
        let frame = |color| {
            framing.bake(image::RgbaImage::from_fn(200, 160, |_, y| {
                image::Rgba(if (30..130).contains(&y) {
                    color
                } else {
                    [0, 255, 0, 255]
                })
            }))
        };
        let red = frame([0, 0, 255, 255]);
        let blue = frame([255, 0, 0, 255]);
        assert_ne!(red.backdrop.tones, blue.backdrop.tones);
        let bytes = red.image.render_image().as_bytes(0).unwrap();
        assert_eq!(bytes.len(), 200 * 100 * 4);
        let alpha = |x: usize, y: usize| bytes[(y * 200 + x) * 4 + 3];
        assert_eq!(&bytes[..4], &[0, 0, 255, 255]);
        assert_eq!(alpha(100, 60), 255);
        assert!((1..255).contains(&alpha(100, 85)));
        assert!((1..255).contains(&alpha(180, 0)));
        assert_eq!(alpha(0, 99), 0);
        assert_eq!(alpha(199, 0), 0);
    }

    #[test]
    fn fullscreen_motion_fades_as_one_image_with_continuous_alpha() {
        let source = image::RgbaImage::from_fn(256, 256, |x, _| {
            image::Rgba([if x % 2 == 0 { 0 } else { 255 }, 90, 120, 255])
        });
        let cover = bake_fullscreen_motion(source, false);
        assert_eq!(cover.image.size().width.0, 256);
        let pixels = cover.image.0.image.as_bytes(0).unwrap();
        assert_eq!(&pixels[0..8], &[0, 90, 120, 255, 255, 90, 120, 255]);
        let alpha = |x: usize, y: usize| pixels[(256 * y + x) * 4 + 3];
        // The blur starts here while the combined image is still fully opaque.
        assert!((196..=199).all(|x| alpha(x, 40) == 255));
        assert!((177..=179).all(|y| alpha(40, y) == 255));
        assert_eq!(alpha(255, 0), 0);
        assert_eq!(alpha(0, 255), 0);
    }

    #[test]
    fn fullscreen_artwork_only_softens_the_right_and_bottom_edges() {
        let source = image::RgbaImage::from_fn(1024, 1024, |x, _| {
            image::Rgba([if x % 2 == 0 { 0 } else { 255 }, 90, 120, 255])
        });
        let artwork = bake_fullscreen_artwork(&source.into()).image;
        let side = artwork.size().width.0 as usize;
        let pixels = artwork.0.image.as_bytes(0).unwrap();
        let channel = |x: usize, y: usize, c: usize| pixels[(y * side + x) * 4 + c];
        let alpha = |x, y| channel(x, y, 3);
        let contrast = |x, y| channel(x, y, 2).abs_diff(channel(x + 1, y, 2));
        assert_eq!(alpha(0, 0), 255);
        assert_eq!(alpha(side / 3, 0), 255);
        assert_eq!(alpha(0, side / 3), 255);
        assert_eq!(alpha(side - 1, 0), 0);
        assert_eq!(alpha(0, side - 1), 0);
        assert_eq!(contrast(200, 0), 255);
        assert_eq!(contrast(side * 76 / 100, side / 3), 255);
        assert!(contrast(795, 0) > contrast(920, 0));
        assert_eq!(contrast(0, 200), 255);
        assert!((64..192).contains(&alpha(920, 0)));
        assert_eq!(alpha(920, 0), alpha(920, 400));
        assert_eq!(contrast(920, 0), contrast(920, 400));
        assert!(contrast(950, 0) < 64);
        assert!(contrast(0, 950) < 64);
    }

    #[test]
    fn fullscreen_exposure_follows_the_photo_across_the_same_row() {
        let cover = load_fullscreen_artwork("older").unwrap();
        let exposure = cover.exposure.unwrap();
        let pixels = exposure.dark.render_image().as_bytes(0).unwrap();
        let row = &pixels[44 * 64 * 4..45 * 64 * 4];
        let alphas = row.as_chunks::<4>().0.iter().take(56).map(|pixel| pixel[3]);
        let low = alphas.clone().min().unwrap();
        let high = alphas.max().unwrap();
        assert!(low < 15 && high > 50, "Older row alpha range {low}..{high}");
    }

    #[test]
    fn fullscreen_exposure_preserves_the_top_and_only_adjusts_competing_tones() {
        let samples = image::RgbaImage::from_fn(64, 64, |x, _| {
            let value = if x < 32 { 0 } else { 255 };
            image::Rgba([value, value, value, 255])
        });
        let exposure = FullscreenExposure::new(&samples);
        for (layer, clear, adjusted) in [(&exposure.dark, 12, 48), (&exposure.light, 48, 12)] {
            let bytes = layer.render_image().as_bytes(0).unwrap();
            let alpha = |x: usize, y: usize| bytes[(y * 64 + x) * 4 + 3];
            assert_eq!(alpha(clear, 44), 0);
            assert_eq!(alpha(adjusted, 12), 0);
            assert!((90..110).contains(&alpha(adjusted, 44)));
            assert_eq!(alpha(adjusted, 63), 0);
            assert_eq!(alpha(63, 44), 0);
        }
    }

    #[test]
    fn fullscreen_portrait_keeps_its_right_edge_and_feathers_the_bottom() {
        let pixels = image::RgbaImage::from_pixel(256, 256, image::Rgba([60, 130, 170, 255]));
        let [landscape, portrait] =
            [false, true].map(|portrait| bake_fullscreen_motion(pixels.clone(), portrait));
        let alpha = |image: &CoverImage, x: usize, y: usize| {
            image.render_image().as_bytes(0).unwrap()[(y * 256 + x) * 4 + 3]
        };
        assert_eq!(alpha(&landscape.image, 255, 0), 0);
        assert_eq!(alpha(&portrait.portrait, 255, 0), 255);
        assert_eq!(alpha(&portrait.portrait, 0, 255), 0);
    }

    #[test]
    fn artwork_removes_paired_black_bars_without_changing_dark_images() {
        let content = image::Rgb([170, 61, 35]);
        let horizontal = image::RgbImage::from_fn(120, 120, |_, y| {
            if (26..94).contains(&y) {
                content
            } else {
                image::Rgb([2, 2, 2])
            }
        });
        let vertical = image::imageops::rotate90(&horizontal);
        let trimmed = trim_letterbox(horizontal.into()).into_rgb8();
        assert_eq!(trimmed.dimensions(), (120, 68));
        assert!(trimmed.pixels().all(|pixel| *pixel == content));
        assert_eq!(
            trim_letterbox(vertical.into()).into_rgb8().dimensions(),
            (68, 120)
        );

        let dark = image::RgbImage::from_pixel(120, 120, image::Rgb([4, 4, 4]));
        assert_eq!(trim_letterbox(dark.clone().into()).into_rgb8(), dark);
    }

    #[test]
    fn artwork_trims_resampled_black_bar_edges() {
        let content = image::Rgb([170, 61, 35]);
        let source = image::RgbImage::from_fn(240, 240, |x, y| match y {
            52..=187 => content,
            48 | 191 if x < 24 => image::Rgb([22, 17, 10]),
            _ => image::Rgb([2, 2, 2]),
        });
        let trimmed = trim_letterbox(source.into()).into_rgb8();
        assert_eq!(trimmed.dimensions(), (240, 136));
        assert!(trimmed.pixels().all(|pixel| *pixel == content));
    }

    #[test]
    fn natural_cards_keep_the_full_visible_artwork() {
        let source = image::RgbImage::from_fn(160, 160, |x, y| match (x, y) {
            (_, 35..=124) if x < 80 => image::Rgb([170, 61, 35]),
            (_, 35..=124) => image::Rgb([40, 110, 200]),
            _ => image::Rgb([0, 0, 0]),
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        source
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        let art = bake_remote_card(bytes.get_ref(), CardArtworkSize::Natural(128)).unwrap();
        let size = art.image.size();
        assert_eq!((size.width.0, size.height.0), (128, 72));
        let pixels = art.image.render_image().as_bytes(0).unwrap();
        let color = |x: usize| &pixels[(36 * 128 + x) * 4..][..3];
        assert_eq!(color(0), [35, 61, 170]);
        assert_eq!(color(127), [200, 110, 40]);
    }

    #[test]
    fn rolling_blur_repeats_edge_pixels_in_both_directions() {
        let input = [[0.; 3], [3.; 3]];
        let expected = [[1.; 3], [2.; 3]];
        let mut output = [[0.; 3]; 2];
        box_blur_lines(&input, &mut output, 1, 2, 2, 1, 1);
        assert_eq!(output, expected);
        box_blur_lines(&input, &mut output, 1, 2, 1, 1, 1);
        assert_eq!(output, expected);
    }

    #[test]
    fn downloaded_playlist_art_drives_the_backdrop_in_both_appearances() {
        let [dark, light] = bake_remote_backdrops(LATE_NIGHT_DRIVE_COVER).unwrap();
        let palette = ArtworkPalette::default();

        assert_eq!(
            dark.id,
            generate_ambient_backdrop("late-night-drive", palette, true).id
        );
        assert_eq!(
            light.id,
            generate_ambient_backdrop("late-night-drive", palette, false).id
        );
        assert_ne!(dark.id, light.id);
        assert_ne!(
            dark.id,
            generate_ambient_backdrop("angel", palette, true).id
        );
    }

    fn cover_rgba(cover: &CoverImage, width: u32, height: u32) -> image::RgbaImage {
        let mut rgba = cover.0.image.as_bytes(0).unwrap().to_vec();
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2);
        }
        image::RgbaImage::from_raw(width, height, rgba).unwrap()
    }

    #[test]
    fn startup_artwork_matches_individually_loaded_assets() {
        let palette = ArtworkPalette {
            dominant_rgb: [120, 44, 65],
            secondary_rgb: [31, 90, 171],
            accent_rgb: [202, 117, 143],
        };
        for id in ["", "angel"] {
            let cover = load_cover_image(id, palette);
            let backdrop = generate_ambient_backdrop(id, palette, true);
            let (shared_cover, shared_backdrop) = load_cover_with_backdrop(id, palette);
            assert_eq!(
                shared_cover.image.0.image.as_bytes(0),
                cover.image.0.image.as_bytes(0)
            );
            assert_eq!(shared_cover.waveform_gradient, cover.waveform_gradient);
            assert_eq!(shared_backdrop.id, backdrop.id);
        }
    }

    #[test]
    fn placeholder_backdrops_share_palettes_but_keep_bundled_sources_distinct() {
        let palette = ArtworkPalette::default();
        let key = |id, mode| PaletteBackdropKey::new(id, palette, mode);
        assert!(
            key("unbundled-1", AppearanceMode::Dark) == key("unbundled-2", AppearanceMode::Dark)
        );
        assert!(
            key("unbundled-1", AppearanceMode::Dark) != key("unbundled-1", AppearanceMode::Light)
        );
        assert!(key("angel", AppearanceMode::Dark) != key("older", AppearanceMode::Dark));
        assert!(key("angel", AppearanceMode::Dark) != key("unbundled-1", AppearanceMode::Dark));
    }

    #[test]
    fn direct_cover_pixels_match_the_gpui_png_decoder() {
        let rgba = image::RgbaImage::from_fn(8, 8, |x, y| {
            image::Rgba([(x * 27) as u8, (y * 31) as u8, 72, ((x + y) * 17) as u8])
        });
        let previous = Image::from_bytes(ImageFormat::Png, encode_rgba_png(8, 8, rgba.as_raw()))
            .to_image_data(gpui_kit::SvgRenderer::new(Arc::new(())))
            .unwrap();
        let direct = CoverImage::from_rgba(rgba);

        assert_eq!(previous.size(0), direct.0.image.size(0));
        assert_eq!(previous.as_bytes(0), direct.0.image.as_bytes(0));
    }

    #[test]
    fn cover_source_retains_pixels_until_the_element_releases_them() {
        let cover = CoverImage::from_rgba(image::RgbaImage::new(1, 1));
        let owner = Arc::downgrade(&cover.0);
        let source = ImageSource::from(cover);
        assert!(owner.upgrade().is_some());
        drop(source);
        assert!(owner.upgrade().is_none());
    }

    #[test]
    fn idle_masks_are_released_while_shades_in_use_stay_shared() {
        let mut masks = Masks::default();
        for side in 0..40 {
            let shade = image::RgbaImage::new(1, 1);
            let mask = Arc::new(SquircleMask {
                alpha: vec![0; 1024 * 1024],
                shade: Arc::new(RenderImage::new([image::Frame::new(shade)])),
            });
            masks.insert((side, side), Arc::new(OnceLock::from(mask)));
        }
        let shade = masks[&(7, 7)].get().unwrap().shade.clone();
        release_unused_masks(&mut masks);
        assert_eq!(masks.len(), 1);
        assert!(Arc::ptr_eq(&masks[&(7, 7)].get().unwrap().shade, &shade));
    }

    #[test]
    fn overlapping_bakes_share_one_decode_and_free_it() {
        let bytes = LATE_NIGHT_DRIVE_COVER.to_vec();
        let first = decode_remote_artwork(&bytes).unwrap();
        let second = decode_remote_artwork(&bytes).unwrap();
        assert!(Arc::ptr_eq(&first.image, &second.image));
        let copy = bytes.clone();
        let other = decode_remote_artwork(&copy).unwrap();
        assert!(!Arc::ptr_eq(&first.image, &other.image));

        let pixels = Arc::downgrade(&first.image);
        drop((first, second));
        assert!(pixels.upgrade().is_none());
        assert!(decode_remote_artwork(b"not an image").is_none());
    }

    #[test]
    fn cover_mask_preserves_source_color_at_the_edge() {
        let source = image::Rgb([24, 42, 64]);
        let input = image::RgbImage::from_pixel(32, 32, source).into();
        let art = bake_squircle_cover(&input, 32);
        let cover = cover_rgba(&art.image, 32, 32);
        let edge = cover.get_pixel(16, 0);
        assert!(edge[3] > 0);
        assert_eq!(edge.0[..3], source.0);
    }

    #[test]
    fn landscape_card_shade_follows_the_artwork_mask() {
        let dimensions = (64, 36);
        let art =
            bake_remote_card(LATE_NIGHT_DRIVE_COVER, CardArtworkSize::Fixed(dimensions)).unwrap();
        let image = cover_rgba(&art.image, dimensions.0, dimensions.1);
        let mask = squircle_mask(dimensions);
        assert!(Arc::ptr_eq(&art.shade, &mask.shade));
        let shade = art.shade.as_bytes(0).unwrap();
        assert_eq!(image.dimensions(), dimensions);
        assert_eq!(
            art.shade.size(0),
            Size::new(dimensions.0.into(), dimensions.1.into())
        );
        assert!(
            image
                .pixels()
                .zip(shade.as_chunks::<4>().0)
                .all(|(image, shade)| { *shade == [0, 0, 0, image[3]] })
        );
    }

    #[test]
    fn loads_squircle_cover_and_samples_blurred_backdrop() {
        let palette = ArtworkPalette::default();
        let art = load_cover_image("angel", palette);
        let backdrop = generate_ambient_backdrop("angel", palette, true);
        let decoded = cover_rgba(&art.image, COVER_SIZE, COVER_SIZE);
        let shade = art.shade.as_bytes(0).unwrap();
        assert_eq!(
            art.shade.size(0),
            Size::new(COVER_SIZE.into(), COVER_SIZE.into())
        );
        assert!(
            decoded
                .pixels()
                .zip(shade.as_chunks::<4>().0)
                .all(|(cover, shade)| { *shade == [0, 0, 0, cover[3]] })
        );
        assert_eq!(
            decoded.get_pixel(0, 0)[3],
            0,
            "squircle corner is transparent"
        );
        assert_eq!(
            decoded.get_pixel(decoded.width() / 2, decoded.height() / 2)[3],
            255,
            "squircle center is opaque"
        );
        let sample = backdrop.sample_uv(0.5, 0.5);
        assert!(sample.iter().all(|channel| (0.0..=1.0).contains(channel)));
        assert_ne!(backdrop.gradient_top, backdrop.gradient_bottom);
    }
}
