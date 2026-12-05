use cortland_core::ArtworkPalette;
use gpui_kit::{Hsla, Rgba, hsla};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppearanceMode {
    Dark,
    Light,
}

#[derive(Debug, Clone, Copy)]
pub struct CortlandTheme {
    pub mode: AppearanceMode,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
    pub background: Hsla,
    pub sidebar_surface: Hsla,
    pub glass_surface: Hsla,
    pub glass_overlay: Hsla,
    pub glass_border: Hsla,
    pub glass_specular: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub ambient_primary: Hsla,
    pub ambient_secondary: Hsla,
    pub accent: Hsla,
}

impl CortlandTheme {
    pub fn from_palette(mode: AppearanceMode, palette: ArtworkPalette) -> Self {
        let dominant = rgb_to_hsla(palette.dominant_rgb, 1.0);
        let secondary = rgb_to_hsla(palette.secondary_rgb, 1.0);
        let raw_accent = rgb_to_hsla(palette.accent_rgb, 1.0);

        match mode {
            AppearanceMode::Dark => Self {
                mode,
                reduce_transparency: false,
                reduce_motion: false,
                background: hsla(240.0 / 360.0, 0.08, 0.085, 1.0),
                sidebar_surface: hsla(240.0 / 360.0, 0.08, 0.115, 0.72),
                glass_surface: hsla(240.0 / 360.0, 0.06, 0.18, 0.56),
                glass_overlay: hsla(240.0 / 360.0, 0.08, 0.16, 0.78),
                glass_border: hsla(0.0, 0.0, 1.0, 0.12),
                glass_specular: hsla(0.0, 0.0, 1.0, 0.22),
                text_primary: hsla(0.0, 0.0, 0.95, 1.0),
                text_secondary: hsla(0.0, 0.0, 0.68, 1.0),
                ambient_primary: hsla(dominant.h, (dominant.s * 0.65).min(0.45), 0.28, 0.36),
                ambient_secondary: hsla(secondary.h, (secondary.s * 0.55).min(0.38), 0.24, 0.24),
                accent: hsla(raw_accent.h, raw_accent.s.clamp(0.45, 0.78), 0.68, 1.0),
            },
            AppearanceMode::Light => Self {
                mode,
                reduce_transparency: false,
                reduce_motion: false,
                background: hsla(40.0 / 360.0, 0.12, 0.965, 1.0),
                sidebar_surface: hsla(40.0 / 360.0, 0.10, 0.985, 0.78),
                glass_surface: hsla(0.0, 0.0, 1.0, 0.68),
                glass_overlay: hsla(0.0, 0.0, 1.0, 0.84),
                glass_border: hsla(240.0 / 360.0, 0.06, 0.18, 0.10),
                glass_specular: hsla(0.0, 0.0, 1.0, 0.78),
                text_primary: hsla(240.0 / 360.0, 0.10, 0.14, 1.0),
                text_secondary: hsla(240.0 / 360.0, 0.06, 0.44, 1.0),
                ambient_primary: hsla(dominant.h, (dominant.s * 0.45).min(0.32), 0.76, 0.24),
                ambient_secondary: hsla(secondary.h, (secondary.s * 0.35).min(0.28), 0.78, 0.18),
                accent: hsla(raw_accent.h, raw_accent.s.clamp(0.45, 0.78), 0.48, 1.0),
            },
        }
    }
}

fn rgb_to_hsla([r, g, b]: [u8; 3], alpha: f32) -> Hsla {
    Rgba {
        r: f32::from(r) / 255.0,
        g: f32::from(g) / 255.0,
        b: f32::from(b) / 255.0,
        a: alpha,
    }
    .into()
}
