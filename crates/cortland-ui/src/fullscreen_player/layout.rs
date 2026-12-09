use crate::{
    components::now_playing_dock::{TransportSize, VOLUME_BUTTON_SIZE},
    theme::{
        AUDIO_QUALITY_LINE_HEIGHT, FULLSCREEN_CHROME_INSET, FULLSCREEN_LYRICS_MAX_WIDTH,
        FULLSCREEN_LYRICS_MIN_WIDTH, FULLSCREEN_SCRUB_HEIGHT, FULLSCREEN_STAGE_ASPECT,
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
    pub(super) transport_shade: f32,
    pub(super) text_scale: f32,
    pub(super) tabs_top: Pixels,
}

impl FullscreenLayout {
    pub(super) fn new(
        viewport: Size<Pixels>,
        rem: Pixels,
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
        let track_height = FULLSCREEN_TRACK_HEIGHT.to_pixels(rem) * text_scale;
        let min_panel = FULLSCREEN_LYRICS_MIN_WIDTH.to_pixels(rem) * lyric_text_scale(lyric_size);
        let min_transport = TransportSize::Fullscreen(1.).width(rem).max(rem * 17.);
        let min_play_width = (height * 0.56)
            .min(FULLSCREEN_TRANSPORT_MAX_WIDTH.to_pixels(rem))
            .max(min_transport);
        let side_width = min_play_width + min_panel + gutter * 3.;
        let stage_width = width.min((height * FULLSCREEN_STAGE_ASPECT).max(side_width));
        let stage_left = (width - stage_width) * 0.5;
        let stacked = stage_width < side_width;
        let expanded_gap = (height * 0.016).clamp(px(8.), px(18.));
        let rows = |transport: TransportSize, gap: Pixels| {
            FULLSCREEN_SCRUB_HEIGHT
                + AUDIO_QUALITY_LINE_HEIGHT.to_pixels(rem) * text_scale
                + transport.height()
                + gap
                + if volume {
                    VOLUME_BUTTON_SIZE + gap
                } else {
                    px(0.)
                }
        };
        // Switch to a beside-the-art transport as the vertical stack runs out of room.
        let art_reserve = rem * 14.;
        let vertical_reserve = chrome
            + track_height
            + rows(TransportSize::Fullscreen(1.), expanded_gap)
            + expanded_gap
            + gutter;
        let short_t = fraction(vertical_reserve + art_reserve - height, rem * 7.);
        let expansion = if stacked { 0. } else { 1. - short_t };
        let transport = TransportSize::Fullscreen(expansion);
        let controls_gap = blend(expanded_gap, rem * 0.375, 1. - expansion);
        let rows_height = rows(transport, controls_gap);
        let track_and_controls = track_height + controls_gap + rows_height;

        let (artwork, track, panel, controls, transport_shade) = if stacked {
            let stack_width = (width - gutter * 2.).max(px(0.));
            let stack_controls_width =
                stack_width.min(FULLSCREEN_TRANSPORT_MAX_WIDTH.to_pixels(rem));
            let stack_bottom = (height * 0.12).max(chrome + gutter * 0.25);
            let stack_closed_art =
                width.min((height - stack_bottom - track_and_controls).max(px(0.)));
            let thumb = track_height.min(width * 0.18);
            let stack_art_size = blend(stack_closed_art, thumb, panel_t);
            let stack_artwork = rect(px(0.), gutter * panel_t, stack_art_size, stack_art_size);
            let stack_closed_bottom = (height - stack_closed_art - track_and_controls - gutter)
                .max(stack_bottom)
                .min((height * 0.38).max(stack_bottom));
            let stack_controls = rect(
                (width - stack_controls_width) * 0.5,
                (height - blend(stack_closed_bottom, stack_bottom, panel_t) - rows_height)
                    .max(px(0.)),
                stack_controls_width,
                rows_height,
            );
            let stack_track_left = blend(stack_controls.left(), thumb + gutter, panel_t);
            let stack_track_width = blend(
                stack_controls_width,
                (width - thumb - gutter * 2. - chrome).max(px(0.)),
                panel_t,
            );
            let stack_track = rect(
                stack_track_left,
                blend(
                    (stack_controls.top() - controls_gap - track_height).max(px(0.)),
                    gutter,
                    panel_t,
                ),
                stack_track_width,
                track_height,
            );
            let stack_panel_top = track_height + gutter * 2.;
            let stack_panel = rect(
                (width - stack_width) * 0.5,
                stack_panel_top,
                stack_width,
                height - stack_bottom - rows_height - stack_panel_top - gutter,
            );

            (stack_artwork, stack_track, stack_panel, stack_controls, 0.)
        } else {
            let panel_width = (stage_width * 0.51)
                .max(min_panel)
                .min(FULLSCREEN_LYRICS_MAX_WIDTH.to_pixels(rem) * text_scale.max(1.))
                .min((stage_width - gutter).max(px(0.)));
            let play_width = (stage_width * 0.45)
                .max(min_play_width + gutter)
                .min((stage_width - panel_width - gutter).max(px(0.)));
            let side_panel_inset = height * 0.08;
            let side_panel = rect(
                stage_left + play_width,
                side_panel_inset,
                panel_width,
                height - side_panel_inset * 2.,
            );
            let side_controls_width = (stage_width * 0.29)
                .max(transport.width(rem))
                .min(FULLSCREEN_TRANSPORT_MAX_WIDTH.to_pixels(rem))
                .min((play_width - gutter).max(px(0.)));
            let room_for_thumbnail = (play_width - side_controls_width - gutter * 2.).max(px(0.));
            let side_thumbnail = (height * 0.42).min(rem * 10.).min(room_for_thumbnail);
            let open_art = (height * 0.95).min(play_width * 1.06);
            let open_controls_left = stage_left
                + blend(
                    (stage_width * 0.11).min((play_width - side_controls_width).max(px(0.))),
                    side_thumbnail + gutter,
                    short_t,
                );
            let closed_art = (height * 1.05)
                .min((stage_width - side_controls_width - gutter * 2.).max(open_art));
            let closed_controls_offset =
                closed_art + (stage_width - closed_art - side_controls_width) * 0.5;
            let side_art_size = blend(
                blend(closed_art, open_art, panel_t),
                side_thumbnail,
                short_t,
            );
            let compact_center =
                (stage_width - side_thumbnail - gutter - side_controls_width) * 0.5;
            let side_artwork = rect(
                stage_left + compact_center * (1. - panel_t) * short_t,
                ((height - side_art_size) * 0.5) * short_t,
                side_art_size,
                side_art_size,
            );
            let centered_bottom = (height + chrome - track_and_controls) * 0.5;
            let side_bottom = blend(centered_bottom, height * 0.12, panel_t * (1. - short_t))
                .max(chrome)
                .min((height - track_and_controls).max(px(0.)));
            let side_controls = rect(
                blend(
                    stage_left
                        + blend(
                            closed_controls_offset,
                            compact_center + side_thumbnail + gutter,
                            short_t,
                        ),
                    open_controls_left,
                    panel_t,
                ),
                height - side_bottom - rows_height,
                side_controls_width,
                rows_height,
            );
            let side_track = rect(
                side_controls.left(),
                side_controls.top() - controls_gap - track_height,
                side_controls.size.width,
                track_height,
            );

            (
                side_artwork,
                side_track,
                side_panel,
                side_controls,
                panel_t * (1. - short_t),
            )
        };
        Self {
            artwork,
            track,
            panel,
            controls,
            controls_gap,
            transport,
            transport_shade,
            text_scale,
            tabs_top: (controls.bottom() + FULLSCREEN_CHROME_INSET.to_pixels(rem))
                .min((height - chrome).max(px(0.))),
        }
    }
}

fn rect(x: Pixels, y: Pixels, width: Pixels, height: Pixels) -> Bounds<Pixels> {
    Bounds::new(point(x, y), size(width.max(px(0.)), height.max(px(0.))))
}

fn fraction(value: Pixels, span: Pixels) -> f32 {
    (f32::from(value) / f32::from(span.max(px(1.)))).clamp(0., 1.)
}

fn blend(from: Pixels, to: Pixels, amount: f32) -> Pixels {
    from + (to - from) * amount
}

#[cfg(test)]
mod tests {
    use super::{FullscreenLayout, LyricTextSize, TransportSize};
    use gpui_kit::{point, px, size};

    fn layout(width: f32, height: f32, open: f32) -> FullscreenLayout {
        FullscreenLayout::new(
            size(px(width), px(height)),
            px(16.),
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
    fn portrait_companion_sits_between_the_track_and_controls() {
        let open = layout(420., 760., 1.);
        let closed = layout(420., 760., 0.);
        assert_eq!(open.artwork.left(), px(0.));
        assert!(open.artwork.right() < open.track.left());
        assert!(open.track.bottom() < open.panel.top());
        assert!(open.panel.bottom() < open.controls.top());
        assert!(closed.artwork.bottom() < closed.track.top());
        assert!(closed.artwork.size.width > open.artwork.size.width);
    }

    #[test]
    fn short_viewports_place_compact_art_beside_the_transport() {
        let scene = layout(1280., 400., 1.);
        assert!(scene.artwork.size.width > px(64.));
        assert!(scene.artwork.right() < scene.controls.left());
        assert!(scene.controls.right() <= scene.panel.left());
        assert!(scene.transport.height() <= TransportSize::Dock.height() + px(2.));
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
    fn ultrawide_preserves_the_sharp_edge_and_uses_more_lyric_width() {
        let open = layout(2580., 1080., 1.);
        let closed = layout(2580., 1080., 0.);
        let wider = layout(3840., 1080., 1.);
        assert_eq!(open.artwork.origin, point(px(0.), px(0.)));
        assert_eq!(open.artwork.size, wider.artwork.size);
        assert!(open.controls.right() < open.artwork.right());
        assert!(closed.controls.left() > closed.artwork.right());
        assert_eq!(
            closed.controls.center().x,
            (closed.artwork.right() + px(2580.)) * 0.5
        );
        assert!(open.panel.size.width > px(1024.));
        assert!(wider.artwork.left() > open.artwork.left());
    }
}
