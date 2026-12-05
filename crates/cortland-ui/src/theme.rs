use cortland_core::ArtworkPalette;
use gpui_kit::{
    BoxShadow, Font, FontFallbacks, FontFeatures, FontWeight, Hsla, Pixels, Rems, Rgba, font, hsla,
    px, rems,
};
use std::sync::{Arc, LazyLock};

pub(crate) const HAIRLINE: Pixels = px(1.);
pub(crate) const RADIUS_FULL: Pixels = px(9999.);
pub(crate) const RADIUS_CARD: Rems = rems(1.);
pub(crate) const SPACING_XS: Rems = rems(0.25);
pub(crate) const SPACING_SM: Rems = rems(0.5);
pub(crate) const METADATA_SIZE: Rems = rems(0.75);
pub(crate) const METADATA_LINE_HEIGHT: f32 = 1.4;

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
    pub text_muted: Hsla,
    pub sidebar_border: Hsla,
    pub sidebar_item_hover: Hsla,
    pub sidebar_item_active: Hsla,
    pub glass_pill: Hsla,
    pub glass_pill_hover: Hsla,
    pub glass_pill_active: Hsla,
    pub glass_dock: Hsla,
    pub glass_dock_border: Hsla,
    pub glass_dock_specular: Hsla,
    pub row_hover: Hsla,
    pub row_active: Hsla,
    pub ambient_primary: Hsla,
    pub ambient_secondary: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_text: Hsla,
    pub primary_button_bg: Hsla,
    pub primary_button_fg: Hsla,
    pub lyrics_surface: Hsla,
    pub lyrics_active: Hsla,
    pub lyrics_inactive: Hsla,
    pub lyrics_hover: Hsla,
    pub badge_bg: Hsla,
    pub badge_border: Hsla,
    pub badge_text: Hsla,
    pub scrubber_track: Hsla,
    pub scrubber_fill: Hsla,
    pub shadow_color: Hsla,
}

impl CortlandTheme {
    pub fn from_palette(mode: AppearanceMode, palette: ArtworkPalette) -> Self {
        let dark = mode == AppearanceMode::Dark;
        let tone = |dark_value, light_value| if dark { dark_value } else { light_value };
        let dominant = ArtworkTone::from_rgb(palette.dominant_rgb, 15.);
        let secondary = ArtworkTone::from_rgb(palette.secondary_rgb, 60.);
        let vivid = ArtworkTone::from_rgb(palette.accent_rgb, 18.);
        let ambient_chroma = tone(0.08, 0.05);
        let white = hsla(0., 0., 1., 1.);
        let ink = oklch(0.20, 0.01, 260.);
        let background = if dark {
            oklch(0.145, 0.008, 260.)
        } else {
            oklch(0.965, 0.006, 60.)
        };
        let glass_surface = if dark {
            dominant.color(0.21, 0.025)
        } else {
            oklch(0.99, 0.004, 60.)
        };
        let glass_overlay = if dark {
            dominant.color(0.24, 0.032)
        } else {
            oklch(0.985, 0.006, 60.)
        };
        let glass_edge = if dark { white } else { ink };
        let glass_border = glass_edge.alpha(tone(0.13, 0.10));
        let text_primary = oklch(tone(0.94, 0.18), tone(0.006, 0.012), 260.);
        let text_secondary = oklch(tone(0.68, 0.46), tone(0.010, 0.012), 260.);
        let accent = vivid.color(tone(0.73, 0.58), tone(0.16, 0.19));
        let accent_text = vivid.color(tone(0.86, 0.43), tone(0.13, 0.15));
        let accent_soft = accent.alpha(tone(0.16, 0.10));

        Self {
            mode,
            reduce_transparency: false,
            reduce_motion: false,
            background,
            sidebar_surface: if dark {
                dominant.color(0.19, 0.030)
            } else {
                oklch(0.985, 0.008, 60.)
            },
            glass_surface,
            glass_overlay,
            glass_border,
            glass_specular: white.alpha(tone(0.22, 0.70)),
            text_primary,
            text_secondary,
            text_muted: oklch(tone(0.65, 0.50), 0.012, 260.),
            sidebar_border: glass_edge.alpha(tone(0.10, 0.08)),
            sidebar_item_hover: glass_edge.alpha(tone(0.07, 0.05)),
            sidebar_item_active: accent_soft,
            glass_pill: glass_surface,
            glass_pill_hover: glass_surface,
            glass_pill_active: glass_surface,
            glass_dock: glass_overlay,
            glass_dock_border: glass_edge.alpha(tone(0.19, 0.14)),
            glass_dock_specular: white.alpha(tone(0.34, 0.88)),
            row_hover: glass_edge.alpha(tone(0.06, 0.045)),
            row_active: accent_soft,
            ambient_primary: dominant
                .color(tone(0.43, 0.83), ambient_chroma)
                .alpha(tone(0.44, 0.36)),
            ambient_secondary: secondary
                .color(tone(0.36, 0.86), ambient_chroma)
                .alpha(tone(0.36, 0.28)),
            accent,
            accent_soft,
            accent_text,
            primary_button_bg: if dark { text_primary } else { accent_text },
            primary_button_fg: if dark { background } else { white },
            lyrics_surface: secondary.color(tone(0.25, 0.95), tone(0.045, 0.025)),
            lyrics_active: text_primary,
            lyrics_inactive: text_primary.alpha(0.34),
            lyrics_hover: text_secondary,
            badge_bg: glass_edge.alpha(tone(0.08, 0.045)),
            badge_border: glass_border,
            badge_text: text_secondary,
            scrubber_track: glass_edge.alpha(tone(0.20, 0.16)),
            scrubber_fill: accent,
            shadow_color: hsla(0., 0., 0., tone(0.44, 0.24)),
        }
        .with_accessibility(false, false)
    }

    pub fn with_accessibility(mut self, reduce_transparency: bool, reduce_motion: bool) -> Self {
        self.reduce_transparency = reduce_transparency;
        self.reduce_motion = reduce_motion;

        let surfaces = [
            (&mut self.sidebar_surface, 0.72, 0.78),
            (&mut self.glass_surface, 0.62, 0.72),
            (&mut self.glass_overlay, 0.72, 0.80),
            (&mut self.glass_pill, 0.62, 0.72),
            (&mut self.glass_dock, 0.80, 0.86),
            (&mut self.lyrics_surface, 0.74, 0.78),
        ];
        for (paint, dark_alpha, light_alpha) in surfaces {
            let alpha = match self.mode {
                AppearanceMode::Dark => dark_alpha,
                AppearanceMode::Light => light_alpha,
            };
            paint.a = if reduce_transparency {
                paint.a.max(0.94)
            } else {
                alpha
            };
        }
        let pill = self.glass_pill;
        self.glass_pill_hover = pill
            .alpha(1.)
            .blend(self.glass_specular.alpha(0.08))
            .alpha(pill.a);
        self.glass_pill_active = pill.alpha(1.).blend(self.accent_soft).alpha(pill.a);
        self
    }

    pub fn with_palette(self, palette: ArtworkPalette) -> Self {
        Self::from_palette(self.mode, palette)
            .with_accessibility(self.reduce_transparency, self.reduce_motion)
    }

    pub fn toggled_mode(self, palette: ArtworkPalette) -> Self {
        let mode = match self.mode {
            AppearanceMode::Dark => AppearanceMode::Light,
            AppearanceMode::Light => AppearanceMode::Dark,
        };
        Self::from_palette(mode, palette)
            .with_accessibility(self.reduce_transparency, self.reduce_motion)
    }

    pub(crate) fn dock_shadow(self) -> BoxShadow {
        BoxShadow::new(Pixels::ZERO, px(20.), self.shadow_color).blur_radius(px(52.))
    }

    pub(crate) fn artwork_rim(self) -> Hsla {
        self.glass_specular.opacity(0.65)
    }
}

pub(crate) fn metadata_font() -> Font {
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        fallbacks: Some(FontFallbacks(Arc::new(
            ["SF Mono", "Consolas", "DejaVu Sans Mono", "monospace"]
                .map(str::to_owned)
                .into(),
        ))),
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        weight: FontWeight::MEDIUM,
        ..font("JetBrains Mono")
    });
    FONT.clone()
}

pub(crate) fn artwork_colors(palette: ArtworkPalette) -> [Hsla; 3] {
    [
        ArtworkTone::from_rgb(palette.dominant_rgb, 15.).color(0.46, 0.18),
        ArtworkTone::from_rgb(palette.secondary_rgb, 60.).color(0.30, 0.15),
        ArtworkTone::from_rgb(palette.accent_rgb, 18.).color(0.79, 0.19),
    ]
}

struct ArtworkTone {
    hue: f32,
    chroma: f32,
}

impl ArtworkTone {
    fn from_rgb(rgb: [u8; 3], fallback_hue: f32) -> Self {
        let [r, g, b] = rgb.map(|channel| srgb_to_linear(f32::from(channel) / 255.));
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        let chroma = a.hypot(b);

        if chroma < 0.01 {
            return Self {
                hue: fallback_hue,
                chroma: 0.18,
            };
        }
        Self {
            hue: b.atan2(a).to_degrees(),
            chroma,
        }
    }

    fn color(&self, lightness: f32, chroma_limit: f32) -> Hsla {
        oklch(lightness, self.chroma.min(chroma_limit), self.hue)
    }
}

fn srgb_to_linear(channel: f32) -> f32 {
    if channel <= 0.04045 {
        channel / 12.92
    } else {
        ((channel + 0.055) / 1.055).powf(2.4)
    }
}

fn oklch(lightness: f32, chroma: f32, hue: f32) -> Hsla {
    let (sin, cos) = hue.to_radians().sin_cos();
    let linear_rgb = |chroma: f32| {
        let a = chroma * cos;
        let b = chroma * sin;
        let l = (lightness + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
        let m = (lightness - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
        let s = (lightness - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
        [
            4.076_741_7 * l - 3.307_711_6 * m + 0.230_969_94 * s,
            -1.268_438 * l + 2.609_757_4 * m - 0.341_319_38 * s,
            -0.004_196_086_3 * l - 0.703_418_6 * m + 1.707_614_7 * s,
        ]
    };
    let in_gamut = |rgb: [f32; 3]| rgb.into_iter().all(|value| (0. ..=1.).contains(&value));
    let mut rgb = linear_rgb(chroma);
    if !in_gamut(rgb) {
        // Lower chroma at fixed lightness and hue to keep saturated artwork recognizable.
        let (mut low, mut high) = (0., chroma);
        for _ in 0..12 {
            let middle = (low + high) * 0.5;
            if in_gamut(linear_rgb(middle)) {
                low = middle;
            } else {
                high = middle;
            }
        }
        rgb = linear_rgb(low);
    }
    let [r, g, b] = rgb.map(|channel| {
        if channel <= 0.003_130_8 {
            channel * 12.92
        } else {
            1.055 * channel.powf(1. / 2.4) - 0.055
        }
    });
    Rgba { r, g, b, a: 1. }.into()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appearance_sets_canvas_and_readable_accents() {
        let luminance = |color: Hsla| {
            let Rgba { r, g, b, .. } = color.into();
            0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
        };
        let contrast = |first, second| {
            let a = luminance(first);
            let b = luminance(second);
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };
        let palette = ArtworkPalette::default();
        let dark = CortlandTheme::from_palette(AppearanceMode::Dark, palette);
        let light = CortlandTheme::from_palette(AppearanceMode::Light, palette);
        assert!(luminance(dark.background) < luminance(light.background));
        assert!(dark.glass_specular.a < light.glass_specular.a);

        for accent_rgb in [[255, 0, 0], [0, 255, 0], [0, 0, 255], [128; 3]] {
            let palette = ArtworkPalette {
                accent_rgb,
                ..palette
            };
            for mode in [AppearanceMode::Dark, AppearanceMode::Light] {
                let theme = CortlandTheme::from_palette(mode, palette);
                let canvas = theme
                    .background
                    .blend(theme.ambient_primary)
                    .blend(theme.ambient_secondary);
                let ratio = contrast(theme.accent_text, canvas.blend(theme.row_active));
                assert!(ratio >= 4.5, "{mode:?}, {accent_rgb:?}: {ratio:.2}");
                assert!(contrast(theme.primary_button_bg, theme.primary_button_fg) >= 4.5);
            }
        }
    }

    #[test]
    fn transparency_can_be_reduced_and_restored() {
        for mode in [AppearanceMode::Dark, AppearanceMode::Light] {
            let palette = ArtworkPalette::default();
            let theme = CortlandTheme::from_palette(mode, palette);
            let accessible = theme.with_accessibility(true, true);
            for surface in [
                accessible.sidebar_surface,
                accessible.glass_surface,
                accessible.glass_overlay,
                accessible.glass_pill,
                accessible.glass_pill_hover,
                accessible.glass_pill_active,
                accessible.glass_dock,
                accessible.lyrics_surface,
            ] {
                assert!(surface.a >= 0.94);
            }
            assert_eq!(accessible.glass_specular, theme.glass_specular);
            assert_eq!(
                accessible.lyrics_surface.alpha(1.),
                theme.lyrics_surface.alpha(1.)
            );
            assert_eq!(
                accessible.with_accessibility(false, false).glass_pill,
                theme.glass_pill
            );

            let updated = accessible.with_palette(ArtworkPalette {
                secondary_rgb: [0, 180, 90],
                ..palette
            });
            assert_ne!(updated.lyrics_surface, accessible.lyrics_surface);
            assert_eq!(updated.mode, mode);
            let toggled = updated.toggled_mode(palette);
            assert_ne!(toggled.mode, mode);
            for theme in [updated, toggled] {
                assert!(theme.reduce_transparency && theme.reduce_motion);
                assert!(theme.lyrics_surface.a >= 0.94);
            }
        }
    }
}
