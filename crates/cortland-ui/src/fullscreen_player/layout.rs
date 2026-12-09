use crate::{
    components::now_playing_dock::{TransportSize, VOLUME_BUTTON_SIZE},
    theme::{
        AUDIO_QUALITY_LINE_HEIGHT, FULLSCREEN_CHROME_BUTTON, FULLSCREEN_CHROME_INSET,
        FULLSCREEN_LYRICS_MAX_WIDTH, FULLSCREEN_LYRICS_MIN_WIDTH, FULLSCREEN_PORTRAIT_SCRUB_HEIGHT,
        FULLSCREEN_PORTRAIT_TARGET, FULLSCREEN_PORTRAIT_TRACK_HEIGHT,
        FULLSCREEN_PORTRAIT_TRANSPORT_MAX_WIDTH, FULLSCREEN_SCRUB_HEIGHT, FULLSCREEN_STAGE_ASPECT,
        FULLSCREEN_TRACK_HEIGHT, FULLSCREEN_TRANSPORT_MAX_WIDTH, fullscreen_chrome_height,
        lyric_text_scale,
    },
};
use cortland_core::LyricTextSize;
use gpui_kit::*;

pub(super) struct FullscreenLayout {
    pub(super) artwork: Bounds<Pixels>,
    pub(super) track: Bounds<Pixels>,
    pub(super) panel: Bounds<Pixels>,
    pub(super) controls: Bounds<Pixels>,
    pub(super) controls_gap: Pixels,
    pub(super) transport: TransportSize,
    pub(super) artwork_opacity: f32,
    pub(super) artwork_in_track: f32,
    pub(super) compact: bool,
    pub(super) portrait: bool,
    pub(super) scrub_height: Pixels,
    pub(super) lyric_anchor: Option<f32>,
    pub(super) text_scale: f32,
    pub(super) tabs_top: Pixels,
}

impl FullscreenLayout {
    pub(super) fn new(
        viewport: Size<Pixels>,
        rem: Pixels,
        safe_area: &Edges<Pixels>,
        panel_t: f32,
        lyric_size: LyricTextSize,
        volume: bool,
    ) -> Self {
        let Size { width, height } = viewport;
        let gutter = (width * 0.04).min(rem * 2.);
        let chrome = fullscreen_chrome_height(rem);
        let text_scale = (f32::from(height) / f32::from(rem * 56.25))
            .sqrt()
            .clamp(0.9, 1.45);
        let min_panel = FULLSCREEN_LYRICS_MIN_WIDTH.to_pixels(rem) * lyric_text_scale(lyric_size);
        let min_transport = TransportSize::Fullscreen(1.).width(rem).max(rem * 17.);
        let min_play_width = (height * 0.56)
            .min(FULLSCREEN_PORTRAIT_TRANSPORT_MAX_WIDTH.to_pixels(rem))
            .max(min_transport);
        let side_width = min_play_width + min_panel + gutter * 3.;
        let stacked = width < side_width;
        let track_height = if stacked {
            FULLSCREEN_PORTRAIT_TRACK_HEIGHT
        } else {
            FULLSCREEN_TRACK_HEIGHT
        }
        .to_pixels(rem)
            * text_scale;
        let expanded_gap = (height * 0.016).clamp(px(8.), px(18.));
        let scrub_row =
            FULLSCREEN_SCRUB_HEIGHT + AUDIO_QUALITY_LINE_HEIGHT.to_pixels(rem) * text_scale;
        let expanded_rows = scrub_row
            + TransportSize::Fullscreen(1.).height()
            + expanded_gap
            + if volume {
                VOLUME_BUTTON_SIZE + expanded_gap
            } else {
                px(0.)
            };
        let short = height - chrome - track_height - expanded_rows - gutter < rem * 14.;
        let compact = stacked || short;
        let usable_height = height - safe_area.top - safe_area.bottom;
        let portrait_expansion =
            f32::from((usable_height - rem * 35.) / f32::from(rem * 14.)).clamp(0., 1.);
        let transport = if stacked {
            TransportSize::Portrait(portrait_expansion)
        } else {
            let expansion = ((height / rem.max(px(1.)) - 15.) / 14.).clamp(0.35, 1.);
            TransportSize::Fullscreen(expansion)
        };
        let scrub_height = if stacked {
            FULLSCREEN_PORTRAIT_SCRUB_HEIGHT
        } else {
            FULLSCREEN_SCRUB_HEIGHT
        };
        let safe_width = (width - safe_area.left - safe_area.right).max(px(0.));
        let portrait_gutter = (safe_width * 0.075).min(rem * 2.);
        let controls_gap = if stacked {
            let utility_rows = if volume { 2. } else { 1. };
            let fixed_height = track_height + scrub_row - FULLSCREEN_SCRUB_HEIGHT
                + scrub_height
                + transport.height()
                + FULLSCREEN_PORTRAIT_TARGET * utility_rows;
            let free_space =
                height - safe_area.bottom - portrait_gutter - width - fixed_height - rem;
            // Distribute surplus height between rows so the title stays close to the cover.
            let minimum = (usable_height * 0.024).clamp(rem * 0.5, rem);
            (free_space / (2. + utility_rows)).clamp(minimum, rem * 2.5)
        } else if short {
            rem * 0.375
        } else {
            expanded_gap
        };
        let utility_height = if stacked {
            (FULLSCREEN_PORTRAIT_TARGET + controls_gap) * if volume { 2. } else { 1. }
        } else if short {
            FULLSCREEN_CHROME_BUTTON + controls_gap
        } else if volume {
            VOLUME_BUTTON_SIZE + controls_gap
        } else {
            px(0.)
        };
        let rows_height = scrub_row - FULLSCREEN_SCRUB_HEIGHT
            + scrub_height
            + transport.height()
            + controls_gap
            + utility_height;
        let player_height = track_height + controls_gap + rows_height;
        let min_stage = if short {
            side_width.max(rem * 92.)
        } else {
            side_width
        };
        let stage_width = width.min((height * FULLSCREEN_STAGE_ASPECT).max(min_stage));
        let stage_left = (width - stage_width) * 0.5;
        let track_style = |controls: Bounds<Pixels>| {
            rect(
                controls.left(),
                controls.top() - controls_gap - track_height,
                controls.size.width,
                track_height,
            )
        };
        let (artwork, track, panel, controls) = if stacked {
            let player_width = (safe_width - portrait_gutter * 2.)
                .min(FULLSCREEN_PORTRAIT_TRANSPORT_MAX_WIDTH.to_pixels(rem));
            let bottom = safe_area.bottom + portrait_gutter;
            let controls = rect(
                safe_area.left + (safe_width - player_width) * 0.5,
                (height - bottom - rows_height).max(track_height + controls_gap),
                player_width,
                rows_height,
            );
            let track = track_style(controls);
            let panel_top = safe_area.top + FULLSCREEN_PORTRAIT_TARGET + rem * 1.25;
            let panel = rect(
                safe_area.left,
                panel_top,
                safe_width,
                track.top() - panel_top - rem * 0.5,
            );
            // The title can meet the transparent tail of the cover on shorter screens.
            let artwork_size = width.min(track.top().max(px(0.)) / 0.94);
            (
                rect(
                    (width - artwork_size) * 0.5,
                    px(0.),
                    artwork_size,
                    artwork_size,
                ),
                track,
                panel,
                controls,
            )
        } else {
            let aspect = width / height.max(px(1.));
            let wide = ((aspect - 2.) / (21. / 9. - 2.)).clamp(0., 1.);
            let desktop = if short { 0. } else { 1. - wide };
            let panel_width = (stage_width * (0.51 - 0.02 * desktop))
                .max(min_panel)
                .min(FULLSCREEN_LYRICS_MAX_WIDTH.to_pixels(rem) * text_scale.max(1.))
                .min((stage_width - gutter).max(px(0.)));
            let play_width = (stage_width * (0.45 + 0.06 * desktop))
                .max(min_play_width + gutter)
                .min((stage_width - panel_width - gutter * (1. - desktop)).max(px(0.)));
            let inset = height * if short { 0.045 } else { 0.08 };
            let panel = rect(
                stage_left + play_width,
                inset,
                panel_width,
                height - inset * 2.,
            );
            let control_share = if short {
                0.38
            } else {
                0.29 + (0.51 * 0.84 - 0.29) * desktop
            };
            let player_width = (stage_width * control_share)
                .max(transport.width(rem))
                .min(FULLSCREEN_TRANSPORT_MAX_WIDTH.to_pixels(rem))
                .min((play_width - gutter * if short { 2. } else { 1. }).max(px(0.)));
            let open_bottom = (height * 0.12).max(gutter);
            let fitted_art =
                (height - open_bottom - player_height - gutter * 0.35).clamp(px(0.), play_width);
            // The relaxed desktop cover can sit behind the transport through its bottom feather.
            let open_art = if short {
                fitted_art
            } else {
                blend(
                    (height * 0.95).min(play_width),
                    (width * 0.51).min(height * 0.79),
                    desktop,
                )
            };
            let closed_art = height.min((stage_width - player_width - gutter * 2.).max(open_art));
            let artwork_size = blend(closed_art, open_art, panel_t);
            let closed_left = closed_art + (stage_width - closed_art - player_width) * 0.5;
            let open_left = if short {
                (play_width - player_width) * 0.5
            } else {
                ((open_art - player_width) * 0.5).max(gutter)
            };
            let extra_chrome = if compact { px(0.) } else { chrome };
            let centered_bottom = (height + extra_chrome - player_height) * 0.5;
            let bottom = if short {
                centered_bottom
            } else {
                blend(centered_bottom, open_bottom, panel_t)
            }
            .max(gutter)
            .min((height - player_height).max(px(0.)));
            let controls = rect(
                stage_left + blend(closed_left, open_left, panel_t),
                height - bottom - rows_height,
                player_width,
                rows_height,
            );
            (
                rect(stage_left, px(0.), artwork_size, artwork_size),
                track_style(controls),
                panel,
                controls,
            )
        };
        let artwork_in_track = if compact { panel_t } else { 0. };
        Self {
            artwork,
            track,
            panel,
            controls,
            controls_gap,
            transport,
            artwork_opacity: 1. - artwork_in_track,
            artwork_in_track,
            compact,
            portrait: stacked,
            scrub_height,
            lyric_anchor: compact.then_some(if stacked { 0.48 } else { 0.42 }),
            text_scale,
            tabs_top: (controls.bottom() + FULLSCREEN_CHROME_INSET.to_pixels(rem))
                .min((height - chrome).max(px(0.))),
        }
    }
}

fn rect(x: Pixels, y: Pixels, width: Pixels, height: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(x, y), size(width.max(px(0.)), height.max(px(0.))))
}

fn blend(from: Pixels, to: Pixels, amount: f32) -> Pixels {
    from + (to - from) * amount
}

#[cfg(test)]
mod tests {
    use super::{FullscreenLayout, LyricTextSize, TransportSize};
    use gpui_kit::{Edges, point, px, size};

    fn layout(width: f32, height: f32, open: f32) -> FullscreenLayout {
        FullscreenLayout::new(
            size(px(width), px(height)),
            px(16.),
            &Edges::default(),
            open,
            LyricTextSize::Default,
            true,
        )
    }

    #[test]
    fn companion_has_a_stable_reading_area_across_its_transition() {
        for (width, height) in [
            (320., 560.),
            (980., 620.),
            (1280., 400.),
            (1920., 1080.),
            (2580., 1080.),
            (3840., 1080.),
        ] {
            let baseline = layout(width, height, 0.);
            for progress in [0., 0.25, 0.5, 0.75, 1.] {
                let scene = layout(width, height, progress);
                assert_eq!(scene.panel, baseline.panel);
                assert!(scene.panel.size.height > px(160.));
                assert!(scene.panel.right() <= px(width));
                assert!(scene.controls.right() <= px(width));
                assert!(scene.controls.bottom() <= px(height));
                assert!(scene.controls.size.width >= scene.transport.width(px(16.)));
            }
        }
    }

    #[test]
    fn portrait_keeps_track_and_transport_together_below_the_companion() {
        let open = layout(420., 760., 1.);
        let closed = layout(420., 760., 0.);
        assert_eq!(open.artwork.left(), px(0.));
        assert!(open.panel.bottom() < open.track.top());
        assert!(open.track.bottom() < open.controls.top());
        assert_eq!(open.track.left(), open.controls.left());
        assert!(closed.artwork.bottom() * 0.94 <= closed.track.top());
        assert_eq!(open.controls, closed.controls);
        assert_eq!(open.artwork_in_track, 1.);
        assert_eq!(open.artwork_opacity, 0.);
        assert_eq!(closed.artwork_in_track, 0.);
        assert_eq!(closed.artwork_opacity, 1.);
        assert_eq!(closed.artwork.right(), px(420.));
    }

    #[test]
    fn portrait_controls_respect_display_insets() {
        let scene = FullscreenLayout::new(
            size(px(390.), px(844.)),
            px(16.),
            &Edges {
                top: px(47.),
                bottom: px(34.),
                ..Edges::default()
            },
            1.,
            LyricTextSize::Default,
            true,
        );
        assert!(scene.panel.top() >= px(47.));
        assert!(scene.controls.bottom() <= px(810.));
        assert!(scene.transport.height() > px(54.));
        assert!(scene.scrub_height > px(16.));
    }

    #[test]
    fn short_viewports_give_the_compact_player_a_column_and_center_it() {
        let open = layout(1280., 400., 1.);
        let closed = layout(1280., 400., 0.);
        assert_eq!(open.artwork_in_track, 1.);
        assert_eq!(open.artwork_opacity, 0.);
        assert!(open.controls.size.width > px(440.));
        assert!(open.controls.right() <= open.panel.left());
        assert!(open.transport.height() > TransportSize::Dock.height());
        assert!(open.transport.height() < TransportSize::Fullscreen(1.).height());
        let center = (open.track.top() + open.controls.bottom()) * 0.5;
        assert!((center - px(200.)).abs() < px(0.01));
        assert!(closed.artwork.right() < closed.controls.left());
    }

    #[test]
    fn desktop_fullscreen_uses_the_available_width_for_artwork_and_controls() {
        let scene = layout(1512., 982., 1.);
        assert_eq!(scene.artwork.size.width, px(1512.) * 0.51);
        assert!(scene.controls.size.width > px(600.));
        assert!(scene.controls.right() <= scene.panel.left());
        assert!(scene.artwork.bottom() > scene.track.top());
    }

    #[test]
    fn fullscreen_type_grows_with_height_and_is_stable_across_widths() {
        let desktop = layout(1920., 1080., 1.);
        let ultrawide = layout(3840., 1080., 1.);
        let tall = layout(3840., 2160., 1.);
        let short = layout(1280., 400., 1.);
        assert_eq!(desktop.text_scale, ultrawide.text_scale);
        assert!(tall.text_scale > desktop.text_scale);
        assert!(short.text_scale < desktop.text_scale);
    }

    #[test]
    fn ultrawide_keeps_the_cover_at_the_stage_edge_and_uses_more_lyric_width() {
        let open = layout(2580., 1080., 1.);
        let closed = layout(2580., 1080., 0.);
        let wider = layout(3840., 1080., 1.);
        assert_eq!(open.artwork.origin, point(px(0.), px(0.)));
        assert_eq!(open.artwork.size, wider.artwork.size);
        assert!(open.controls.right() < open.artwork.right());
        assert_eq!(open.artwork.size.height, px(1080.) * 0.95);
        assert!(open.artwork.right() <= open.panel.left());
        assert_eq!(closed.artwork.bottom(), px(1080.));
        assert!(closed.controls.left() > closed.artwork.right());
        assert_eq!(
            closed.controls.center().x,
            (closed.artwork.right() + px(2580.)) * 0.5
        );
        assert!(open.panel.size.width > px(1024.));
        assert!(wider.artwork.left() > open.artwork.left());
    }
}
