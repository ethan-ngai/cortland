use cortland_core::ArtworkPalette;
use gpui_kit::{Image, ImageFormat};
use std::sync::Arc;

/// Renders a smooth, film-grained atmospheric backdrop derived from the album's
/// palette so GPU bilinear upscaling produces an organic, zero-banding wash.
pub fn generate_ambient_backdrop(
    seed_key: &str,
    palette: ArtworkPalette,
    dark: bool,
) -> Arc<Image> {
    let width: usize = 192;
    let height: usize = 120;
    let seed = fnv_hash(seed_key);
    let mut pixels = vec![0u8; width * height * 4];

    let base = if dark {
        [13.0_f32, 13.0, 15.0]
    } else {
        [244.0_f32, 242.0, 238.0]
    };
    let dom = palette.dominant_rgb.map(f32::from);
    let sec = palette.secondary_rgb.map(f32::from);
    let acc = palette.accent_rgb.map(f32::from);

    for y in 0..height {
        let ny = y as f32 / (height - 1) as f32;
        for x in 0..width {
            let nx = x as f32 / (width - 1) as f32;

            // Gentle organic warp so color fields never read as geometric circles
            let warp_x = (fbm(nx * 2.1 + 1.3, ny * 2.1 + 0.7, seed) - 0.5) * 0.16;
            let warp_y = (fbm(nx * 2.1 + 5.1, ny * 2.1 + 3.4, seed ^ 0x9e37) - 0.5) * 0.16;
            let wx = nx + warp_x;
            let wy = ny + warp_y;

            // Primary warmth anchored behind the album hero
            let d_hero = ((wx - 0.30) * 1.15).hypot((wy - 0.22) * 1.45);
            let w_hero = smooth_falloff(d_hero, 0.78);

            // Secondary gentle mist bleeding into the right-hand lyrics zone
            let d_lyrics = ((wx - 0.80) * 1.10).hypot((wy - 0.30) * 1.35);
            let w_lyrics = smooth_falloff(d_lyrics, 0.82);

            // Subtle warm edge accent behind the cover title area
            let d_accent = ((wx - 0.44) * 1.45).hypot((wy - 0.16) * 1.75);
            let w_accent = smooth_falloff(d_accent, 0.52);

            // Quietly settle toward base canvas near the bottom so track rows stay serene
            let vertical_calm = (1.0 - ny * 0.52).clamp(0.32, 1.0);

            let (hero_k, lyrics_k, accent_k) = if dark {
                (
                    w_hero * 0.34 * vertical_calm,
                    w_lyrics * 0.24 * vertical_calm,
                    w_accent * 0.11 * vertical_calm,
                )
            } else {
                (
                    w_hero * 0.18 * vertical_calm,
                    w_lyrics * 0.12 * vertical_calm,
                    w_accent * 0.06 * vertical_calm,
                )
            };

            let mut rgb = base;
            for c in 0..3 {
                rgb[c] = lerp(rgb[c], dom[c], hero_k);
                rgb[c] = lerp(rgb[c], sec[c], lyrics_k);
                rgb[c] = lerp(rgb[c], acc[c], accent_k);
            }

            // Ultra-fine film grain dithering to prevent 8-bit gradient banding
            let grain = (hash_noise(x as u32, y as u32, seed) - 0.5) * 2.2;
            let idx = (y * width + x) * 4;
            pixels[idx] = (rgb[0] + grain).clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = (rgb[1] + grain).clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = (rgb[2] + grain).clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = if dark { 244 } else { 248 };
        }
    }

    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        encode_rgba_png(width as u32, height as u32, &pixels),
    ))
}

/// Renders a high-craft painterly / analog-textured album cover from the
/// collection's palette and identity seed until remote artwork is loaded.
pub fn generate_cover_image(seed_key: &str, palette: ArtworkPalette) -> Arc<Image> {
    let size: usize = 224;
    let seed = fnv_hash(seed_key) ^ 0x51a7_3c9d;
    let mut pixels = vec![0u8; size * size * 4];

    let dom = palette.dominant_rgb.map(f32::from);
    let sec = palette.secondary_rgb.map(f32::from);
    let acc = palette.accent_rgb.map(f32::from);
    let shadow = [
        (sec[0] * 0.34).min(48.0),
        (sec[1] * 0.34).min(48.0),
        (sec[2] * 0.38).min(56.0),
    ];
    let cream = [
        (acc[0] * 0.55 + 115.0).min(248.0),
        (acc[1] * 0.52 + 112.0).min(244.0),
        (acc[2] * 0.45 + 108.0).min(236.0),
    ];

    for y in 0..size {
        let ny = y as f32 / (size - 1) as f32;
        for x in 0..size {
            let nx = x as f32 / (size - 1) as f32;

            // Domain-warped oil brushstroke flow
            let qx = fbm(nx * 2.6 + 0.4, ny * 2.6 + 1.1, seed);
            let qy = fbm(nx * 2.6 + 5.2, ny * 2.6 + 2.8, seed.wrapping_add(17));
            let rx = fbm(
                nx * 3.4 + qx * 1.45 + 1.7,
                ny * 3.4 + qy * 1.45 + 9.2,
                seed.wrapping_add(43),
            );
            let ry = fbm(
                nx * 4.2 + qx * 1.2 + 8.3,
                ny * 4.2 + qy * 1.2 + 2.1,
                seed.wrapping_add(89),
            );

            // Subtle directional impasto sweep
            let stroke = fbm(
                (nx * 1.8 + ny * 0.65) * 3.8 + rx * 0.9,
                (ny * 2.4 - nx * 0.55) * 2.2 + ry * 0.7,
                seed.wrapping_add(131),
            );

            // Layer pigments like an oil painting on linen
            let mut rgb = [0.0_f32; 3];
            for c in 0..3 {
                let base_mix = lerp(shadow[c], sec[c], smoothstep(0.18, 0.78, qy));
                let mid_mix = lerp(base_mix, dom[c], smoothstep(0.24, 0.76, rx));
                let warm_mix = lerp(mid_mix, acc[c], smoothstep(0.46, 0.86, stroke) * 0.78);
                let highlight_k = smoothstep(0.66, 0.94, rx * 0.55 + stroke * 0.45) * 0.52;
                rgb[c] = lerp(warm_mix, cream[c], highlight_k);
            }

            // Soft gallery vignette around cover edges
            let dist = (nx - 0.5).hypot(ny - 0.5);
            let vignette = (1.0 - smoothstep(0.36, 0.80, dist) * 0.28).clamp(0.70, 1.0);

            // Subtle analog film grain
            let grain = (hash_noise(x as u32, y as u32, seed ^ 0x7f4a) - 0.5) * 4.2;

            let idx = (y * size + x) * 4;
            pixels[idx] = (rgb[0] * vignette + grain).clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = (rgb[1] * vignette + grain).clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = (rgb[2] * vignette + grain).clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }

    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        encode_rgba_png(size as u32, size as u32, &pixels),
    ))
}

fn smooth_falloff(distance: f32, radius: f32) -> f32 {
    let t = (1.0 - distance / radius).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn fbm(mut x: f32, mut y: f32, seed: u64) -> f32 {
    let mut sum = 0.0;
    let mut amp = 0.5;
    let mut norm = 0.0;
    for octave in 0..4 {
        sum += amp * value_noise(x, y, seed.wrapping_add(octave * 1013));
        norm += amp;
        x *= 2.02;
        y *= 2.02;
        amp *= 0.5;
    }
    sum / norm
}

fn value_noise(x: f32, y: f32, seed: u64) -> f32 {
    let xi = x.floor() as i32;
    let yi = y.floor() as i32;
    let xf = x - xi as f32;
    let yf = y - yi as f32;
    let u = xf * xf * (3.0 - 2.0 * xf);
    let v = yf * yf * (3.0 - 2.0 * yf);

    let a = hash_noise(xi as u32, yi as u32, seed);
    let b = hash_noise((xi + 1) as u32, yi as u32, seed);
    let c = hash_noise(xi as u32, (yi + 1) as u32, seed);
    let d = hash_noise((xi + 1) as u32, (yi + 1) as u32, seed);

    lerp(lerp(a, b, u), lerp(c, d, u), v)
}

fn hash_noise(x: u32, y: u32, seed: u64) -> f32 {
    let mut h = seed ^ (u64::from(x).wrapping_mul(0x9e37_79b9_7f4a_7c15));
    h ^= u64::from(y).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    h = (h ^ (h >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    h ^= h >> 31;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

fn fnv_hash(text: &str) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in text.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn encode_rgba_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
    let row_len = (width as usize) * 4;
    let mut raw = Vec::with_capacity((row_len + 1) * (height as usize));
    for row in rgba.chunks_exact(row_len) {
        raw.push(0); // PNG filter type 0 (None)
        raw.extend_from_slice(row);
    }

    // Stored zlib stream (RFC 1950 + uncompressed DEFLATE blocks)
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
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]); // 8-bit RGBA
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
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xedb8_8320 & mask);
        }
    }
    crc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_valid_png_cover_and_backdrop() {
        let palette = ArtworkPalette::default();
        let cover = generate_cover_image("angel", palette);
        let backdrop = generate_ambient_backdrop("angel", palette, true);
        assert_eq!(cover.format(), ImageFormat::Png);
        assert_eq!(backdrop.format(), ImageFormat::Png);
        assert!(
            cover
                .bytes()
                .starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
        );
        assert!(
            backdrop
                .bytes()
                .starts_with(&[137, 80, 78, 71, 13, 10, 26, 10])
        );
    }
}
