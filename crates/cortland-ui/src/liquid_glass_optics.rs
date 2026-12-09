//! Physically-derived Apple Liquid Glass optical renderer.
//!
//! Implements the calibrated Liquid Glass optical model:
//! 0. Squircle edge distance, analytical normal, and medial-axis fade
//! 1. Superellipse (`p = 4`) bevel height field + exact Snell's law tangent-difference
//!    refraction (`n = 1.5`) with C1 inner fade and outward backdrop sampling
//! 2. Calibrated subtle chromatic dispersion (`uDispersion = 0.018`)
//! 3. Mirrored edge band (`mirrorW = max(14, 0.7 * min(halfW, halfH))`, squared falloff)
//! 4. Per-pixel adaptive tone-mapped tinting
//! 5. Narrow lit bevel (`uBevel = 4px`, fixed studio key light `L = (-0.35, -0.94)`):
//!    key lobe `pow(6.0)`, counter-lobe `pow(9.6) * 0.35`, outermost 2px rim with 0.07
//!    omnidirectional floor, Schlick Fresnel (`F0 = 0.04`), and subtle inner thickness line.

use crate::{
    artwork::{BackdropAsset, encode_rgba_png},
    shape::ContinuousRect,
};
use gpui_kit::{Hsla, Image, ImageFormat, Rgba};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex, OnceLock},
};

const IOR: f32 = 1.5;
const F0: f32 = 0.04;
const DISPERSION: f32 = 0.018;
pub(crate) const FROSTED_GLASS_BEVEL_WIDTH: f32 = 12.0;
// Fixed simulated studio key light direction, normalized (-0.35, -0.94).
const LIGHT_X: f32 = -0.348_96;
const LIGHT_Y: f32 = -0.937_14;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GlassClarity {
    #[default]
    Clear,
    Frosted,
    Tinted,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GlassLensKey {
    pub width: u32,
    pub height: u32,
    pub radius_x2: u32,
    pub dark: bool,
    pub active: bool,
    pub clarity: GlassClarity,
    pub readable_body: bool,
    pub reduce_transparency: bool,
    pub tint_rgba: [u8; 4],
    /// Quantized normalized window position (u0, v0, uw, vh in 0..100) for backdrop sampling
    pub region: [u16; 4],
    pub backdrop_id: u64,
}

#[derive(Debug, Clone, Copy)]
pub struct GlassLensParams {
    pub width: u32,
    pub height: u32,
    pub radius: f32,
    pub dark: bool,
    pub active: bool,
    pub clarity: GlassClarity,
    pub readable_body: bool,
    pub reduce_transparency: bool,
    pub tint: Hsla,
    /// Normalized window UV rect `[u0, v0, uw, vh]` where the glass surface sits.
    pub uv_rect: [f32; 4],
    pub backdrop_id: u64,
}

static LENS_CACHE: OnceLock<Mutex<HashMap<GlassLensKey, Arc<Image>>>> = OnceLock::new();

pub fn cached_glass_lens(params: GlassLensParams, backdrop: Option<&BackdropAsset>) -> Arc<Image> {
    let Rgba { r, g, b, a } = params.tint.into();
    // Keep nearby menu anchors from reusing a sample from another backdrop region.
    let region_steps = if params.clarity == GlassClarity::Tinted {
        4096.0
    } else {
        2.0
    };
    let key = GlassLensKey {
        width: params.width.max(4),
        height: params.height.max(4),
        radius_x2: (params.radius * 2.0).round() as u32,
        dark: params.dark,
        active: params.active,
        clarity: params.clarity,
        readable_body: params.readable_body,
        reduce_transparency: params.reduce_transparency,
        tint_rgba: [r, g, b, a].map(|channel| (channel * 255.0).round() as u8),
        region: params
            .uv_rect
            .map(|v| (v.clamp(0.0, 1.0) * region_steps).round() as u16),
        backdrop_id: params.backdrop_id,
    };

    let cache = LENS_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.clone();
    }

    let baked = bake_glass_lens(params, backdrop);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 96 {
            guard.clear();
        }
        guard.insert(key, baked.clone());
    }
    baked
}

/// Evaluates the full Liquid Glass optical model onto a 2x Retina RGBA PNG texture.
/// Shares its corner profile with the renderer so refraction follows the surface edge.
pub fn bake_glass_lens(params: GlassLensParams, backdrop: Option<&BackdropAsset>) -> Arc<Image> {
    let scale = if params.width > 240 { 1.5_f32 } else { 2.0_f32 };
    let logical_w = (params.width as f32).max(8.0);
    let logical_h = (params.height as f32).max(8.0);
    let w = ((logical_w * scale).round() as usize).max(16);
    let h = ((logical_h * scale).round() as usize).max(16);
    let half_w = w as f32 * 0.5;
    let half_h = h as f32 * 0.5;
    let min_dim = (w as f32).min(h as f32);
    let shape = ContinuousRect::new(half_w, half_h, params.radius * scale);
    let frosted = params.clarity == GlassClarity::Frosted;

    // Optical geometry parameters scaled proportionally to Retina pixel dimensions
    let band = (min_dim * 0.36).clamp(10.0, 38.0);
    let depth_px = (min_dim * 0.22).clamp(8.0, 24.0);
    let bevel = (min_dim * 0.085).clamp(3.6, 7.5);
    let mirror_w = (0.58 * half_w.min(half_h)).max(12.0);
    let (band, depth_px, mirror_w) = if frosted {
        let band = band.min(FROSTED_GLASS_BEVEL_WIDTH * scale);
        (band, depth_px.min(band * 0.92), mirror_w.min(band))
    } else {
        (band, depth_px, mirror_w)
    };
    let max_interior_depth = half_w.min(half_h);

    // Maximum Snell bend at vertical rim: sqrt(n^2 - 1)
    let max_bend = (IOR * IOR - 1.0).sqrt();

    let Rgba {
        r: tr,
        g: tg,
        b: tb,
        ..
    } = params.tint.into();
    let tint_rgb = [tr, tg, tb];
    let tinted = params.clarity == GlassClarity::Tinted;
    let soft_edges = frosted || tinted;
    // The fallback samples a smooth artwork field without live text or dividers.
    let tint_scatter = 9.0 * scale;
    let default_ground = if params.dark {
        [0.09, 0.09, 0.11]
    } else {
        [0.95, 0.94, 0.92]
    };

    let [u0, v0, uw, vh] = params.uv_rect;
    let sample_bg = |px: f32, py: f32| -> [f32; 3] {
        if let Some(bg) = backdrop {
            let u = u0 + (px / w as f32) * uw;
            let v = v0 + (py / h as f32) * vh;
            bg.sample_uv(u, v)
        } else {
            default_ground
        }
    };

    let mut rgba = vec![0u8; w * h * 4];

    for y in 0..h {
        let py = y as f32 + 0.5;
        let ly = py - half_h;
        for x in 0..w {
            let px = x as f32 + 0.5;
            let lx = px - half_w;

            let (d, nx, ny) = shape.distance_and_normal(lx, ly);
            if d > 0.75 {
                continue;
            }
            let aa_alpha = smoothstep(0.75, -0.75, d);
            let depth = (-d).max(0.0);
            let e = (depth / band).clamp(0.0, 1.0);

            // Smooth medial-axis fade only deep in the center, never at outer corners
            let axis_fade = smoothstep(max_interior_depth, max_interior_depth * 0.65, depth);

            // 1 — Superellipse (p = 4) bevel slope + exact Snell deviation
            let (bend, cos_theta) = superellipse_snell(e, max_bend);
            let c1_fade = smoothstep(1.0, 0.72, e);
            let disp = bend * c1_fade * axis_fade * depth_px;

            // 2 — Outward displacement + calibrated subtle chromatic dispersion (0.018)
            let s = DISPERSION * bend * c1_fade;
            let r_col = sample_bg(px + nx * disp * (1.0 - s), py + ny * disp * (1.0 - s))[0];
            let g_col = sample_bg(px + nx * disp, py + ny * disp)[1];
            let b_col = sample_bg(px + nx * disp * (1.0 + s), py + ny * disp * (1.0 + s))[2];
            let sharp = [r_col, g_col, b_col];

            let soft = if tinted {
                let mut warp = disp * 0.35;
                if params.dark {
                    let soft_warp = 4.0 * scale * (1.0 - smoothstep(0.0, 23.0, depth / scale));
                    warp = warp.min(6.0 * scale).max(soft_warp);
                }
                let refracted_x = px - nx * warp;
                let refracted_y = py - ny * warp;
                let row = |y| {
                    mix3(
                        mix3(
                            sample_bg(refracted_x - tint_scatter, y),
                            sample_bg(refracted_x + tint_scatter, y),
                            0.5,
                        ),
                        sample_bg(refracted_x, y),
                        0.5,
                    )
                };
                let diffuse = mix3(
                    mix3(
                        row(refracted_y - tint_scatter),
                        row(refracted_y + tint_scatter),
                        0.5,
                    ),
                    row(refracted_y),
                    0.5,
                );
                let point_depth = depth / scale;
                let bottom = ny.max(0.0);
                let rim_width = 3.0 + 2.0 * bottom;
                if point_depth < rim_width {
                    let reach = (4.5 + 2.0 * bottom - 0.5 * point_depth) * scale;
                    let rim_mix = (0.50 + 0.16 * bottom - 0.20 * (-ny).max(0.0))
                        * (1.0 - smoothstep(0.35, rim_width, point_depth));
                    mix3(
                        diffuse,
                        sample_bg(px + nx * reach, py + ny * reach),
                        rim_mix,
                    )
                } else {
                    diffuse
                }
            } else if frosted {
                // The artwork field is already soft. Sample it in place to retain local detail.
                sample_bg(px, py)
            } else {
                let blur_r = (3.0 * e * scale).max(0.75);
                average5(
                    sample_bg(px, py),
                    sample_bg(px + blur_r, py),
                    sample_bg(px - blur_r, py),
                    sample_bg(px, py + blur_r),
                    sample_bg(px, py - blur_r),
                )
            };
            let crispness = if frosted {
                0.22
            } else if tinted {
                0.0
            } else {
                1.0
            };
            let rim_crispness = (1.0 - e).powi(2) * crispness;
            let mut color = mix3(soft, sharp, rim_crispness);

            // 3 — Mirrored edge band (broad soft reflection of surrounding content)
            let mirror_mask = (1.0 - (depth / mirror_w).clamp(0.0, 1.0)).powi(2) * axis_fade;
            if !tinted && mirror_mask > 0.005 {
                let mirrored = sample_bg(
                    px - nx * mirror_mask * depth_px * 1.8,
                    py - ny * mirror_mask * depth_px * 1.8,
                );
                color = mix3(color, mirrored, mirror_mask * 0.14);
            }

            // 4 — Per-pixel adaptive tone-mapped tinting
            let luma = 0.2126 * color[0] + 0.7152 * color[1] + 0.0722 * color[2];
            let base_tint_strength = if frosted {
                color = [luma; 3];
                if params.reduce_transparency {
                    0.94
                } else {
                    0.78
                }
            } else if tinted {
                params.tint.a
            } else if params.reduce_transparency {
                if params.dark { 0.78 } else { 0.82 }
            } else if params.active {
                if params.dark { 0.34 } else { 0.24 }
            } else if params.dark {
                0.38
            } else {
                0.56
            };

            let adaptive_tint = if soft_edges {
                tint_rgb
            } else if params.active {
                // Tone-map active accent glass per pixel against backdrop brightness
                let lift = if params.dark { 0.14 } else { 0.0 };
                [
                    (tint_rgb[0] * (0.85 + 0.25 * luma) + lift).clamp(0.0, 1.0),
                    (tint_rgb[1] * (0.85 + 0.25 * luma) + lift).clamp(0.0, 1.0),
                    (tint_rgb[2] * (0.85 + 0.25 * luma) + lift).clamp(0.0, 1.0),
                ]
            } else if params.dark {
                // Smoked neutral glass lifted softly over dark ground
                let lifted = 0.13 + luma * 0.18;
                [
                    lerp(lifted, tint_rgb[0], 0.16),
                    lerp(lifted, tint_rgb[1], 0.16),
                    lerp(lifted, tint_rgb[2], 0.16),
                ]
            } else {
                // Bright alabaster glass over light ground
                let bright = 0.94 + luma * 0.05;
                [bright, bright, bright]
            };
            if tinted && !params.reduce_transparency {
                let mut base_luma = luma;
                if !params.dark && base_luma < 0.62 {
                    let deficit = 0.62 - base_luma;
                    let target = 0.62 - (deficit / (1.0 + deficit * 3.5)) * 0.55;
                    let shift = target - base_luma;
                    for c in &mut color {
                        *c = (*c + shift).clamp(0.0, 1.0);
                    }
                    base_luma = target;
                }
                let chroma =
                    color[0].max(color[1]).max(color[2]) - color[0].min(color[1]).min(color[2]);
                let (body_luma, sat_scale) = if params.dark {
                    let toe = 0.012
                        * smoothstep(0.02, 0.10, base_luma)
                        * (1.0 - smoothstep(0.08, 0.27, base_luma));
                    let warmth = color[0] - color[2];
                    let color_gain = 0.445 + 0.12 * base_luma + 0.43 * chroma.min(0.55)
                        - 0.14 * (1.0 - smoothstep(0.05, 0.22, base_luma))
                        - 0.20 * smoothstep(0.55, 0.95, chroma)
                        + 0.045 * smoothstep(0.03, 0.24, warmth)
                        - 0.025 * smoothstep(0.02, 0.28, -warmth);
                    (
                        0.127 + 0.448 * base_luma + toe - 0.030 * smoothstep(0.76, 1.0, base_luma),
                        color_gain,
                    )
                } else {
                    (base_luma, lerp(1.16, 0.88, smoothstep(0.10, 0.45, chroma)))
                };
                for (channel, tint) in color.iter_mut().zip(tint_rgb) {
                    let transmitted =
                        (body_luma + (*channel - base_luma) * sat_scale).clamp(0.0, 1.0);
                    *channel = lerp(transmitted, tint, base_tint_strength);
                }
            } else {
                color = mix3(color, adaptive_tint, base_tint_strength);
            }

            // 5 — Crisp Retina 2D lighting over the narrow lit bevel
            let bevel_t = (depth / bevel).clamp(0.0, 1.0);
            let bevel_band = 1.0 - smoothstep(0.0, 1.0, bevel_t);

            // Key specular lobe + opposite counter-lobe (two-sided glass rim)
            let ndotl = nx * LIGHT_X + ny * LIGHT_Y;
            let key_lobe = ndotl.max(0.0).powf(5.0);
            let counter_lobe = (-ndotl).max(0.0).powf(8.0) * 0.32;

            // Crisp 1.25-logical-px outer specular hairline + omnidirectional floor
            let edge_px = (1.0 - smoothstep(0.0, 1.35 * scale, depth)).clamp(0.0, 1.0);
            let dir_edge = if soft_edges {
                0.0
            } else {
                edge_px * (0.10 + 0.56 * ndotl.max(0.0) + 0.24 * (-ndotl).max(0.0))
            };

            // Schlick Fresnel F0 + (1 - F0) * (1 - cosθ)^5
            let fresnel = (F0 + (1.0 - F0) * (1.0 - cos_theta).powi(5)) * bevel_band;
            let spec_gain = if params.dark { 0.46 } else { 0.68 };
            let specular = if tinted {
                let top = (-ny).max(0.0).powf(2.2);
                let quiet_bottom = 1.0 - 0.35 * ny.max(0.0);
                if params.dark {
                    let point_depth = depth / scale;
                    let rim_depth = 1.5 * point_depth;
                    let horizontal = lx / half_w;
                    let reflected = smoothstep(-0.90, -0.52, horizontal)
                        * (1.0 - smoothstep(0.31, 0.94, horizontal));
                    let key = lerp(0.27, 1.0, reflected)
                        + 0.28 * (1.0 - smoothstep(0.0, 0.36, (horizontal + 0.26).abs()));
                    let lip = 1.0 - smoothstep(0.40, 1.35, rim_depth);
                    let shoulder = (1.0 - smoothstep(0.0, 11.0, rim_depth))
                        * (0.008 * quiet_bottom + 0.049 * top * key);
                    let specular = top
                        * key
                        * 0.382
                        * (-1.05 * rim_depth).exp()
                        * (1.0 - smoothstep(1.18, 2.16, rim_depth));
                    let bottom = ny.max(0.0);
                    let counterlight =
                        0.27 * bottom * bottom * (1.0 - smoothstep(0.05, 1.68, point_depth));
                    lip * (0.055 + 0.016 * (-nx).max(0.0)) * quiet_bottom
                        + shoulder
                        + specular
                        + counterlight
                } else {
                    let outer_hair =
                        (1.0 - smoothstep(0.0, 0.95 * scale, depth)) * (0.10 - 0.04 * top);
                    for c in &mut color {
                        *c *= 1.0 - outer_hair;
                    }
                    let inner_top = smoothstep(0.4 * scale, 0.9 * scale, depth)
                        * (1.0 - smoothstep(1.0 * scale, 2.0 * scale, depth))
                        * top
                        * 0.48;
                    let shoulder = (1.0 - smoothstep(0.0, 5.0 * scale, depth)) * top * 0.04;
                    inner_top + shoulder
                }
            } else {
                ((key_lobe + counter_lobe) * bevel_band * 0.42 + dir_edge * 0.68 + fresnel * 0.32)
                    * spec_gain
            };

            // Screen-like luminous highlight blend so glass rims feel like light, not grey paint
            for c in &mut color {
                *c = (1.0 - (1.0 - *c) * (1.0 - specular.clamp(0.0, 0.85))).clamp(0.0, 1.0);
            }

            if params.readable_body {
                // Roll off glare after lighting so the interior preserves contrast.
                let toward_foreground = color.map(|c| if params.dark { c } else { 1.0 - c });
                let [r, g, b] = toward_foreground;
                let brightness = (0.2126 * r * r + 0.7152 * g * g + 0.0722 * b * b).sqrt();
                let excess = (brightness - 0.18).max(0.0);
                let rolloff = 1.0 - 1.0 / (1.0 + excess / 0.08);
                let gain = 1.0
                    - smoothstep(0.0, 3.0 * scale, depth) * excess / brightness.max(1e-4) * rolloff;
                color = toward_foreground.map(|c| {
                    if params.dark {
                        c * gain
                    } else {
                        1.0 - c * gain
                    }
                });
            }

            let out_alpha = if tinted || params.readable_body {
                // Unfiltered scene pixels would show through the baked artwork field.
                aa_alpha
            } else if params.reduce_transparency {
                aa_alpha * 0.96
            } else {
                let base_a = if frosted {
                    0.92
                } else if params.dark {
                    0.72
                } else {
                    0.78
                };
                let rim_a = (base_a + bevel_band * 0.16 + specular * 0.22).min(0.95);
                aa_alpha * rim_a
            };

            let idx = (y * w + x) * 4;
            rgba[idx] = (color[0] * 255.0).round() as u8;
            rgba[idx + 1] = (color[1] * 255.0).round() as u8;
            rgba[idx + 2] = (color[2] * 255.0).round() as u8;
            rgba[idx + 3] = (out_alpha * 255.0).round() as u8;
        }
    }

    Arc::new(Image::from_bytes(
        ImageFormat::Png,
        encode_rgba_png(w as u32, h as u32, &rgba),
    ))
}

/// Evaluates the superellipse (`p = 4`) squircle bevel slope and exact Snell deviation
/// using the transcendental-free tangent-difference identity.
/// Returns `(normalized_bend, cos_theta)`.
fn superellipse_snell(e: f32, max_bend: f32) -> (f32, f32) {
    if e >= 1.0 {
        return (0.0, 1.0);
    }
    let u = (1.0 - e).clamp(0.0, 0.9995);
    let u3 = u * u * u;
    let u4 = u3 * u;
    let inner = (1.0 - u4).max(1e-6);
    // Exact derivative dh/de of h(e) = (1 - (1 - e)^4)^(1/4):
    // dh/de = (1 - e)^3 / (1 - (1 - e)^4)^(3/4)
    let slope = (u3 / inner.powf(0.75)).min(24.0);
    let inv_hyp = 1.0 / (1.0 + slope * slope).sqrt();
    let sin_t = slope * inv_hyp;
    let cos_t = inv_hyp;
    let sin_tp = (sin_t / IOR).min(0.9999);
    let cos_tp = (1.0 - sin_tp * sin_tp).sqrt();
    let bend_raw = (sin_t * cos_tp - cos_t * sin_tp) / (cos_t * cos_tp + sin_t * sin_tp).max(1e-6);
    ((bend_raw / max_bend).clamp(0.0, 1.0), cos_t)
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    a + (b - a) * t
}

fn mix3(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    [
        lerp(a[0], b[0], t),
        lerp(a[1], b[1], t),
        lerp(a[2], b[2], t),
    ]
}

fn average5(a: [f32; 3], b: [f32; 3], c: [f32; 3], d: [f32; 3], e: [f32; 3]) -> [f32; 3] {
    [
        (a[0] + b[0] + c[0] + d[0] + e[0]) * 0.2,
        (a[1] + b[1] + c[1] + d[1] + e[1]) * 0.2,
        (a[2] + b[2] + c[2] + d[2] + e[2]) * 0.2,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snell_bevel_is_self_bounding_and_flat_in_interior() {
        let max_bend = (IOR * IOR - 1.0).sqrt();
        let (rim_bend, rim_cos) = superellipse_snell(0.0, max_bend);
        let (mid_bend, _) = superellipse_snell(0.5, max_bend);
        let (flat_bend, flat_cos) = superellipse_snell(1.0, max_bend);

        assert!(rim_bend > 0.9 && rim_bend <= 1.0);
        assert!(mid_bend > 0.0 && mid_bend < rim_bend);
        assert_eq!(flat_bend, 0.0);
        assert!(rim_cos < flat_cos);
        assert_eq!(flat_cos, 1.0);
    }

    #[test]
    fn glass_materials_have_distinct_cache_entries_and_center_colors() {
        let theme = crate::theme::CortlandTheme::from_palette(
            crate::theme::AppearanceMode::Dark,
            cortland_core::ArtworkPalette::default(),
        );
        let params = GlassLensParams {
            width: 120,
            height: 40,
            radius: 16.0,
            dark: true,
            active: false,
            clarity: GlassClarity::Clear,
            readable_body: false,
            reduce_transparency: false,
            tint: theme.glass_frosted,
            uv_rect: [0.2, 0.8, 0.5, 0.1],
            backdrop_id: 1,
        };
        let clear = cached_glass_lens(params, None);
        let frosted = cached_glass_lens(
            GlassLensParams {
                clarity: GlassClarity::Frosted,
                ..params
            },
            None,
        );
        let tinted = cached_glass_lens(
            GlassLensParams {
                clarity: GlassClarity::Tinted,
                ..params
            },
            None,
        );
        assert!(!Arc::ptr_eq(&clear, &frosted));
        assert!(!Arc::ptr_eq(&clear, &tinted));
        assert!(!Arc::ptr_eq(&frosted, &tinted));
        let center_pixel = |lens: &Image| {
            let image = image::load_from_memory(lens.bytes())
                .expect("glass lens encodes to PNG")
                .to_rgba8();
            image.get_pixel(image.width() / 2, image.height() / 2).0
        };
        let [red, green, blue, alpha] = center_pixel(&frosted);
        assert!(alpha > center_pixel(&clear)[3]);
        assert_eq!([red, green, blue], [red; 3]);
        let [red, green, _, alpha] = center_pixel(&cached_glass_lens(
            GlassLensParams {
                clarity: GlassClarity::Tinted,
                tint: theme.glass_tinted,
                ..params
            },
            None,
        ));
        assert!(red.abs_diff(green) <= 1);
        assert!(alpha > center_pixel(&clear)[3]);
        assert_eq!(alpha, 255);
    }

    #[test]
    fn tinted_glass_keeps_backdrop_fields_and_a_quiet_rim() {
        let luma = |px: [u8; 4]| {
            (0.2126 * f32::from(px[0]) + 0.7152 * f32::from(px[1]) + 0.0722 * f32::from(px[2]))
                / 255.0
        };

        let vivid_palette = cortland_core::ArtworkPalette {
            dominant_rgb: [220, 72, 48],
            secondary_rgb: [32, 96, 210],
            accent_rgb: [245, 180, 56],
        };
        let dark_theme = crate::theme::CortlandTheme::from_palette(
            crate::theme::AppearanceMode::Dark,
            vivid_palette,
        );
        let dark_backdrop =
            crate::artwork::generate_ambient_backdrop("tinted-vivid-dark", vivid_palette, true);
        let swatches = BackdropAsset {
            width: 12,
            height: 1,
            rgb: Arc::new(
                [[0.07; 3]; 4]
                    .into_iter()
                    .chain([[0.63, 0.43, 0.22]; 4])
                    .chain([[0.75; 3]; 4])
                    .collect(),
            ),
            ..dark_backdrop.clone()
        };
        let dark_lens = bake_glass_lens(
            GlassLensParams {
                width: 240,
                height: 200,
                radius: 24.0,
                dark: true,
                active: false,
                clarity: GlassClarity::Tinted,
                readable_body: false,
                reduce_transparency: false,
                tint: dark_theme.glass_tinted,
                uv_rect: [0.1, 0.1, 0.8, 0.8],
                backdrop_id: 2,
            },
            Some(&swatches),
        );
        let img = image::load_from_memory(dark_lens.bytes())
            .expect("dark tinted lens decodes")
            .to_rgba8();
        let (w, h) = img.dimensions();
        let cx = w / 2;
        let cy = h / 2;
        let dark = luma(img.get_pixel(w / 5, cy).0);
        let bright = luma(img.get_pixel(w * 4 / 5, cy).0);
        let [red, green, blue, _] = img.get_pixel(cx, cy).0;
        assert!(
            dark < 0.18 && (0.38..0.53).contains(&bright),
            "dark field {dark:.3} should stay charcoal and bright field {bright:.3} should show through"
        );
        assert!(red > green && green > blue && red - blue >= 20);

        let top_ref = luma(img.get_pixel(cx, 20).0);
        let bot_ref = luma(img.get_pixel(cx, h - 21).0);
        let side_ref = luma(img.get_pixel(w - 21, cy).0);
        let top_lift = (0..6)
            .map(|y| luma(img.get_pixel(cx, y).0))
            .fold(0.0f32, f32::max)
            - top_ref;
        let bot_lift = (0..6)
            .map(|d| luma(img.get_pixel(cx, h - 1 - d).0))
            .fold(0.0f32, f32::max)
            - bot_ref;
        let side_lift = (0..6)
            .map(|d| luma(img.get_pixel(w - 1 - d, cy).0))
            .fold(0.0f32, f32::max)
            - side_ref;
        assert!(
            (0.14..0.33).contains(&top_lift),
            "expected a narrow top highlight, got lift {top_lift:.3}"
        );
        assert!(
            (0.015..top_lift).contains(&side_lift) && bot_lift < top_lift,
            "side ({side_lift:.3}) and bottom ({bot_lift:.3}) should stay quieter than the top ({top_lift:.3})"
        );

        let rt_theme = dark_theme.with_accessibility(true, true);
        let rt_lens = bake_glass_lens(
            GlassLensParams {
                width: 160,
                height: 120,
                radius: 20.0,
                dark: true,
                active: false,
                clarity: GlassClarity::Tinted,
                readable_body: false,
                reduce_transparency: true,
                tint: rt_theme.glass_tinted,
                uv_rect: [0.1, 0.1, 0.8, 0.8],
                backdrop_id: 2,
            },
            Some(&dark_backdrop),
        );
        let rt_img = image::load_from_memory(rt_lens.bytes())
            .expect("reduce-transparency lens decodes")
            .to_rgba8();
        let rt_luma = luma(rt_img.get_pixel(rt_img.width() / 2, rt_img.height() / 2).0);
        assert!(
            rt_luma < 0.22,
            "reduce-transparency dark tinted glass should stay deep charcoal, got {rt_luma:.3}"
        );

        let light_theme = crate::theme::CortlandTheme::from_palette(
            crate::theme::AppearanceMode::Light,
            vivid_palette,
        );
        let light_lens = bake_glass_lens(
            GlassLensParams {
                width: 160,
                height: 120,
                radius: 20.0,
                dark: false,
                active: false,
                clarity: GlassClarity::Tinted,
                readable_body: false,
                reduce_transparency: false,
                tint: light_theme.glass_tinted,
                uv_rect: [0.1, 0.1, 0.8, 0.8],
                backdrop_id: 3,
            },
            Some(&dark_backdrop),
        );
        let light_img = image::load_from_memory(light_lens.bytes())
            .expect("light tinted lens decodes")
            .to_rgba8();
        let light_center = luma(
            light_img
                .get_pixel(light_img.width() / 2, light_img.height() / 2)
                .0,
        );
        assert!(
            light_center > 0.70,
            "light tinted glass over dark backdrop must lift for ink contrast, got {light_center:.3}"
        );
    }
}
