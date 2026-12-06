use cortland_core::ArtworkPalette;
use gpui_kit::{Font, FontFallbacks, FontFeatures, FontWeight, Hsla, Pixels, Rgba, font, hsla, px};
use std::sync::{Arc, LazyLock};

pub(crate) const RADIUS_FULL: Pixels = px(9999.);

/// Shared responsive layout metrics derived from the current window width so
/// sidebar, companion panel, center hero, and Now Playing dock scale cleanly
/// together down to the 960px minimum viewport without overflowing or crushing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewportMetrics {
    pub sidebar_w: f32,
    pub companion_w: f32,
    pub stage_w: f32,
}

impl ViewportMetrics {
    pub fn from_window(window: &gpui_kit::Window, companion_open: bool) -> Self {
        let vw = f32::from(window.viewport_size().width).max(760.0);
        let sidebar_w = (vw * 0.17).clamp(184.0, 224.0).round();
        let companion_w = (vw * 0.27).clamp(256.0, 344.0).round();
        let stage_w = (vw - sidebar_w - if companion_open { companion_w } else { 0.0 }).max(320.0);
        Self {
            sidebar_w,
            companion_w,
            stage_w,
        }
    }
}

/// Fixed default Cortland icon/UI accent derived from the "Angel" warm coral-rose palette.
/// Kept uniform across all albums so interactive icons stay visually consistent while
/// ambient backdrops and the Alcove waveform still adapt to each album's artwork.
const DEFAULT_ACCENT_RGB: [u8; 3] = [236, 128, 122];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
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
    pub sidebar_border: Hsla,
    pub sidebar_specular: Hsla,
    pub sidebar_item_hover: Hsla,
    pub sidebar_item_active: Hsla,
    pub glass_pill: Hsla,
    pub glass_pill_hover: Hsla,
    pub glass_border: Hsla,
    pub glass_specular: Hsla,
    pub glass_dock: Hsla,
    pub glass_dock_border: Hsla,
    pub glass_dock_specular: Hsla,
    pub row_divider: Hsla,
    pub row_hover: Hsla,
    pub row_active: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub explicit_badge_bg: Hsla,
    pub explicit_badge_fg: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_text: Hsla,
    pub primary_button_bg: Hsla,
    pub primary_button_fg: Hsla,
    pub lyrics_active: Hsla,
    pub lyrics_past: Hsla,
    pub lyrics_upcoming: Hsla,
    pub lyrics_hover: Hsla,
    pub scrubber_track: Hsla,
    pub scrubber_fill: Hsla,
    pub cover_shadow: Hsla,
    pub dock_shadow_color: Hsla,
}

impl CortlandTheme {
    pub fn from_palette(mode: AppearanceMode, palette: ArtworkPalette) -> Self {
        let dark = mode == AppearanceMode::Dark;
        let pick = |d, l| if dark { d } else { l };

        let dominant = ArtworkTone::from_rgb(palette.dominant_rgb, 16.);
        let vivid = ArtworkTone::from_rgb(DEFAULT_ACCENT_RGB, 18.);

        let white = hsla(0., 0., 1., 1.);
        let ink = oklch(0.18, 0.008, 260.);
        let edge = if dark { white } else { ink };

        let background = if dark {
            oklch(0.115, 0.006, 260.)
        } else {
            oklch(0.965, 0.006, 65.)
        };

        let text_primary = oklch(pick(0.95, 0.16), pick(0.004, 0.008), 260.);
        let text_secondary = oklch(pick(0.68, 0.45), pick(0.006, 0.008), 260.);
        let text_muted = oklch(pick(0.54, 0.56), pick(0.006, 0.008), 260.);
        let explicit_badge_bg = hsla(0., 0., pick(0.58, 0.46), 0.86);
        let explicit_badge_fg = if dark {
            oklch(0.14, 0.004, 260.)
        } else {
            white.alpha(0.96)
        };

        let accent = vivid.color(pick(0.75, 0.52), pick(0.14, 0.17));
        let accent_text = vivid.color(pick(0.84, 0.42), pick(0.13, 0.15));
        let accent_soft = accent.alpha(pick(0.15, 0.11));

        let sidebar_base = if dark {
            dominant.color(0.17, 0.016)
        } else {
            oklch(0.99, 0.004, 65.)
        };
        let pill_base = if dark {
            dominant.color(0.23, 0.014)
        } else {
            oklch(0.995, 0.003, 65.)
        };
        let dock_base = if dark {
            dominant.color(0.19, 0.018)
        } else {
            oklch(0.995, 0.004, 65.)
        };

        Self {
            mode,
            reduce_transparency: false,
            reduce_motion: false,
            background,
            sidebar_surface: sidebar_base,
            sidebar_border: edge.alpha(pick(0.10, 0.09)),
            sidebar_specular: white.alpha(pick(0.16, 0.72)),
            sidebar_item_hover: edge.alpha(pick(0.07, 0.05)),
            sidebar_item_active: edge.alpha(pick(0.11, 0.08)),
            glass_pill: pill_base,
            glass_pill_hover: pill_base,
            glass_border: edge.alpha(pick(0.11, 0.09)),
            glass_specular: white.alpha(pick(0.18, 0.72)),
            glass_dock: dock_base,
            glass_dock_border: edge.alpha(pick(0.15, 0.12)),
            glass_dock_specular: white.alpha(pick(0.28, 0.88)),
            row_divider: edge.alpha(pick(0.055, 0.06)),
            row_hover: edge.alpha(pick(0.065, 0.045)),
            row_active: edge.alpha(pick(0.11, 0.075)),
            text_primary,
            text_secondary,
            text_muted,
            explicit_badge_bg,
            explicit_badge_fg,
            accent,
            accent_soft,
            accent_text,
            primary_button_bg: if dark { white.alpha(0.94) } else { ink },
            primary_button_fg: if dark {
                oklch(0.13, 0.006, 260.)
            } else {
                white
            },
            lyrics_active: text_primary.alpha(0.96),
            lyrics_past: text_primary.alpha(pick(0.22, 0.28)),
            lyrics_upcoming: text_primary.alpha(pick(0.32, 0.36)),
            lyrics_hover: text_primary.alpha(0.68),
            scrubber_track: edge.alpha(pick(0.18, 0.14)),
            scrubber_fill: text_primary.alpha(0.88),
            cover_shadow: hsla(0., 0., 0., pick(0.46, 0.18)),
            dock_shadow_color: hsla(0., 0., 0., pick(0.52, 0.22)),
        }
        .with_accessibility(false, false)
    }

    pub fn with_accessibility(mut self, reduce_transparency: bool, reduce_motion: bool) -> Self {
        self.reduce_transparency = reduce_transparency;
        self.reduce_motion = reduce_motion;

        let surfaces = [
            (&mut self.sidebar_surface, 0.56, 0.72),
            (&mut self.glass_pill, 0.52, 0.72),
            (&mut self.glass_dock, 0.76, 0.86),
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
            .blend(self.glass_specular.alpha(0.10))
            .alpha((pill.a + 0.08).min(0.96));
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
}

/// OpenType features that tune Cal Sans Text UI into crisp, straight, Apple-like geometry:
/// - `ss02`: clean double-story `a`
/// - `ss05`: clean single-story Gothic `g`
/// - `ss07`: straight-spurred Humanist `G`
/// - `ss08`: straight constructed `j` and `y` (removes curvy hooks)
/// - `ss13`: straight vertical-stem `M`
/// - `ss14`: crisp straight constructed `f` and `t` (removes curvy hooks)
/// - `ss16`: clean Grotesk `6` and `9`
/// - `ss19`: straight vertical `l`
/// - `ss20`: sharp horizontal terminals on `Z`/`z`/`5`
/// - `cv20`: straight-stemmed `u` (removes trailing curl)
fn apple_tuned_features(tabular: bool) -> FontFeatures {
    let mut feats = vec![
        ("kern".into(), 1),
        ("calt".into(), 1),
        ("liga".into(), 1),
        ("ss02".into(), 1),
        ("ss05".into(), 1),
        ("ss07".into(), 1),
        ("ss08".into(), 1),
        ("ss13".into(), 1),
        ("ss14".into(), 1),
        ("ss16".into(), 1),
        ("ss19".into(), 1),
        ("ss20".into(), 1),
        ("cv20".into(), 1),
    ];
    if tabular {
        feats.push(("tnum".into(), 1));
    }
    FontFeatures(Arc::new(feats))
}

/// Header font (`Cortland Sans Display` — Cal Sans v2.020 instantiated at opsz=32, GEOM=25,
/// SHRP=100) for album titles, artist headers, and synced lyrics: balanced Apple-like kerning
/// with maximum corner sharpness and straight non-curvy terminals.
pub(crate) fn display_font() -> Font {
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        fallbacks: Some(FontFallbacks(Arc::new(
            [
                "Cortland Sans UI",
                ".AppleSystemUIFont",
                "SF Pro Display",
                "sans-serif",
            ]
            .map(str::to_owned)
            .into(),
        ))),
        features: apple_tuned_features(false),
        weight: FontWeight::SEMIBOLD,
        ..font("Cortland Sans Display")
    });
    FONT.clone()
}

/// UI body font (`Cortland Sans UI` — Cal Sans v2.020 instantiated at opsz=24, GEOM=25,
/// SHRP=100, refined dark-mode weights 400/485/585/680) with straight non-curvy stylistic sets
/// for 11–15px interface chrome, metadata, sidebar, and track lists.
pub(crate) fn ui_font() -> Font {
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        fallbacks: Some(FontFallbacks(Arc::new(
            [
                ".AppleSystemUIFont",
                "SF Pro Text",
                "Segoe UI",
                "sans-serif",
            ]
            .map(str::to_owned)
            .into(),
        ))),
        features: apple_tuned_features(false),
        weight: FontWeight::NORMAL,
        ..font("Cortland Sans UI")
    });
    FONT.clone()
}

/// `Cortland Sans UI` with straight stylistic sets + tabular numerals (`tnum`)
/// for aligned track durations and track indices.
pub(crate) fn tabular_sans_font() -> Font {
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        fallbacks: Some(FontFallbacks(Arc::new(
            [
                ".AppleSystemUIFont",
                "SF Pro Text",
                "Segoe UI",
                "sans-serif",
            ]
            .map(str::to_owned)
            .into(),
        ))),
        features: apple_tuned_features(true),
        weight: FontWeight::NORMAL,
        ..font("Cortland Sans UI")
    });
    FONT.clone()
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
                chroma: 0.15,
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
    fn appearance_preserves_contrast_and_accessibility() {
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
        for mode in [AppearanceMode::Dark, AppearanceMode::Light] {
            let theme = CortlandTheme::from_palette(mode, palette);
            assert!(contrast(theme.text_primary, theme.background) >= 7.0);
            assert!(contrast(theme.accent_text, theme.background) >= 4.5);
            assert!(contrast(theme.primary_button_bg, theme.primary_button_fg) >= 4.5);

            let accessible = theme.with_accessibility(true, true);
            assert!(accessible.sidebar_surface.a >= 0.94);
            assert!(accessible.glass_pill.a >= 0.94);
            assert!(accessible.glass_dock.a >= 0.94);
        }
    }
}
