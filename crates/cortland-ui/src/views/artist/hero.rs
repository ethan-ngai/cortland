use crate::{
    app::CortlandApp,
    artwork::{CoverImage, FULLSCREEN_SPILL_HEIGHT, FullscreenCover, HeroFraming},
    components::{
        fullscreen_backdrop::{FullscreenEdgeColors, artist_cover_bounds, artwork_handoff},
        motion_artwork::{MotionArtwork, MotionArtworkShape},
        now_playing_dock::fade_detail,
        scroll_edge_blur::ScrollEdgeSurface,
    },
    theme::{ARTIST_HERO_EDGE_LENGTH, CortlandTheme, ViewportMetrics},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::sync::{Arc, Mutex};

/// Ease through the compact and wide layouts as either side panel moves.
pub(super) struct HeroLayout {
    pub height: f32,
    pub inset: f32,
    pub gutter: f32,
    pub name_size: f32,
    pub portrait_width: f32,
    pub regular: f32,
}

pub(super) fn ramp(value: f32, start: f32, end: f32) -> f32 {
    let t = ((value - start) / (end - start)).clamp(0., 1.);
    t * t * (3. - 2. * t)
}

impl HeroLayout {
    pub fn new(width: f32, rem: Pixels, wide: f32, portrait: f32) -> Self {
        let regular = ramp(width, 480., 640.);
        let large = ramp(width, 680., 840.);
        let base = 268. + 36. * regular + 48. * large;
        let inset = f32::from(ARTIST_HERO_EDGE_LENGTH.to_pixels(rem)) * 0.65 * wide;
        // Move the shared bottom feather and the title together. Bound the
        // extra room on large displays and retain the compact layout floor.
        let photo_height = (width * (0.45 + 0.13 * portrait)).min(500. + 150. * portrait);
        Self {
            height: base + (photo_height - base).max(0.) * wide + inset,
            inset,
            gutter: 18. + 14. * ramp(width, 520., 680.),
            name_size: 34. + 8. * (regular + large),
            portrait_width: 320. + 80. * regular + 100. * large,
            regular,
        }
    }
}

#[derive(Default)]
struct Poster {
    request: Option<(CoverImage, HeroFraming)>,
    frame: Option<FullscreenCover>,
    task: Option<Task<()>>,
}

pub(crate) struct ArtistScene {
    pub still: FullscreenCover,
    pub(super) portrait_weight: f32,
    motion: Option<FullscreenCover>,
    opacity: f32,
    still_opacity: f32,
    viewport: Option<Div>,
}

#[derive(Clone, Copy)]
enum HeroLayer {
    Cover,
    SharpEdge,
    Spill,
}

impl HeroLayer {
    fn bounds(
        self,
        viewport: Bounds<Pixels>,
        source: Size<DevicePixels>,
        layer: Size<DevicePixels>,
    ) -> Bounds<Pixels> {
        let mut bounds = artist_cover_bounds(viewport, source);
        match self {
            Self::Cover => {}
            Self::SharpEdge => {
                bounds.size.width *= layer.width.0 as f32 / source.width.0 as f32;
                bounds.origin.x = viewport.right() - bounds.size.width;
            }
            Self::Spill => bounds.size.height *= FULLSCREEN_SPILL_HEIGHT,
        }
        bounds
    }

    fn render(self, frame: &FullscreenCover, image: &CoverImage, opacity: f32) -> Div {
        let source = frame.image.size();
        let image = image.clone();
        div().absolute().inset_0().opacity(opacity).child(
            canvas(
                |_, _, _| (),
                move |viewport, (), window, cx| {
                    if viewport.is_empty() {
                        return;
                    }
                    let bounds = self.bounds(viewport, source, image.size());
                    let mut clip = viewport;
                    if matches!(self, Self::Spill) {
                        clip.size.height = bounds.bottom() - viewport.top();
                    }
                    window.with_content_mask(Some(ContentMask { bounds: clip }), |window| {
                        let _ = window.paint_image(
                            bounds,
                            bounds,
                            Corners::default(),
                            image.for_paint(cx),
                            0,
                            false,
                        );
                    });
                },
            )
            .size_full(),
        )
    }
}

impl ArtistScene {
    pub fn prepare(app: &CortlandApp, window: &mut Window, cx: &mut App) -> Option<Self> {
        let source = app.artist_hero()?.still.clone();
        let id = app.active_artist()?.id.clone();
        let theme = app.theme();
        // A panel spring changes only the paint width. Recropping on decoder
        // ticks would move the subject independently of the panel, especially
        // when buffered frames arrive after a reversal.
        let width = ViewportMetrics::from_window(window, 0., 0.).stage_w;
        let size = source.size();
        let portrait_weight =
            HeroFraming::portrait_weight(size.width.0 as u32, size.height.0 as u32);
        let framing = HeroFraming {
            aspect: width / HeroLayout::new(width, window.rem_size(), 1., portrait_weight).height,
            scrim: theme.artwork_scrim,
        };
        let poster = window.use_keyed_state(
            (
                ElementId::from("artist-poster"),
                SharedString::from(id.clone()),
            ),
            cx,
            |_, _| Poster::default(),
        );
        // Keep the last crop visible while a resize settles. Cancel superseded work.
        let still = poster.update(cx, |state, cx| {
            if state.request.as_ref() != Some(&(source.clone(), framing)) {
                state.request = Some((source.clone(), framing));
                let resizing = state.frame.is_some();
                state.task = Some(cx.spawn(async move |this, cx| {
                    if resizing {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(60))
                            .await;
                    }
                    let frame = cx
                        .background_executor()
                        .spawn(async move { framing.poster(&source) })
                        .await;
                    let _ = this.update(cx, |state, cx| {
                        state.frame = Some(frame);
                        cx.notify();
                    });
                }));
            }
            state.frame.clone()
        })?;
        let mut motion = None;
        let viewport = app.artist_motion_source(cx).map(|(provider, url)| {
            let key = SharedString::from(url);
            let presented = window.use_keyed_state(
                (ElementId::from("artist-frame"), key.clone()),
                cx,
                |_, _| None,
            );
            let crop =
                window.use_keyed_state((ElementId::from("artist-framing"), key), cx, |_, _| {
                    Arc::new(Mutex::new(framing))
                });
            let crop = crop.read(cx).clone();
            *crop.lock().unwrap() = framing;
            motion = presented.read(cx).clone();
            MotionArtwork::in_viewport(
                "artist-motion".into(),
                provider,
                url.to_owned(),
                MotionArtworkShape::Artist(presented, crop),
                0.,
                window,
                cx,
            )
        });
        let (motion, opacity, still_opacity) = artwork_handoff(
            &id,
            motion.as_ref(),
            !theme.reduce_motion && !cx.reduce_motion(),
            window,
            cx,
        );
        Some(Self {
            still,
            portrait_weight,
            motion,
            opacity,
            still_opacity,
            viewport,
        })
    }

    pub fn blend_motion(&self, stops: [Hsla; 2], theme: CortlandTheme) -> [Hsla; 2] {
        let Some(frame) = &self.motion else {
            return stops;
        };
        let live = theme.fullscreen_ambient(frame.backdrop.tones);
        std::array::from_fn(|i| stops[i].blend(live[i].alpha(self.opacity)))
    }

    pub(super) fn scroll_surface(
        &self,
        scroll: &ScrollHandle,
        height: f32,
        theme: CortlandTheme,
        window_edge: f32,
    ) -> ScrollEdgeSurface {
        let artwork = Bounds::new(
            scroll.bounds().origin + scroll.offset(),
            size(scroll.bounds().size.width, px(height)),
        );
        ScrollEdgeSurface::Fullscreen(std::rc::Rc::new(FullscreenEdgeColors {
            still: Some(self.still.backdrop.clone()),
            motion: self.motion.as_ref().map(|frame| frame.backdrop.clone()),
            artwork,
            motion_opacity: self.opacity,
            window_edge,
            theme,
        }))
    }

    pub(super) fn render(
        self,
        theme: CortlandTheme,
        window_edge: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let layer = |frame: &FullscreenCover| {
            let spill = theme.fullscreen_spill_opacity();
            div()
                .absolute()
                .inset_0()
                .when(spill > 0., |layer| {
                    layer
                        .child(HeroLayer::Spill.render(frame, &frame.backdrop.spill, spill))
                        .when(window_edge > 0., |layer| {
                            layer.children(frame.backdrop.window_spill.as_ref().map(|image| {
                                HeroLayer::Spill.render(frame, image, spill * window_edge)
                            }))
                        })
                })
                .child(HeroLayer::Cover.render(frame, &frame.image, 1.))
                .when(window_edge > 0., |layer| {
                    layer.children(
                        frame
                            .window_edge
                            .as_ref()
                            .map(|edge| HeroLayer::SharpEdge.render(frame, edge, window_edge)),
                    )
                })
        };
        div()
            .absolute()
            .inset_0()
            .child(
                fade_detail(
                    "artist-poster-framing",
                    self.still,
                    |old, new| old.image == new.image,
                    !theme.reduce_motion && !cx.reduce_motion(),
                    window,
                    cx,
                    |frame, _, _, _| layer(frame),
                )
                .absolute()
                .inset_0()
                .opacity(self.still_opacity),
            )
            .children(self.motion.map(|frame| layer(&frame).opacity(self.opacity)))
            .children(self.viewport)
    }
}

#[cfg(test)]
mod tests {
    use super::{FULLSCREEN_SPILL_HEIGHT, HeroLayer, HeroLayout};
    use gpui_kit::{Bounds, DevicePixels, point, px, size};

    #[test]
    fn resizing_keeps_buffered_frames_and_their_edges_in_proportion() {
        // Replay a companion closing and reversing while the poster or decoder
        // is still presenting a crop prepared for an earlier width.
        let widths = [
            794., 800., 863., 961., 995., 1077., 1104., 1128., 1137., 1138.,
        ];
        for width in widths.into_iter().chain(widths.into_iter().rev()) {
            let height = HeroLayout::new(width, px(16.), 1., 0.).height;
            let viewport = Bounds::new(point(px(184.), px(-39.)), size(px(width), px(height)));
            for (w, h) in [(1588, 808), (2276, 1094), (1920, 1080), (1281, 519)] {
                let source = size(DevicePixels(w), DevicePixels(h));
                let cover = HeroLayer::Cover.bounds(viewport, source, source);
                let strip = size(DevicePixels((w + 3) / 4), DevicePixels(h));
                let edge = HeroLayer::SharpEdge.bounds(viewport, source, strip);
                let spill = HeroLayer::Spill.bounds(
                    viewport,
                    source,
                    size(DevicePixels(96), DevicePixels(96)),
                );
                let scale = cover.size.height / px(h as f32);
                assert!((cover.size.width / px(w as f32) - scale).abs() < 1e-5);
                assert!((edge.size.width / px(strip.width.0 as f32) - scale).abs() < 1e-5);
                assert!(
                    cover.left() == viewport.left() && cover.top() <= viewport.top() + px(0.001)
                );
                for bounds in [cover, edge] {
                    assert!((bounds.right() - viewport.right()).abs() < px(0.001));
                    assert!(bounds.bottom() <= viewport.bottom() + px(0.001));
                    assert_eq!(bounds.bottom(), cover.bottom());
                }
                assert_eq!(spill.origin, cover.origin);
                assert_eq!(spill.size.width, cover.size.width);
                assert_eq!(
                    spill.size.height,
                    cover.size.height * FULLSCREEN_SPILL_HEIGHT
                );
            }
        }
    }

    #[test]
    fn panel_motion_keeps_the_subject_at_the_same_relative_position() {
        let source = size(DevicePixels(2276), DevicePixels(1094));
        for width in [1138., 1050., 870., 794., 650., 480., 320., 860., 1138.] {
            let height = HeroLayout::new(width, px(16.), 1., 0.).height;
            let viewport = Bounds::new(point(px(64.), px(-20.)), size(px(width), px(height)));
            let cover = HeroLayer::Cover.bounds(viewport, source, source);
            // The baked height rounds to the nearest source pixel at 2x.
            assert!((cover.top() - viewport.top()).abs() <= px(0.25));
            assert_eq!(cover.left(), viewport.left());
            assert_eq!(cover.size.width, viewport.size.width);
            assert!((cover.size.height / viewport.size.width - 1094. / 2276.).abs() < 1e-5);
        }
    }

    #[test]
    fn taller_sources_reveal_more_before_the_fade_without_unbounded_growth() {
        let height = |width, h| {
            let weight = super::HeroFraming::portrait_weight(1600, h);
            HeroLayout::new(width, px(16.), 1., weight).height
        };
        assert_eq!(height(794., 800), height(794., 900));
        assert!(height(794., 900) < height(794., 1200));
        assert!(height(794., 1200) < height(794., 1600));
        assert_eq!(height(794., 1600), height(794., 2400));
        assert_eq!(height(1200., 1600), height(2400., 1600));
        // Even with the companion open, keep the upper third of a group
        // portrait sharp using the crop prepared at the full stage width.
        let painted = height(1138., 1600) * 794. / 1138.;
        assert!(painted <= height(794., 1600));
        assert!(painted * 0.70 > 794. / 3.);
    }

    #[test]
    fn panel_resize_has_no_breakpoint_jumps() {
        for (wide, portrait) in [(0., 0.), (1., 0.), (1., 0.5), (1., 1.)] {
            let mut prev = HeroLayout::new(320., px(16.), wide, portrait);
            for w in 321..=1440 {
                let next = HeroLayout::new(w as f32, px(16.), wide, portrait);
                for delta in [
                    next.height - prev.height,
                    next.portrait_width - prev.portrait_width,
                    next.gutter - prev.gutter,
                    next.name_size - prev.name_size,
                ] {
                    assert!((0.0..=1.).contains(&delta), "width {w} jumped by {delta}");
                }
                prev = next;
            }
        }
    }
}
