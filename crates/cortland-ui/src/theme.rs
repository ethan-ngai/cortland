use cortland_core::{
    AccentMode, AppearanceSettings, ArtworkPalette, FavoriteIconStyle, LyricTextSize,
    ThemePreference,
};
use gpui_kit::{
    Font, FontFallbacks, FontFeatures, FontWeight, Hsla, Pixels, Rems, Rgba, TextSystem,
    WindowAppearance, base::input::InputEditorStyle, font, hsla, px, rems, rgb,
};
use std::sync::{Arc, LazyLock, OnceLock};

pub(crate) const SIDEBAR_RAIL_WIDTH: f32 = 64.0;
pub const AMBIENT_GRADIENT_ANGLE: f32 = 155.;
pub(crate) const STAGE_SCROLL_EDGE_LENGTHS: [Pixels; 2] = [px(58.), px(42.)];
pub(crate) const ARTIST_HERO_EDGE_LENGTH: Rems = rems(4.5);
pub(crate) const ARTIST_WORDMARK_MAX_WIDTH: Rems = rems(42.);
pub(crate) const ARTIST_WORDMARK_HEIGHT_RATIO: f32 = 1.88;
pub(crate) const MUSIC_VIDEO_CARD_WIDTH: Rems = rems(15.);
pub(crate) const MUSIC_VIDEO_ARTWORK_SIZE: (u32, u32) = (576, 324);
pub(crate) const MIX_ARTWORK_SIZE: (u32, u32) = (480, 640);
pub(crate) const ARTWORK_CAPTION_INSET: Rems = rems(1.);
pub(crate) const ARTWORK_CAPTION_LINE_HEIGHT: f32 = 0.9;
pub(crate) const ARTWORK_CAPTION_LINES: usize = 3;
pub(crate) const BROWSE_COVER_TILE_SCALE: f32 = 1.1;
pub(crate) const BROWSE_COVER_TITLE_SIZE: Rems = rems(0.7865);
pub(crate) const BROWSE_COVER_SUBTITLE_SIZE: Rems = rems(0.6881875);
pub(crate) const BROWSE_COVER_CAPTION_GAP: Rems = rems(0.0625);
pub(crate) const ALBUM_METADATA_SIZE: Rems = rems(0.8125);
pub(crate) const AUDIO_QUALITY_TEXT_SIZE: Rems = rems(0.71875);
pub(crate) const AUDIO_QUALITY_LINE_HEIGHT: Rems = rems(0.9375);
pub(crate) const BROWSE_PAGE_TITLE_SIZE: Rems = rems(2.);

pub(crate) fn browse_page_inset(stage_width: f32) -> Rems {
    if stage_width < 600. {
        rems(1.125)
    } else {
        rems(2.)
    }
}
pub(crate) const LYRICS_EMPTY_ICON_SIZE: Rems = rems(2.);
pub(crate) const LYRICS_SCROLL_EDGE_LENGTHS: [Pixels; 2] = [px(54.), px(52.)];
pub(crate) const QUEUE_SCROLL_EDGE_LENGTHS: [Pixels; 2] = [px(54.), px(38.)];
pub(crate) const SHELF_SCROLL_EDGE_LENGTHS: [Pixels; 2] = [px(36.), px(48.)];
pub(crate) const SHELF_HEADING_ARTWORK_SIZE: Rems = rems(3.75);
pub(crate) const SHELF_HEADING_ARTWORK_TITLE_SIZE: Rems = rems(1.375);
pub(crate) const SHELF_HEADING_PORTRAIT_SIZE: Rems = rems(1.625);
pub(crate) const SHELF_HEADING_EYEBROW_SIZE: Rems = rems(0.9375);
pub(crate) const COMPACT_SCROLL_EDGE_LENGTHS: [Pixels; 2] = [px(24.); 2];
pub(crate) const APP_MENU_HEIGHT: Rems = rems(2.);
pub(crate) const APP_MENU_POPUP_RADIUS: Pixels = px(12.);
pub const TRAFFIC_LIGHT_INSET: Pixels = px(16.0);
#[cfg(target_os = "macos")]
pub(crate) const TRAFFIC_LIGHT_CLEAR_RIGHT: Pixels = px(84.0);
#[cfg(target_os = "macos")]
pub(crate) const TRAFFIC_LIGHT_CLEAR_BOTTOM: Pixels = px(40.0);
#[cfg(target_os = "macos")]
pub(crate) const TRAFFIC_LIGHT_CLEAR_GAP: Pixels = px(8.0);
pub(crate) const SQUIRCLE_EXPONENT: f32 = 4.6;
pub(crate) const ARTWORK_CORNER_FRACTION: f32 = 0.16;
pub(crate) const SEARCH_PREVIEW_RADIUS: Rems = rems(5.);
pub(crate) const ITEM_MENU_RADIUS: Rems = rems(1.625);
pub(crate) const ITEM_MENU_INSET: Rems = rems(0.625);
pub(crate) const ITEM_MENU_MAX_WIDTH: Rems = rems(20.);
pub(crate) const ITEM_MENU_VERTICAL_INSET: Rems = rems(0.375);
pub(crate) const ITEM_MENU_DIVIDER_PADDING: Rems = rems(0.25);
pub(crate) const ITEM_MENU_DIVIDER_THICKNESS: Pixels = px(1.);
pub(crate) const ITEM_MENU_ICON_SIZE: Rems = rems(1.);
pub(crate) const ITEM_MENU_TEXT_SIZE: Rems = rems(0.8125);
pub(crate) const ITEM_MENU_TEXT_LINE_HEIGHT: Rems = rems(1.);
pub(crate) const ITEM_MENU_SUBTITLE_SIZE: Rems = rems(0.6875);
pub(crate) const ITEM_MENU_SUBTITLE_LINE_HEIGHT: Rems = rems(0.875);
pub(crate) const ITEM_MENU_ROW_HEIGHT: Rems = rems(1.875);
pub(crate) const ITEM_MENU_SUBTITLE_ROW_HEIGHT: Rems = rems(2.5);
pub(crate) const ITEM_MENU_ROW_PADDING: Rems = rems(0.5);
pub(crate) const ITEM_MENU_ICON_GAP: Rems = rems(0.5);
pub(crate) const ITEM_MENU_QUICK_SIZE: Rems = rems(2.);
pub(crate) const ITEM_MENU_ARTWORK_SIZE: Rems = rems(1.25);
pub(crate) const ITEM_MENU_SUBMENU_GAP: Rems = rems(0.25);
pub(crate) const TOP_RESULT_RADIUS: Pixels = px(16.);
pub(crate) const SONG_ARTWORK_GLYPH: Hsla = hsla(0., 0., 1., 0.96);
pub(crate) const SONG_ARTWORK_DIM: f32 = 0.44;
pub(crate) const SONG_ARTWORK_WAVEFORM_SHADOW: Hsla = hsla(0., 0., 0., 0.55);
pub(crate) const SONG_ROW_HEIGHT: f32 = 3.625;
pub(crate) const ARTIST_LATEST_RELEASE_INSET: Rems = rems(0.5);
pub(crate) const ARTIST_LATEST_RELEASE_HEIGHT: Rems = rems(3. * SONG_ROW_HEIGHT);
pub(crate) const ARTIST_LATEST_RELEASE_WIDTH: Rems = rems(19.625);
pub(crate) const SONG_ROW_RADIUS: Pixels = px(10.);
pub(crate) const SONG_ROW_ARTWORK_INSET: f32 = 0.875;
pub(crate) const SONG_ROW_TITLE_SIZE: f32 = 0.84375;
pub(crate) const SONG_ROW_SUBTITLE_SIZE: f32 = 0.75;
pub(crate) const SONG_ROW_TEXT_LINE_HEIGHT: f32 = 1.15;
pub(crate) const SONG_ROW_TEXT_TOP_PADDING: f32 = 0.25;
pub(crate) const EXPLICIT_BADGE_SIZE: Rems = rems(0.625);
pub(crate) const EXPLICIT_BADGE_GAP: Rems = rems(0.375);
// The bundled glyph's visible outline occupies 0.68em.
pub(crate) const EXPLICIT_BADGE_FONT_SIZE: Rems = rems(EXPLICIT_BADGE_SIZE.0 / 0.68);
pub const SIGN_IN_WIDTH: Pixels = px(328.);
pub const SIGN_IN_FIELD_HEIGHT: Pixels = px(44.);
pub const RADIUS_FULL: Pixels = px(9999.);
pub(crate) const TOOLTIP_RADIUS: Rems = rems(0.5);
pub(crate) const TOOLTIP_TEXT_SIZE: Pixels = px(12.0);
pub(crate) const LOADING_INDICATOR_COMPACT: f32 = 0.875;
pub(crate) const LOADING_INDICATOR_INLINE: f32 = 1.125;
pub(crate) const LOADING_INDICATOR_CENTERED: f32 = 1.5;
pub(crate) const FULLSCREEN_CHROME_BUTTON: Pixels = px(36.);
pub(crate) const FULLSCREEN_CHROME_INSET: Rems = rems(1.);
pub(crate) const FULLSCREEN_STAGE_ASPECT: f32 = 2.4;
pub(crate) const FULLSCREEN_LYRICS_MIN_WIDTH: Rems = rems(25.);
pub(crate) const FULLSCREEN_LYRICS_MAX_WIDTH: Rems = rems(68.);
pub(crate) const FULLSCREEN_QUEUE_MAX_WIDTH: Rems = rems(54.);
pub(crate) const FULLSCREEN_TRANSPORT_MAX_WIDTH: Rems = rems(40.);
pub(crate) const FULLSCREEN_PORTRAIT_TRANSPORT_MAX_WIDTH: Rems = rems(36.);
pub(crate) const FULLSCREEN_TRACK_HEIGHT: Rems = rems(3.5);
pub(crate) const FULLSCREEN_SCRUB_HEIGHT: Pixels = px(16.);
pub(crate) const FULLSCREEN_COMPACT_COVER_SIZE: Rems = rems(3.);
pub(crate) const FULLSCREEN_COMPACT_TITLE_SIZE: Rems = rems(1.125);
pub(crate) const FULLSCREEN_COMPACT_ARTIST_SIZE: Rems = rems(0.875);
pub(crate) const FULLSCREEN_PORTRAIT_TARGET: Pixels = px(44.);
pub(crate) const FULLSCREEN_PORTRAIT_SCRUB_HEIGHT: Pixels = px(28.);
pub(crate) const FULLSCREEN_PORTRAIT_TRACK_HEIGHT: Rems = rems(4.375);

pub(crate) fn fullscreen_chrome_height(rem: Pixels) -> Pixels {
    FULLSCREEN_CHROME_BUTTON + FULLSCREEN_CHROME_INSET.to_pixels(rem)
}

pub(crate) const FULLSCREEN_TITLE_SIZE: Rems = rems(1.375);
pub(crate) const FULLSCREEN_ARTIST_SIZE: Rems = rems(1.);
pub(crate) const FULLSCREEN_TIME_SIZE: Rems = rems(0.75);

pub(crate) fn fullscreen_lyric_size(panel_width: f32, text_scale: f32) -> f32 {
    (panel_width * 0.059).clamp(28. * text_scale.min(1.), 48. * text_scale)
}

pub(crate) fn lyric_text_scale(size: LyricTextSize) -> f32 {
    match size {
        LyricTextSize::Small => 0.85,
        LyricTextSize::Default => 1.,
        LyricTextSize::Large => 1.15,
    }
}

pub(crate) const DOCK_HEIGHT: Pixels = px(76.);
pub(crate) const DOCK_RADIUS: Pixels = px(37.5);
pub(crate) const DOCK_EXPAND_TOP_INSET: Rems = rems(0.25);
pub(crate) const DOCK_EXPAND_HIT_HEIGHT: Rems = rems(1.);
pub(crate) const DOCK_TITLE_SIZE: Pixels = px(14.);
pub(crate) const DOCK_TITLE_LINE_HEIGHT: Pixels = px(16.);
pub(crate) const DOCK_ARTIST_SIZE: Pixels = px(12.5);
pub(crate) const DOCK_ARTIST_LINE_HEIGHT: Pixels = px(14.);
pub(crate) const DOCK_COVER_SIZE: Pixels = px(36.);
pub(crate) const DOCK_COVER_RADIUS: Pixels = px(7.);
pub(crate) const DOCK_SKIP_ICON_SIZE: f32 = 22.5;
pub(crate) const DOCK_PLAY_ICON_SIZE: f32 = 27.;
pub(crate) const DOCK_RIGHT_ICON_SIZE: f32 = 18.5;
pub(crate) const DOCK_SKIP_TRAVEL: Pixels = px(24.);
pub(crate) const SEARCH_PALETTE: ArtworkPalette = ArtworkPalette {
    dominant_rgb: [80, 83, 90],
    secondary_rgb: [46, 49, 56],
    accent_rgb: DEFAULT_ACCENT_RGB,
};

/// Shared responsive layout metrics derived from the current window width so
/// sidebar, companion panel, center hero, and Now Playing dock scale cleanly
/// together down to the 960px minimum viewport without overflowing or crushing.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ViewportMetrics {
    pub sidebar_w: f32,
    pub companion_w: f32,
    pub companion_expansion: f32,
    pub stage_w: f32,
}

impl ViewportMetrics {
    pub fn from_window(
        window: &gpui_kit::Window,
        companion_expansion: f32,
        sidebar_expansion: f32,
    ) -> Self {
        Self::for_width(
            window.viewport_size().width.into(),
            companion_expansion,
            sidebar_expansion,
        )
    }

    fn for_width(width: f32, companion_expansion: f32, sidebar_expansion: f32) -> Self {
        let vw = width.max(760.0);
        let expanded_w = (vw * 0.17).clamp(184.0, 224.0).round();
        let sidebar_w = SIDEBAR_RAIL_WIDTH + (expanded_w - SIDEBAR_RAIL_WIDTH) * sidebar_expansion;
        let companion_w = (vw * 0.27).clamp(256.0, 344.0).round();
        let stage_w = (vw - sidebar_w - companion_w * companion_expansion).max(320.0);
        Self {
            sidebar_w,
            companion_w,
            companion_expansion,
            stage_w,
        }
    }
}

#[test]
fn stage_tracks_both_panel_springs_through_reversals() {
    for left in [0., 0.25, 0.8, 1.] {
        let closed = ViewportMetrics::for_width(1280., 0., left);
        for right in [0., 0.25, 0.75, 0.5, 1., 0.] {
            let m = ViewportMetrics::for_width(1280., right, left);
            assert_eq!(m.stage_w, closed.stage_w - m.companion_w * right);
            assert!((m.sidebar_w + m.stage_w + m.companion_w * right - 1280.).abs() < 0.001);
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

impl AppearanceMode {
    /// Compress only tones that compete with the fullscreen foreground.
    pub(crate) fn fullscreen_exposure(self, luma: f32) -> Rgba {
        let (target, competing) = match self {
            Self::Dark => (0., luma),
            Self::Light => (1., 1. - luma),
        };
        Rgba {
            r: target,
            g: target,
            b: target,
            a: (competing - 0.28).max(0.) * 0.56,
        }
    }

    pub fn from_window(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
        }
    }
}

#[derive(Debug, Clone, Copy)]
pub struct CortlandTheme {
    pub mode: AppearanceMode,
    accent_mode: AccentMode,
    pub(crate) favorite_icon: FavoriteIconStyle,
    ambient_backdrop: bool,
    pub increase_contrast: bool,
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
    pub glass_frosted: Hsla,
    pub glass_tinted: Hsla,
    pub sheet_scrim: Hsla,
    pub artwork_scrim: Hsla,
    pub artwork_foreground: Hsla,
    pub row_divider: Hsla,
    pub row_hover: Hsla,
    pub row_active: Hsla,
    pub text_primary: Hsla,
    pub text_secondary: Hsla,
    pub text_muted: Hsla,
    pub dock_metadata: Hsla,
    pub destructive_text: Hsla,
    pub explicit_badge_fill: Hsla,
    pub accent: Hsla,
    pub accent_soft: Hsla,
    pub accent_text: Hsla,
    pub primary_button_bg: Hsla,
    pub primary_button_fg: Hsla,
    pub lyrics_active: Hsla,
    pub lyrics_active_unsung: Hsla,
    pub lyrics_past: Hsla,
    pub lyrics_upcoming: Hsla,
    pub lyrics_hover: Hsla,
    pub scrubber_track: Hsla,
    pub scrubber_fill: Hsla,
    pub cover_shadow: Hsla,
    pub dock_shadow_color: Hsla,
    pub settings_surface: Hsla,
    pub settings_nav_bg: Hsla,
    pub settings_card_bg: Hsla,
    pub settings_card_border: Hsla,
    pub settings_control_bg: Hsla,
    pub settings_control_hover: Hsla,
    pub settings_selection: Hsla,
    pub settings_selection_pressed: Hsla,
    pub settings_dropdown_bg: Hsla,
    pub toggle_track_off: Hsla,
    pub toggle_thumb: Hsla,
}

fn fullscreen_field_range(mode: AppearanceMode) -> [f32; 2] {
    match mode {
        AppearanceMode::Dark => [0.04, 0.38],
        AppearanceMode::Light => [0.66, 0.98],
    }
}

impl CortlandTheme {
    pub(crate) fn fullscreen_controls(mut self) -> Self {
        self.text_secondary =
            self.text_primary
                .alpha(if self.increase_contrast { 1. } else { 0.94 });
        self.scrubber_track =
            self.text_primary
                .alpha(if self.increase_contrast { 0.6 } else { 0.4 });
        self
    }

    pub(crate) fn fullscreen_ambient(self, artwork: [Hsla; 2]) -> [Hsla; 2] {
        if !self.ambient_backdrop {
            return [self.background; 2];
        }
        let weights = match self.mode {
            AppearanceMode::Dark => [0.31, 0.33],
            AppearanceMode::Light => [0.23, 0.28],
        };
        std::array::from_fn(|i| self.background.blend(artwork[i].alpha(weights[i])))
    }

    pub(crate) fn fullscreen_spill_opacity(self) -> f32 {
        match (self.ambient_backdrop, self.mode) {
            (false, _) => 0.,
            (true, AppearanceMode::Dark) => 0.76,
            (true, AppearanceMode::Light) => 0.48,
        }
    }

    pub(crate) fn fullscreen_credit_color(self) -> Hsla {
        let bounds = fullscreen_field_range(self.mode).map(|value| hsla(0., 0., value, 1.));
        self.lyrics_credit_color(if self.ambient_backdrop {
            bounds
        } else {
            [self.background; 2]
        })
    }

    pub(crate) fn lyrics_credit_color(self, stops: [Hsla; 2]) -> Hsla {
        let [top, bottom] = stops.map(relative_luminance);
        // Neutral OKLCH has luminance L³. Match the more demanding gradient stop.
        let lightness = match self.mode {
            AppearanceMode::Dark => (4.5 * (top.max(bottom) + 0.05) - 0.05)
                .cbrt()
                .clamp(0.77, 1.),
            AppearanceMode::Light => ((top.min(bottom) + 0.05) / 4.5 - 0.05)
                .cbrt()
                .clamp(0., 0.40),
        };
        oklch(lightness, 0., 260.)
    }

    pub(crate) fn queue_swipe_background(self, play_next: f32) -> Hsla {
        let append = rgb(0xf5a95a);
        let next = rgb(0x8494f9);
        let tint = Hsla::from(append.blend(next.alpha(play_next)));
        if self.reduce_transparency || self.reduce_motion {
            self.settings_surface.blend(tint.alpha(0.16))
        } else {
            self.row_active
                .blend(self.row_hover)
                .blend(tint.alpha(0.55))
                .alpha(0.30)
        }
    }

    pub fn search_input_style(self) -> InputEditorStyle {
        InputEditorStyle {
            foreground: self.text_primary,
            muted_foreground: self.text_muted,
            selection: self.accent.alpha(0.32),
            // Keep the native caret in the ordered paint pass above the glass.
            caret: self.accent_text.alpha(0.99),
            ..InputEditorStyle::default()
        }
    }

    pub fn from_palette(mode: AppearanceMode, palette: ArtworkPalette) -> Self {
        Self::from_palette_with_accent(
            mode,
            palette,
            AccentMode::CortlandCoral,
            true,
            FavoriteIconStyle::default(),
        )
    }

    pub fn from_settings(
        settings: &AppearanceSettings,
        system_mode: AppearanceMode,
        palette: ArtworkPalette,
    ) -> Self {
        let mode = match settings.theme_mode {
            ThemePreference::System => system_mode,
            ThemePreference::Dark => AppearanceMode::Dark,
            ThemePreference::Light => AppearanceMode::Light,
        };
        Self::from_palette_with_accent(
            mode,
            palette,
            settings.accent_mode,
            settings.ambient_backdrop,
            settings.favorite_icon,
        )
        .with_accessibility(settings.reduce_transparency, settings.reduce_motion)
        .with_contrast(settings.increase_contrast)
    }

    fn from_palette_with_accent(
        mode: AppearanceMode,
        palette: ArtworkPalette,
        accent_mode: AccentMode,
        ambient_backdrop: bool,
        favorite_icon: FavoriteIconStyle,
    ) -> Self {
        let dark = mode == AppearanceMode::Dark;
        let pick = |d, l| if dark { d } else { l };

        let dominant = if ambient_backdrop {
            ArtworkTone::from_rgb(palette.dominant_rgb, 16.)
        } else {
            ArtworkTone {
                hue: 0.,
                chroma: 0.,
            }
        };
        let surface_chroma = |chroma| if ambient_backdrop { chroma } else { 0. };
        let accent_rgb = match accent_mode {
            AccentMode::CortlandCoral => DEFAULT_ACCENT_RGB,
            AccentMode::MatchAlbum => palette.accent_rgb,
        };
        let vivid = ArtworkTone::from_rgb(accent_rgb, 18.);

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

        let accent = vivid.color(pick(0.75, 0.52), pick(0.14, 0.17));
        let accent_text = vivid.color(pick(0.84, 0.42), pick(0.13, 0.15));
        let accent_soft = accent.alpha(pick(0.15, 0.11));

        let sidebar_base = oklch(pick(0.17, 0.99), 0., 0.);
        let pill_base = if dark {
            dominant.color(0.23, 0.014)
        } else {
            oklch(0.995, surface_chroma(0.003), 65.)
        };
        let dock_base = if dark {
            dominant.color(0.19, 0.018)
        } else {
            oklch(0.995, surface_chroma(0.004), 65.)
        };
        let settings_surface = if dark {
            oklch(0.145, 0.005, 260.)
        } else {
            oklch(0.98, 0.004, 65.)
        };
        let settings_dropdown_bg = if dark {
            oklch(0.185, 0.006, 260.)
        } else {
            oklch(0.992, 0.004, 65.)
        };

        Self {
            mode,
            accent_mode,
            favorite_icon,
            ambient_backdrop,
            increase_contrast: false,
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
            glass_frosted: oklch(pick(0.19, 0.995), 0., 0.),
            glass_tinted: if dark {
                oklch(0.28, 0., 0.)
            } else {
                dominant.color(0.955, 0.006)
            },
            sheet_scrim: hsla(0., 0., 0., 0.52),
            artwork_scrim: hsla(0., 0., 0., 0.82),
            artwork_foreground: hsla(0., 0., 1., 0.97),
            row_divider: edge.alpha(pick(0.055, 0.06)),
            row_hover: edge.alpha(pick(0.065, 0.045)),
            row_active: edge.alpha(pick(0.11, 0.075)),
            text_primary,
            text_secondary,
            text_muted,
            dock_metadata: hsla(0., 0., pick(176. / 255., 76. / 255.), 1.),
            destructive_text: oklch(pick(0.77, 0.48), 0.17, 24.),
            explicit_badge_fill: edge.grayscale(),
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
            lyrics_active_unsung: text_primary.alpha(pick(0.46, 0.48)),
            lyrics_past: text_primary.alpha(pick(0.22, 0.28)),
            lyrics_upcoming: text_primary.alpha(pick(0.32, 0.36)),
            lyrics_hover: text_primary.alpha(0.68),
            scrubber_track: edge.alpha(pick(0.18, 0.14)),
            scrubber_fill: text_primary.alpha(0.88),
            cover_shadow: hsla(0., 0., 0., pick(0.46, 0.18)),
            dock_shadow_color: hsla(0., 0., 0., pick(0.52, 0.22)),
            settings_surface,
            settings_nav_bg: if dark {
                oklch(0.125, 0.005, 260.)
            } else {
                oklch(0.955, 0.005, 65.)
            },
            settings_card_bg: if dark {
                oklch(0.175, 0.005, 260.)
            } else {
                oklch(0.995, 0.003, 65.)
            },
            settings_card_border: edge.alpha(pick(0.09, 0.08)),
            settings_control_bg: edge.alpha(pick(0.075, 0.055)),
            settings_control_hover: edge.alpha(pick(0.13, 0.095)),
            settings_selection: white.alpha(pick(0.14, 0.94)),
            settings_selection_pressed: white.alpha(pick(0.20, 0.76)),
            settings_dropdown_bg,
            toggle_track_off: edge.alpha(pick(0.18, 0.16)),
            toggle_thumb: white.alpha(0.96),
        }
        .with_accessibility(false, false)
    }

    pub fn with_accessibility(mut self, reduce_transparency: bool, reduce_motion: bool) -> Self {
        self.reduce_transparency = reduce_transparency;
        self.reduce_motion = reduce_motion;
        self.explicit_badge_fill.a = if reduce_transparency { 1. } else { 0.59 };

        let surfaces = [
            (&mut self.sidebar_surface, 0.56, 0.72),
            (&mut self.glass_pill, 0.52, 0.72),
            (&mut self.glass_dock, 0.76, 0.86),
            (&mut self.glass_tinted, 0.22, 0.48),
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

    // Apply to freshly built tokens so palette and appearance changes never compound contrast.
    fn with_contrast(mut self, enabled: bool) -> Self {
        if !enabled {
            return self;
        }
        self.increase_contrast = true;
        let dark = self.mode == AppearanceMode::Dark;
        let ink = hsla(0., 0., if dark { 1. } else { 0. }, 1.);
        self.text_primary = ink;
        self.text_secondary = oklch(if dark { 0.89 } else { 0.27 }, 0.006, 260.);
        self.text_muted = oklch(if dark { 0.78 } else { 0.38 }, 0.006, 260.);
        self.dock_metadata = self.text_secondary;
        self.lyrics_active = ink;
        self.lyrics_active_unsung = ink.alpha(0.78);
        self.lyrics_hover = ink.alpha(0.9);
        self.lyrics_past = ink.alpha(0.64);
        self.lyrics_upcoming = ink.alpha(0.7);
        self.scrubber_fill = ink;
        self.scrubber_track = ink.alpha(0.48);
        self.row_divider = ink.alpha(0.28);
        self.row_hover = ink.alpha(0.12);
        self.row_active = ink.alpha(0.19);
        self.sidebar_item_hover = self.row_hover;
        self.sidebar_item_active = self.row_active;
        self.sidebar_border = ink.alpha(0.4);
        self.glass_border = self.sidebar_border;
        self.glass_dock_border = self.sidebar_border;
        self.settings_card_border = self.sidebar_border;
        self.toggle_track_off = ink.alpha(0.52);
        self
    }

    pub(crate) fn favorite_icon_color(self, style: FavoriteIconStyle) -> Hsla {
        match (style, self.mode) {
            (FavoriteIconStyle::Heart, AppearanceMode::Dark) => oklch(0.72, 0.205, 24.),
            (FavoriteIconStyle::Heart, AppearanceMode::Light) => oklch(0.54, 0.205, 26.),
            (FavoriteIconStyle::Star, AppearanceMode::Dark) => oklch(0.86, 0.155, 94.),
            (FavoriteIconStyle::Star, AppearanceMode::Light) => oklch(0.55, 0.118, 90.),
        }
    }

    pub fn with_palette(self, palette: ArtworkPalette) -> Self {
        Self::from_palette_with_accent(
            self.mode,
            palette,
            self.accent_mode,
            self.ambient_backdrop,
            self.favorite_icon,
        )
        .with_accessibility(self.reduce_transparency, self.reduce_motion)
        .with_contrast(self.increase_contrast)
    }

    pub(crate) fn sheet_stops(self, artwork_tones: [Hsla; 2]) -> [Hsla; 2] {
        let limits = match self.mode {
            AppearanceMode::Dark => [(0.211, 0.011), (0.199, 0.009)],
            AppearanceMode::Light => [(0.963, 0.008), (0.955, 0.010)],
        };
        std::array::from_fn(|index| {
            let Rgba { r, g, b, .. } = artwork_tones[index].to_rgb();
            let (lightness, chroma) = limits[index];
            ArtworkTone::from_srgb([r, g, b]).color(lightness, chroma)
        })
    }

    pub fn toggled_mode(self, palette: ArtworkPalette) -> Self {
        let mode = match self.mode {
            AppearanceMode::Dark => AppearanceMode::Light,
            AppearanceMode::Light => AppearanceMode::Dark,
        };
        Self::from_palette_with_accent(
            mode,
            palette,
            self.accent_mode,
            self.ambient_backdrop,
            self.favorite_icon,
        )
        .with_accessibility(self.reduce_transparency, self.reduce_motion)
        .with_contrast(self.increase_contrast)
    }
}

/// Cortland Sans Display for album titles, artist headers, and synced lyrics.
pub fn display_font() -> Font {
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
        weight: FontWeight::SEMIBOLD,
        ..font("Cortland Sans Display")
    });
    FONT.clone()
}

/// Cortland Sans UI for interface chrome, metadata, sidebar, and track lists.
pub fn ui_font() -> Font {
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
        weight: FontWeight::NORMAL,
        ..font("Cortland Sans UI")
    });
    FONT.clone()
}

pub(crate) fn phonogram_font_family(text: &TextSystem) -> &'static str {
    static FAMILY: OnceLock<&str> = OnceLock::new();
    FAMILY.get_or_init(|| {
        let size = px(16.);
        let cap_height = text.cap_height(text.resolve_font(&ui_font()), size);
        let families = text.all_font_names();
        ["Arial", "Liberation Sans", "Noto Sans", "DejaVu Sans"]
            .into_iter()
            .find(|&family| {
                families.iter().any(|available| available == family)
                    && text
                        .typographic_bounds(text.resolve_font(&font(family)), size, '℗')
                        .is_ok_and(|bounds| (bounds.size.height - cap_height).abs() <= px(1.))
            })
            .unwrap_or("Cortland Sans UI")
    })
}

/// Cortland Sans UI with tabular numerals for aligned durations and indices.
pub fn tabular_sans_font() -> Font {
    static FONT: LazyLock<Font> = LazyLock::new(|| Font {
        features: FontFeatures(Arc::new(vec![("tnum".into(), 1)])),
        ..ui_font()
    });
    FONT.clone()
}

struct ArtworkTone {
    hue: f32,
    chroma: f32,
}

impl ArtworkTone {
    fn from_rgb(rgb: [u8; 3], fallback_hue: f32) -> Self {
        let tone = Self::from_srgb(rgb.map(|channel| f32::from(channel) / 255.0));
        if tone.chroma < 0.01 {
            return Self {
                hue: fallback_hue,
                chroma: 0.15,
            };
        }
        tone
    }

    fn from_srgb(rgb: [f32; 3]) -> Self {
        let [r, g, b] = rgb.map(srgb_to_linear);
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        Self {
            hue: b.atan2(a).to_degrees(),
            chroma: a.hypot(b),
        }
    }

    fn color(&self, lightness: f32, chroma_limit: f32) -> Hsla {
        oklch(lightness, self.chroma.min(chroma_limit), self.hue)
    }
}

fn relative_luminance(color: Hsla) -> f32 {
    let Rgba { r, g, b, .. } = color.into();
    0.2126 * srgb_to_linear(r) + 0.7152 * srgb_to_linear(g) + 0.0722 * srgb_to_linear(b)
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
    fn album_accent_tracks_palette_changes_in_system_appearance() {
        let warm = ArtworkPalette {
            accent_rgb: [245, 110, 75],
            ..ArtworkPalette::default()
        };
        let cool = ArtworkPalette {
            accent_rgb: [40, 140, 230],
            ..warm
        };
        let settings = AppearanceSettings {
            theme_mode: ThemePreference::System,
            accent_mode: AccentMode::MatchAlbum,
            favorite_icon: FavoriteIconStyle::Heart,
            reduce_motion: true,
            reduce_transparency: true,
            ..AppearanceSettings::default()
        };

        let theme = CortlandTheme::from_settings(&settings, AppearanceMode::Light, warm);
        let recolored = theme.with_palette(cool);
        assert_eq!(recolored.mode, AppearanceMode::Light);
        assert_ne!(theme.accent, recolored.accent);
        assert_ne!(theme.accent_text, recolored.accent_text);
        assert_ne!(theme.accent_soft, recolored.accent_soft);
        assert_eq!(recolored.favorite_icon, FavoriteIconStyle::Heart);
        assert_eq!(
            recolored.toggled_mode(cool).favorite_icon,
            FavoriteIconStyle::Heart
        );
        assert_eq!(
            theme.favorite_icon_color(FavoriteIconStyle::Heart),
            recolored.favorite_icon_color(FavoriteIconStyle::Heart)
        );
        assert!(recolored.reduce_motion && recolored.reduce_transparency);

        let coral = CortlandTheme::from_palette(AppearanceMode::Light, warm);
        assert_eq!(coral.accent, coral.with_palette(cool).accent);
    }

    #[test]
    fn sidebar_wash_stays_neutral_and_other_surfaces_follow_ambient_setting() {
        let warm = ArtworkPalette {
            dominant_rgb: [245, 40, 20],
            accent_rgb: [245, 110, 75],
            ..ArtworkPalette::default()
        };
        let cool = ArtworkPalette {
            dominant_rgb: [20, 80, 245],
            accent_rgb: [40, 140, 230],
            ..warm
        };
        let mut settings = AppearanceSettings {
            theme_mode: ThemePreference::System,
            accent_mode: AccentMode::MatchAlbum,
            ..AppearanceSettings::default()
        };
        let glass_surfaces = |theme: CortlandTheme| [theme.glass_pill, theme.glass_dock];

        for mode in [AppearanceMode::Dark, AppearanceMode::Light] {
            settings.ambient_backdrop = true;
            let tinted = CortlandTheme::from_settings(&settings, mode, warm);
            settings.ambient_backdrop = false;
            let neutral = CortlandTheme::from_settings(&settings, mode, warm);
            let recolored = neutral.with_palette(cool);

            assert!(tinted.sidebar_surface.s < 1e-4);
            assert!(tinted.sidebar_surface.a < 1.0);
            assert_eq!(
                tinted.sidebar_surface,
                tinted.with_palette(cool).sidebar_surface
            );
            assert_eq!(tinted.sidebar_surface, neutral.sidebar_surface);
            for (tinted_surface, neutral_surface) in glass_surfaces(tinted)
                .into_iter()
                .zip(glass_surfaces(neutral))
            {
                assert_ne!(tinted_surface, neutral_surface);
                assert!(neutral_surface.s < 1e-4);
            }
            assert_eq!(glass_surfaces(neutral), glass_surfaces(recolored));
            assert!(neutral.glass_tinted.s < 1e-4);
            assert_eq!(neutral.glass_tinted, recolored.glass_tinted);
            if mode == AppearanceMode::Dark {
                assert_eq!(tinted.glass_tinted, neutral.glass_tinted);
            } else {
                assert_ne!(tinted.glass_tinted, neutral.glass_tinted);
            }
            assert_eq!(neutral.accent, tinted.accent);
            assert_ne!(neutral.accent, recolored.accent);
        }
    }

    #[test]
    fn appearance_preserves_contrast_and_accessibility() {
        let contrast = |first, second| {
            let a = relative_luminance(first);
            let b = relative_luminance(second);
            (a.max(b) + 0.05) / (a.min(b) + 0.05)
        };

        let palette = ArtworkPalette::default();
        for mode in [AppearanceMode::Dark, AppearanceMode::Light] {
            let theme = CortlandTheme::from_palette(mode, palette);
            assert!(contrast(theme.text_primary, theme.background) >= 7.0);
            assert!(contrast(theme.accent_text, theme.background) >= 4.5);
            assert!(contrast(theme.primary_button_bg, theme.primary_button_fg) >= 4.5);
            for tone in fullscreen_field_range(mode) {
                let surface = hsla(0., 0., tone, 1.);
                let label = surface.blend(theme.fullscreen_controls().text_secondary);
                assert!(contrast(label, surface) >= 4.5);
            }
            let warm = hsla(0.05, 0.65, 0.5, 1.0);
            let cool = hsla(0.65, 0.65, 0.5, 1.0);
            let warm_stops = theme.sheet_stops([warm; 2]);
            let cool_stops = theme.sheet_stops([cool; 2]);
            assert_ne!(warm_stops, cool_stops);
            for stop in warm_stops.into_iter().chain(cool_stops) {
                assert_eq!(stop.a, 1.0);
                assert!(contrast(theme.text_secondary, stop) >= 4.5);
            }
            assert_eq!(theme.settings_dropdown_bg.a, 1.0);
            assert!(contrast(theme.text_primary, theme.settings_dropdown_bg) >= 7.0);
            assert!(contrast(theme.text_secondary, theme.settings_dropdown_bg) >= 4.5);

            let challenging_stop = Hsla::from(rgb(match mode {
                AppearanceMode::Dark => 0x627280,
                AppearanceMode::Light => 0x878f9a,
            }));
            let stops = [theme.background, challenging_stop];
            let credit = theme.lyrics_credit_color(stops);
            assert_ne!(credit, theme.lyrics_credit_color([theme.background; 2]));
            assert!(
                stops
                    .into_iter()
                    .all(|stop| contrast(credit, stop) >= 4.499)
            );

            let settings = AppearanceSettings {
                theme_mode: ThemePreference::System,
                increase_contrast: true,
                ..Default::default()
            };
            let high = CortlandTheme::from_settings(&settings, mode, palette);
            for variant in [high, high.with_palette(palette), high.toggled_mode(palette)] {
                assert!(variant.increase_contrast);
                assert!(!variant.reduce_motion && !variant.reduce_transparency);
                for bg in [
                    variant.background,
                    variant.settings_card_bg,
                    variant.glass_tinted,
                ] {
                    assert!(contrast(variant.text_secondary, bg) >= 7.);
                    assert!(contrast(variant.text_muted, bg) >= 4.5);
                }
                assert!(variant.lyrics_past.a > theme.lyrics_past.a);
                assert!(variant.row_divider.a > theme.row_divider.a);
            }
            let accessible = theme.with_accessibility(true, true);
            assert!(accessible.sidebar_surface.a >= 0.94);
            assert!(accessible.glass_pill.a >= 0.94);
            assert!(accessible.glass_dock.a >= 0.94);
            assert!(accessible.glass_tinted.a >= 0.94);
            assert!(contrast(theme.text_primary, accessible.glass_tinted) >= 10.0);
        }
    }
}
