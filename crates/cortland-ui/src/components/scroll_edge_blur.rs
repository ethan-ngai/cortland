use super::fullscreen_backdrop::{FullscreenEdgeColors, field_bands, field_color, field_gradient};
use crate::theme::AMBIENT_GRADIENT_ANGLE;
use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

// Fine detail has fully softened in this outer fraction of the fade.
const INACTIVE_EDGE_FRACTION: f32 = 0.44;

#[derive(Clone, Copy)]
pub(crate) struct CanvasGradient {
    pub stops: [Hsla; 2],
    pub artwork_field: bool,
}

impl CanvasGradient {
    pub fn map(self, f: impl FnMut(Hsla) -> Hsla) -> Self {
        Self {
            stops: self.stops.map(f),
            ..self
        }
    }

    fn edge_stops(self, edge: Bounds<Pixels>, height: Pixels) -> ([Hsla; 2], f32) {
        if self.artwork_field {
            let height = height.max(px(1.));
            (
                [edge.top(), edge.bottom()].map(|y| field_color(self.stops, y / height)),
                0.5,
            )
        } else {
            (self.stops, 1.)
        }
    }

    pub fn background(self) -> Background {
        if self.artwork_field {
            field_gradient(self.stops)
        } else {
            let [top, bottom] = self.stops;
            linear_gradient(
                AMBIENT_GRADIENT_ANGLE,
                linear_color_stop(top, 0.),
                linear_color_stop(bottom, 1.),
            )
        }
    }
}

#[derive(Clone)]
pub(crate) enum ScrollEdgeSurface {
    Ambient(CanvasGradient),
    Fullscreen(Rc<FullscreenEdgeColors>),
    Solid(Hsla),
    Sheet {
        stops: [Hsla; 2],
        bounds: Rc<Cell<Bounds<Pixels>>>,
    },
    /// The scroll viewport sits inside a clear gutter on the glass.
    Glass {
        fallback: Hsla,
    },
}

impl From<CanvasGradient> for ScrollEdgeSurface {
    fn from(stops: CanvasGradient) -> Self {
        Self::Ambient(stops)
    }
}

pub(crate) fn scroll_handle(id: &'static str, window: &mut Window, cx: &mut App) -> ScrollHandle {
    window
        .use_keyed_state(id, cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone()
}

pub(crate) fn vertical_scroll_viewport(
    content: Stateful<Div>,
    scroll: &ScrollHandle,
    surface: impl Into<ScrollEdgeSurface>,
    lengths: [Pixels; 2],
) -> Div {
    vertical_scroll_viewport_with_edge_input(content, scroll, surface, lengths, true)
}

pub(crate) fn vertical_scroll_viewport_with_edge_input(
    content: Stateful<Div>,
    scroll: &ScrollHandle,
    surface: impl Into<ScrollEdgeSurface>,
    lengths: [Pixels; 2],
    block_edge_input: bool,
) -> Div {
    div()
        .relative()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(content.track_scroll(scroll))
        .child(scrolling_edge_blur(
            scroll,
            Axis::Vertical,
            surface.into(),
            lengths,
            block_edge_input,
        ))
}

/// Paint as a sibling above the scroll content so the edge stays fixed while rows move.
pub(crate) fn scroll_edge_blur(
    scroll: &ScrollHandle,
    axis: Axis,
    surface: impl Into<ScrollEdgeSurface>,
    lengths: [Pixels; 2],
) -> impl IntoElement {
    scrolling_edge_blur(scroll, axis, surface.into(), lengths, true)
}

fn scrolling_edge_blur(
    scroll: &ScrollHandle,
    axis: Axis,
    surface: ScrollEdgeSurface,
    lengths: [Pixels; 2],
    block_edge_input: bool,
) -> impl IntoElement {
    let scroll = scroll.clone();
    edge_blur(axis, surface, lengths, block_edge_input, move |_| {
        // The scroll viewport prepaints before its edge overlay.
        let offset = scroll.offset();
        let maximum = scroll.max_offset();
        let distances = match axis {
            Axis::Horizontal => [-offset.x, maximum.x + offset.x],
            Axis::Vertical => [-offset.y, maximum.y + offset.y],
        };
        (scroll.bounds(), distances)
    })
}

pub(crate) fn slide_edge_blur(
    offset: Pixels,
    surface: ScrollEdgeSurface,
    length: Pixels,
) -> impl IntoElement {
    edge_blur(
        Axis::Horizontal,
        surface,
        [Pixels::ZERO, length],
        true,
        move |bounds| (bounds, [Pixels::ZERO, offset]),
    )
}

fn edge_blur(
    axis: Axis,
    surface: ScrollEdgeSurface,
    lengths: [Pixels; 2],
    block_edge_input: bool,
    geometry: impl Fn(Bounds<Pixels>) -> (Bounds<Pixels>, [Pixels; 2]) + 'static,
) -> impl IntoElement {
    canvas(
        move |canvas_bounds, window, _| {
            let (bounds, distances) = geometry(canvas_bounds);
            let clip = window.content_mask().bounds;
            [true, false].map(|leading| {
                let index = usize::from(!leading);
                let length = distances[index]
                    .min(lengths[index])
                    .min(bounds.size.along(axis) / 2.);
                let edge = edge_bounds(axis, leading, bounds, length);
                if length <= Pixels::ZERO || edge.intersect(&clip).is_empty() {
                    return None;
                }
                if block_edge_input {
                    let inactive =
                        edge_bounds(axis, leading, edge, length * INACTIVE_EDGE_FRACTION);
                    window.insert_hitbox(inactive, HitboxBehavior::BlockMouseExceptScroll);
                }
                Some((leading, edge))
            })
        },
        move |_, edges, window, _| {
            for (leading, edge) in edges.into_iter().flatten() {
                #[cfg(not(feature = "baked-glass"))]
                if let ScrollEdgeSurface::Fullscreen(surface) = &surface
                    && axis == Axis::Vertical
                    && if leading {
                        edge.top() <= px(1.)
                    } else {
                        edge.bottom() >= window.viewport_size().height - px(1.)
                    }
                {
                    paint_fullscreen_window_edge(edge, leading, surface, window);
                    continue;
                }
                // A horizontal fade can cross either end of the vertical artwork
                // gradient. Split only along Y so its blur radius stays continuous.
                if axis == Axis::Horizontal
                    && matches!(&surface, ScrollEdgeSurface::Ambient(canvas) if canvas.artwork_field)
                {
                    let height = window.viewport_size().height;
                    for band in field_bands(edge, height) {
                        window.paint_quad(fill(
                            band,
                            edge_background(axis, leading, &surface, band, window.viewport_size()),
                        ));
                    }
                    continue;
                }
                window.paint_quad(fill(
                    edge,
                    edge_background(axis, leading, &surface, edge, window.viewport_size()),
                ));
            }
        },
    )
    .absolute()
    .inset_0()
}

#[cfg(not(feature = "baked-glass"))]
fn paint_fullscreen_window_edge(
    edge: Bounds<Pixels>,
    leading: bool,
    surface: &FullscreenEdgeColors,
    window: &mut Window,
) {
    // Sampling past the window repeats the clipped glyphs. Reconstruct the
    // underlying artwork spill in short spans so the fade leaves no color seam.
    let viewport = window.viewport_size();
    let y = if leading { edge.top() } else { edge.bottom() };
    let sentinel = if leading { -7335. } else { -7336. };
    let spill_end = surface.spill_right().min(edge.right());
    let mut left = edge.left();
    let mut color = surface.at(viewport, point(left, y));
    while left < edge.right() {
        let right = if left < spill_end {
            (left + px(32.)).min(spill_end)
        } else {
            edge.right()
        };
        let next_color = surface.at(viewport, point(right, y));
        let band = Bounds::new(
            point(left, edge.top()),
            size(right - left, edge.size.height),
        );
        window.paint_quad(fill(
            band,
            linear_gradient(
                sentinel,
                linear_color_stop(color, -1.),
                linear_color_stop(next_color, 1.),
            ),
        ));
        left = right;
        color = next_color;
    }
}

fn edge_bounds(
    axis: Axis,
    leading: bool,
    bounds: Bounds<Pixels>,
    length: Pixels,
) -> Bounds<Pixels> {
    let origin = if leading {
        bounds.origin
    } else {
        let inset = bounds.size.along(axis) - length;
        bounds
            .origin
            .apply_along(axis, |coordinate| coordinate + inset)
    };
    Bounds::new(origin, bounds.size.apply_along(axis, |_| length))
}

fn edge_background(
    axis: Axis,
    leading: bool,
    surface: &ScrollEdgeSurface,
    edge: Bounds<Pixels>,
    viewport: Size<Pixels>,
) -> Background {
    #[cfg(not(feature = "baked-glass"))]
    let sentinel = match (axis, leading) {
        (Axis::Vertical, true) => -7335.,
        (Axis::Vertical, false) => -7336.,
        (Axis::Horizontal, true) => -7337.,
        (Axis::Horizontal, false) => -7338.,
    };
    let (stops, placement) = match surface {
        ScrollEdgeSurface::Ambient(canvas) => canvas.edge_stops(edge, viewport.height),
        #[cfg(not(feature = "baked-glass"))]
        ScrollEdgeSurface::Fullscreen(_) => ([hsla(0., 0., 1., 1.); 2], 0.),
        #[cfg(feature = "baked-glass")]
        ScrollEdgeSurface::Fullscreen(surface) => {
            let center = edge.center();
            let sample = match (axis, leading) {
                (Axis::Vertical, true) => point(center.x, edge.top()),
                (Axis::Vertical, false) => point(center.x, edge.bottom()),
                (Axis::Horizontal, true) => point(edge.left(), center.y),
                (Axis::Horizontal, false) => point(edge.right(), center.y),
            };
            return edge_fade(axis, leading, surface.at(viewport, sample));
        }
        // Rounded settings clips use an offscreen pass without framebuffer blur.
        ScrollEdgeSurface::Solid(color) => return edge_fade(axis, leading, color.alpha(1.)),
        ScrollEdgeSurface::Sheet {
            stops: [top, bottom],
            bounds,
        } => {
            let sheet = bounds.get();
            let at = |y: Pixels| {
                let t = f32::from(y - sheet.origin.y) / f32::from(sheet.size.height).max(1.);
                top.blend(bottom.alpha(t.clamp(0., 1.)))
            };
            ([at(edge.origin.y), at(edge.bottom())], 0.5)
        }
        ScrollEdgeSurface::Glass { fallback } => ([fallback.alpha(1.); 2], 0.),
    };
    let [top, bottom] = stops;
    #[cfg(not(feature = "baked-glass"))]
    {
        // The first stop carries the canvas angle for the backdrop pass.
        linear_gradient(
            sentinel,
            linear_color_stop(top, AMBIENT_GRADIENT_ANGLE / 360.),
            linear_color_stop(bottom, placement),
        )
    }
    #[cfg(feature = "baked-glass")]
    {
        let midpoint = edge.center();
        let sample = match (axis, leading) {
            (Axis::Vertical, true) => point(midpoint.x, edge.origin.y),
            (Axis::Vertical, false) => point(midpoint.x, edge.bottom()),
            (Axis::Horizontal, true) => point(edge.origin.x, midpoint.y),
            (Axis::Horizontal, false) => point(edge.right(), midpoint.y),
        };
        let width = f32::from(viewport.width).max(1.);
        let height = f32::from(viewport.height).max(1.);
        let (mut dy, mut dx) = (AMBIENT_GRADIENT_ANGLE - 90.).to_radians().sin_cos();
        if width > height {
            dy *= height / width;
        } else {
            dx *= width / height;
        }
        let extent = if dx.abs() > dy.abs() { width } else { height };
        let t = (((f32::from(sample.x) - width * 0.5) * dx
            + (f32::from(sample.y) - height * 0.5) * dy)
            / (dx.hypot(dy) * extent)
            + 0.5)
            .clamp(0., 1.);
        let color = if placement == 1. {
            top.blend(bottom.alpha(t))
        } else {
            match (axis, leading) {
                (Axis::Vertical, true) => top,
                (Axis::Vertical, false) => bottom,
                (Axis::Horizontal, _) => top.blend(bottom.alpha(0.5)),
            }
        };
        edge_fade(axis, leading, color)
    }
}

fn edge_fade(axis: Axis, leading: bool, color: Hsla) -> Background {
    let angle = match (axis, leading) {
        (Axis::Vertical, true) => 0.,
        (Axis::Vertical, false) => 180.,
        (Axis::Horizontal, true) => 270.,
        (Axis::Horizontal, false) => 90.,
    };
    linear_gradient(
        angle,
        linear_color_stop(color.alpha(0.), 0.28),
        linear_color_stop(color, 1.),
    )
}

#[cfg(test)]
mod tests {
    use super::{CanvasGradient, field_bands, field_color};
    use gpui_kit::{Bounds, hsla, point, px, size};

    #[test]
    fn shelf_fade_tracks_the_canvas_across_both_artwork_stops() {
        let stops = [hsla(0., 0., 0.8, 1.), hsla(0., 0., 0.2, 1.)];
        let canvas = CanvasGradient {
            stops,
            artwork_field: true,
        };
        let height = px(1000.);
        let edge = Bounds::new(point(px(200.), px(24.)), size(px(48.), px(920.)));
        let bands = field_bands(edge, height).collect::<Vec<_>>();
        assert_eq!(bands.len(), 3);
        let mut cursor = edge.top();
        for band in bands {
            assert_eq!(band.top(), cursor);
            assert_eq!(band.size.width, edge.size.width);
            let ([top, bottom], placement) = canvas.edge_stops(band, height);
            assert_eq!(placement, 0.5);
            for t in [0., 0.25, 0.5, 0.75, 1.] {
                let y = (band.top() + band.size.height * t) / height;
                let expected = field_color(stops, y);
                let actual = top.blend(bottom.alpha(t));
                assert!((actual.l - expected.l).abs() < 1e-5);
            }
            cursor = band.bottom();
        }
        assert_eq!(cursor, edge.bottom());
        let ordinary = CanvasGradient {
            stops,
            artwork_field: false,
        };
        assert_eq!(ordinary.edge_stops(edge, height), (stops, 1.));
    }

    #[cfg(all(feature = "renderer-tests", not(feature = "baked-glass")))]
    #[test]
    fn rendered_shelf_edge_matches_adjacent_artwork_canvas() {
        use gpui_kit::{
            Axis, ContentMask, DevicePixels, PlatformHeadlessRenderer as _, Quad, ScaledPixels,
            Scene,
        };
        use gpui_wgpu::WgpuHeadlessRenderer;
        let mut renderer = WgpuHeadlessRenderer::new().unwrap();
        let canvas = CanvasGradient {
            stops: [hsla(0., 0., 0.36, 1.), hsla(0., 0., 0.08, 1.)],
            artwork_field: true,
        };
        let viewport = size(px(160.), px(400.));
        let bounds = Bounds::new(
            point(ScaledPixels(0.), ScaledPixels(0.)),
            size(ScaledPixels(160.), ScaledPixels(400.)),
        );
        let mut scene = Scene::default();
        scene.insert_primitive(Quad {
            bounds,
            content_mask: ContentMask { bounds },
            background: canvas.background(),
            ..Default::default()
        });
        let edge = Bounds::new(point(px(32.), px(24.)), size(px(96.), px(348.)));
        for band in field_bands(edge, viewport.height) {
            scene.insert_primitive(Quad {
                bounds: Bounds::new(
                    point(ScaledPixels(32.), ScaledPixels(band.top().into())),
                    size(ScaledPixels(96.), ScaledPixels(band.size.height.into())),
                ),
                content_mask: ContentMask { bounds },
                background: super::edge_background(
                    Axis::Horizontal,
                    false,
                    &canvas.into(),
                    band,
                    viewport,
                ),
                ..Default::default()
            });
        }
        scene.finish();
        let image = renderer
            .render_scene_to_image(&scene, size(DevicePixels(160), DevicePixels(400)))
            .unwrap();
        for y in 24..372 {
            let edge = image.get_pixel(127, y).0[0];
            let outside = image.get_pixel(128, y).0[0];
            assert!(edge.abs_diff(outside) <= 2, "row {y}: {edge} vs {outside}");
        }
    }
}
