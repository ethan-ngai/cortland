use cortland_core::ArtworkPalette;
use gpui_kit::{Hsla, Image, ImageFormat, Rgba};
use image::imageops::FilterType;
use std::sync::Arc;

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

/// Stores the GPU-ready backdrop image, its raw RGB field (for Liquid Glass
/// Snell refraction), and a 6-column 2D blurred cover color field (top, bottom)
/// so the Alcove-style waveform samples the album artwork's true spatial gradient.
#[derive(Clone)]
pub struct BackdropAsset {
    pub image: Arc<Image>,
    pub width: usize,
    pub height: usize,
    pub rgb: Arc<Vec<[f32; 3]>>,
    pub gradient_top: Hsla,
    pub gradient_bottom: Hsla,
    pub waveform_gradient: [(Hsla, Hsla); 6],
}

impl BackdropAsset {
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

/// Returns an atmospheric, edge-feathered editorial portrait for an artist page:
/// frames head and upper torso cleanly and dissolves its left, bottom, and far-right
/// perimeter into the ambient canvas so it integrates organically with zero circular
/// cutout or hard rectangular box border.
pub fn load_artist_portrait_hero(portrait_id: &str) -> Option<Arc<Image>> {
    let bytes = bundled_cover_bytes(portrait_id)?;
    let decoded = image::load_from_memory(bytes).ok()?;
    Some(bake_feathered_portrait(&decoded))
}

fn bake_feathered_portrait(decoded: &image::DynamicImage) -> Arc<Image> {
    const OUT_W: u32 = 800;
    const OUT_H: u32 = 640;

    let (iw, ih) = (decoded.width(), decoded.height());
    // Frame the top ~84% of a square studio portrait so the artist's head, hair,
    // and shoulders sit with editorial breathing room.
    let crop_h = ((ih as f32) * 0.84).round().clamp(1.0, ih as f32) as u32;
    let cropped = decoded.crop_imm(0, 0, iw, crop_h);
    let rgb = cropped
        .resize_exact(OUT_W, OUT_H, FilterType::Lanczos3)
        .to_rgb8();

    // C2 quintic smootherstep (zero 1st and 2nd derivative at endpoints so there
    // are never visible Mach bands or rectangular feather creases).
    let smootherstep = |edge0: f32, edge1: f32, x: f32| -> f32 {
        let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
        t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
    };

    let mut rgba = vec![0u8; (OUT_W * OUT_H * 4) as usize];
    for y in 0..OUT_H {
        let ny = y as f32 / (OUT_H - 1) as f32;
        // Soft top dissolve so the bright studio backdrop never hits the window edge
        let top_fade = smootherstep(0.02, 0.22, ny);
        // Wide bottom dissolve well before the bottom edge of the image
        let bot_fade = 1.0 - smootherstep(0.56, 0.96, ny);

        for x in 0..OUT_W {
            let nx = x as f32 / (OUT_W - 1) as f32;

            // Organic elliptical distance field centered on the portrait subject
            // (reaches strict 0.0 alpha well inside all 4 image edges — zero box seams).
            let dx = (nx - 0.54) / 0.45;
            let dy = (ny - 0.43) / 0.48;
            let radial = 1.0 - smootherstep(0.46, 0.97, dx.hypot(dy));

            // Extra gentle left-side mist toward the editorial title lockup and strict
            // 0.0 fade before the right border so it melts cleanly beside the companion panel.
            let left_fade = smootherstep(0.06, 0.42 + ny * 0.10, nx);
            let right_fade = 1.0 - smootherstep(0.76, 0.97, nx);

            let alpha = (radial * top_fade * bot_fade * left_fade * right_fade).clamp(0.0, 1.0);
            let idx = ((y * OUT_W + x) * 4) as usize;
            if alpha <= 0.002 {
                continue;
            }

            let src = rgb.get_pixel(x, y);
            // Darkroom perimeter exposure roll-off so bright studio walls dim gracefully
            // into the warm ambient backdrop without creating a bright outer halo.
            let edge_grade = 0.58 + 0.42 * alpha.powf(0.65);
            let dither = ign_dither(x as usize, y as usize);
            rgba[idx] = (f32::from(src[0]) * edge_grade + dither)
                .round()
                .clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = (f32::from(src[1]) * edge_grade + dither)
                .round()
                .clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = (f32::from(src[2]) * edge_grade + dither)
                .round()
                .clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = (alpha * 255.0 + dither).round().clamp(0.0, 255.0) as u8;
        }
    }

    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        encode_rgba_png(OUT_W, OUT_H, &rgba),
    ))
}

/// Returns the real album cover image pre-masked into a true continuous Apple
/// squircle (`p = 4.6` superellipse) so every album art surface across the app
/// shares uniform squircle geometry with crisp anti-aliased edges.
pub fn load_cover_image(collection_id: &str, palette: ArtworkPalette) -> Arc<Image> {
    if let Some(bytes) = bundled_cover_bytes(collection_id)
        && let Ok(decoded) = image::load_from_memory(bytes)
    {
        return bake_squircle_cover(&decoded);
    }
    generate_fallback_backdrop(palette, true).image
}

/// Masks an album cover into a true continuous Apple squircle (`p = 4.6`
/// superellipse, corner radius `16%` of side length) at 480×480 (2× Retina for
/// the 236pt hero cover) with smooth analytical edge anti-aliasing.
fn bake_squircle_cover(decoded: &image::DynamicImage) -> Arc<Image> {
    const SIZE: u32 = 480;
    let rgb = decoded
        .resize_exact(SIZE, SIZE, FilterType::Lanczos3)
        .to_rgb8();

    let s = SIZE as f32;
    let half = s * 0.5;
    let r = s * 0.16;
    let inner = half - r;
    const P: f32 = 4.6;
    let inv_p = 1.0 / P;

    let mut rgba = vec![0u8; (SIZE * SIZE * 4) as usize];
    for y in 0..SIZE {
        let py = (y as f32 + 0.5 - half).abs();
        let dy = (py - inner).max(0.0);
        for x in 0..SIZE {
            let px = (x as f32 + 0.5 - half).abs();
            let dx = (px - inner).max(0.0);

            let idx = ((y * SIZE + x) * 4) as usize;
            let src = rgb.get_pixel(x, y);

            // Signed distance in pixels to the p=4.6 superellipse boundary
            let sd = if dx > 0.0 && dy > 0.0 {
                let nx = dx / r;
                let ny = dy / r;
                let norm = (nx.powf(P) + ny.powf(P)).powf(inv_p);
                // Approximate Euclidean distance via gradient magnitude of L_p norm
                let gx = nx.powf(P - 1.0);
                let gy = ny.powf(P - 1.0);
                let grad = (gx * gx + gy * gy).sqrt() / norm.powf(P - 1.0).max(1e-6);
                ((norm - 1.0) * r) / grad.max(1e-4)
            } else {
                px.max(py) - half
            };

            // Smooth 1.2px analytical anti-aliasing across the squircle edge
            let coverage = (0.5 - sd / 1.2).clamp(0.0, 1.0);
            if coverage <= 0.001 {
                continue;
            }

            // Subtle 1.5px inner glass rim catchlight along the squircle perimeter
            let rim = if sd < 0.0 && sd > -2.0 {
                (1.0 - (-sd / 2.0)).clamp(0.0, 1.0) * 0.14
            } else {
                0.0
            };

            let r_ch = (f32::from(src[0]) + (255.0 - f32::from(src[0])) * rim)
                .round()
                .clamp(0.0, 255.0) as u8;
            let g_ch = (f32::from(src[1]) + (255.0 - f32::from(src[1])) * rim)
                .round()
                .clamp(0.0, 255.0) as u8;
            let b_ch = (f32::from(src[2]) + (255.0 - f32::from(src[2])) * rim)
                .round()
                .clamp(0.0, 255.0) as u8;

            rgba[idx] = r_ch;
            rgba[idx + 1] = g_ch;
            rgba[idx + 2] = b_ch;
            rgba[idx + 3] = (coverage * 255.0).round().clamp(0.0, 255.0) as u8;
        }
    }

    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        encode_rgba_png(SIZE, SIZE, &rgba),
    ))
}

/// Interleaved Gradient Noise (Jorge Jimenez) normalized to [-0.45, +0.45] LSB.
/// Eliminates 8-bit dark-mode gradient banding without regular Bayer moire under
/// Retina scaling or low-resolution random blotches.
#[inline]
fn ign_dither(x: usize, y: usize) -> f32 {
    let v = (52.982_918 * ((x as f32 * 0.067_110_56 + y as f32 * 0.005_837_15).fract())).fract();
    (v - 0.5) * 0.9
}

/// Generates a real Gaussian-blurred, darkroom-graded atmospheric backdrop
/// directly from the actual album cover pixels at high resolution with fine
/// interleaved gradient dithering (zero blotchiness, zero 8-bit banding).
pub fn generate_ambient_backdrop(
    collection_id: &str,
    palette: ArtworkPalette,
    dark: bool,
) -> BackdropAsset {
    let Some(bytes) = bundled_cover_bytes(collection_id) else {
        return generate_fallback_backdrop(palette, dark);
    };
    let Ok(decoded) = image::load_from_memory(bytes) else {
        return generate_fallback_backdrop(palette, dark);
    };

    // Blur heavily in full floating-point at compact optical resolution so
    // high-contrast cover details dissolve into a broad, cohesive color wash
    // rather than patchy blobs, then bicubic-upsample to 960x600 with fine IGN
    // dithering so GPU scaling never blows up grain or shows 8-bit banding.
    let blur_w: usize = 96;
    let blur_h: usize = 60;
    let small = decoded
        .resize_exact(blur_w as u32, blur_h as u32, FilterType::Triangle)
        .to_rgb8();

    let mut rgb = vec![[0.0_f32; 3]; blur_w * blur_h];
    for (i, px) in small.pixels().enumerate() {
        rgb[i] = [f32::from(px[0]), f32::from(px[1]), f32::from(px[2])];
    }
    for _ in 0..6 {
        rgb = box_blur_h(&rgb, blur_w, blur_h, 24);
        rgb = box_blur_v(&rgb, blur_w, blur_h, 16);
    }

    let base = if dark {
        [12.0_f32, 12.0, 14.0]
    } else {
        [244.0_f32, 242.0, 238.0]
    };

    // Keep compact graded RGB field for Liquid Glass Snell backdrop sampling
    let mut graded_rgb = vec![[0.0_f32; 3]; blur_w * blur_h];
    for y in 0..blur_h {
        let ny = y as f32 / (blur_h - 1) as f32;
        for x in 0..blur_w {
            let nx = x as f32 / (blur_w - 1) as f32;
            let blended = grade_backdrop_pixel(rgb[y * blur_w + x], nx, ny, base, dark);
            graded_rgb[y * blur_w + x] = [
                (blended[0] / 255.0).clamp(0.0, 1.0),
                (blended[1] / 255.0).clamp(0.0, 1.0),
                (blended[2] / 255.0).clamp(0.0, 1.0),
            ];
        }
    }

    // Smooth bicubic output at 320x200 with fine IGN dithering: since the source
    // is heavily blurred (6x r=24), 320x200 + GPU bilinear upscaling is visually
    // identical to 960x600 while running 9x faster for instant album switches.
    let out_w: usize = 320;
    let out_h: usize = 200;
    let mut rgba = vec![0u8; out_w * out_h * 4];
    let alpha = if dark { 246 } else { 248 };
    for y in 0..out_h {
        let v = y as f32 / (out_h - 1) as f32;
        for x in 0..out_w {
            let u = x as f32 / (out_w - 1) as f32;
            let sampled = bicubic_sample(&graded_rgb, blur_w, blur_h, u, v);
            let dither = ign_dither(x, y);
            let idx = (y * out_w + x) * 4;
            for c in 0..3 {
                rgba[idx + c] = (sampled[c] * 255.0 + dither).round().clamp(0.0, 255.0) as u8;
            }
            rgba[idx + 3] = alpha;
        }
    }

    // Extract 6-column 2D spatial color gradient directly from the blurred album cover
    // (preserving left-to-right and top-to-bottom cover color geography like Alcove).
    let waveform_gradient = extract_waveform_gradient(&decoded, dark);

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

    BackdropAsset {
        image: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            encode_rgba_png(out_w as u32, out_h as u32, &rgba),
        )),
        width: blur_w,
        height: blur_h,
        rgb: Arc::new(graded_rgb),
        gradient_top,
        gradient_bottom,
        waveform_gradient,
    }
}

fn extract_waveform_gradient(decoded: &image::DynamicImage, dark: bool) -> [(Hsla, Hsla); 6] {
    // Aspect-fill center crop (24x15, matching the waveform's ~1.6:1 horizontal frame)
    // just like Alcove's masked artwork layer: naturally crops out top title text
    // (e.g. Secret of Us) and extreme bottom corner borders (e.g. Angel).
    let gw: usize = 24;
    let gh: usize = 15;
    let (iw, ih) = (decoded.width(), decoded.height());
    let crop_h = ((iw as f32 * gh as f32) / gw as f32)
        .round()
        .clamp(1.0, ih as f32) as u32;
    let crop_y = (ih.saturating_sub(crop_h)) / 2;
    let cropped = decoded.crop_imm(0, crop_y, iw, crop_h);
    let small = cropped
        .resize_exact(gw as u32, gh as u32, FilterType::Triangle)
        .to_rgb8();

    let mut grid = vec![[0.0_f32; 3]; gw * gh];
    for (i, px) in small.pixels().enumerate() {
        grid[i] = [
            f32::from(px[0]) / 255.0,
            f32::from(px[1]) / 255.0,
            f32::from(px[2]) / 255.0,
        ];
    }
    // Smooth cover blur (3 passes of r=5 on 24x15): dissolves dark silhouettes
    // cleanly while preserving each cover's real 2D spatial gradient.
    for _ in 0..3 {
        grid = box_blur_h(&grid, gw, gh, 5);
        grid = box_blur_v(&grid, gw, gh, 5);
    }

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
        let raw = bicubic_sample(&grid, gw, gh, u, v);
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

fn grade_backdrop_pixel(
    mut color: [f32; 3],
    nx: f32,
    ny: f32,
    base: [f32; 3],
    dark: bool,
) -> [f32; 3] {
    let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
    for c in &mut color {
        *c = (luma + (*c - luma) * 1.22).clamp(0.0, 255.0);
    }
    let vertical_calm = (1.0 - ny * 0.56).clamp(0.28, 1.0);
    let hero_boost = 1.0 + smooth_falloff(((nx - 0.34) * 1.1).hypot(ny - 0.24), 0.72) * 0.35;
    let mix = if dark {
        (0.28 * vertical_calm * hero_boost).clamp(0.08, 0.42)
    } else {
        (0.16 * vertical_calm * hero_boost).clamp(0.04, 0.24)
    };
    [
        lerp(base[0], color[0], mix),
        lerp(base[1], color[1], mix),
        lerp(base[2], color[2], mix),
    ]
}

fn generate_fallback_backdrop(palette: ArtworkPalette, dark: bool) -> BackdropAsset {
    let width: usize = 320;
    let height: usize = 200;
    let mut graded_rgb = vec![[0.0_f32; 3]; width * height];
    let mut pixels = vec![0u8; width * height * 4];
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
            let dither = ign_dither(x, y);
            let idx = (y * width + x) * 4;
            let mut out = [0.0_f32; 3];
            for c in 0..3 {
                let mut v = lerp(base[c], dom[c], w1 * calm * if dark { 0.30 } else { 0.16 });
                v = lerp(v, sec[c], w2 * calm * if dark { 0.22 } else { 0.12 });
                out[c] = (v / 255.0).clamp(0.0, 1.0);
                pixels[idx + c] = (v + dither).round().clamp(0.0, 255.0) as u8;
            }
            graded_rgb[y * width + x] = out;
            pixels[idx + 3] = 246;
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
        image: Arc::new(Image::from_bytes(
            ImageFormat::Png,
            encode_rgba_png(width as u32, height as u32, &pixels),
        )),
        width,
        height,
        rgb: Arc::new(graded_rgb),
        gradient_top,
        gradient_bottom,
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

fn box_blur_h(src: &[[f32; 3]], w: usize, h: usize, radius: usize) -> Vec<[f32; 3]> {
    let mut dst = vec![[0.0_f32; 3]; w * h];
    let inv = 1.0 / (2 * radius + 1) as f32;
    for y in 0..h {
        let row = y * w;
        for x in 0..w {
            let mut sum = [0.0_f32; 3];
            for dx in -(radius as isize)..=(radius as isize) {
                let sx = (x as isize + dx).clamp(0, (w - 1) as isize) as usize;
                let px = src[row + sx];
                sum[0] += px[0];
                sum[1] += px[1];
                sum[2] += px[2];
            }
            dst[row + x] = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
        }
    }
    dst
}

fn box_blur_v(src: &[[f32; 3]], w: usize, h: usize, radius: usize) -> Vec<[f32; 3]> {
    let mut dst = vec![[0.0_f32; 3]; w * h];
    let inv = 1.0 / (2 * radius + 1) as f32;
    for y in 0..h {
        for x in 0..w {
            let mut sum = [0.0_f32; 3];
            for dy in -(radius as isize)..=(radius as isize) {
                let sy = (y as isize + dy).clamp(0, (h - 1) as isize) as usize;
                let px = src[sy * w + x];
                sum[0] += px[0];
                sum[1] += px[1];
                sum[2] += px[2];
            }
            dst[y * w + x] = [sum[0] * inv, sum[1] * inv, sum[2] * inv];
        }
    }
    dst
}

fn smooth_falloff(distance: f32, radius: f32) -> f32 {
    let t = (1.0 - distance / radius).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

pub(crate) fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_len = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_len + 1) * (height as usize));
    for row in rgba.chunks_exact(row_len) {
        raw.push(0);
        raw.extend_from_slice(row);
    }

    let mut zlib = Vec::with_capacity(raw.len() + (raw.len() / 65535 + 1) * 5 + 6);
    zlib.push(0x78);
    zlib.push(0x01);

    let mut offset = 0;
    while offset < raw.len() {
        let chunk_len = (raw.len() - offset).min(65535);
        let is_final = u8::from(offset + chunk_len >= raw.len());
        zlib.push(is_final);
        let len = chunk_len as u16;
        let nlen = !len;
        zlib.extend_from_slice(&len.to_le_bytes());
        zlib.extend_from_slice(&nlen.to_le_bytes());
        zlib.extend_from_slice(&raw[offset..offset + chunk_len]);
        offset += chunk_len;
    }
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = Vec::with_capacity(zlib.len() + 64);
    png.extend_from_slice(&[137, 80, 78, 71, 13, 10, 26, 10]);

    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    write_png_chunk(&mut png, b"IHDR", &ihdr);
    write_png_chunk(&mut png, b"IDAT", &zlib);
    write_png_chunk(&mut png, b"IEND", &[]);
    png
}

fn write_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    let mut crc = crc32_update(0xffff_ffff, chunk_type);
    crc = crc32_update(crc, data) ^ 0xffff_ffff;
    out.extend_from_slice(&crc.to_be_bytes());
}

fn adler32(data: &[u8]) -> u32 {
    const MOD: u32 = 65521;
    let mut a: u32 = 1;
    let mut b: u32 = 0;
    for &byte in data {
        a = (a + u32::from(byte)) % MOD;
        b = (b + a) % MOD;
    }
    (b << 16) | a
}

fn crc32_update(mut crc: u32, data: &[u8]) -> u32 {
    use std::sync::OnceLock;
    static TABLE: OnceLock<[u32; 256]> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        std::array::from_fn(|i| {
            let mut c = i as u32;
            for _ in 0..8 {
                let mask = (c & 1).wrapping_neg();
                c = (c >> 1) ^ (0xedb8_8320 & mask);
            }
            c
        })
    });
    for &byte in data {
        crc = table[((crc ^ u32::from(byte)) & 0xff) as usize] ^ (crc >> 8);
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loads_real_squircle_cover_and_blurred_png_backdrop() {
        let palette = ArtworkPalette::default();
        let cover = load_cover_image("angel", palette);
        let backdrop = generate_ambient_backdrop("angel", palette, true);
        assert_eq!(cover.format(), ImageFormat::Png);
        assert!(
            cover
                .bytes()
                .starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
        );
        let decoded = image::load_from_memory(cover.bytes())
            .expect("squircle cover PNG decodes")
            .to_rgba8();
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
        assert_eq!(backdrop.image.format(), ImageFormat::Png);
        assert!(
            backdrop
                .image
                .bytes()
                .starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
        );
    }
}
