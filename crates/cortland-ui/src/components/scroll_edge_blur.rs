use super::fullscreen_backdrop::FullscreenBackdrop;
use crate::theme::AMBIENT_GRADIENT_ANGLE;
use gpui_kit::*;
use std::{cell::Cell, rc::Rc};

#[derive(Clone)]
pub(crate) enum ScrollEdgeSurface {
    Ambient([Hsla; 2]),
    Fullscreen(Rc<Cell<FullscreenBackdrop>>),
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

impl From<[Hsla; 2]> for ScrollEdgeSurface {
    fn from(stops: [Hsla; 2]) -> Self {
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
    div()
        .relative()
        .min_h_0()
        .min_w_0()
        .flex()
        .flex_col()
        .overflow_hidden()
        .child(content.track_scroll(scroll))
        .child(scroll_edge_blur(scroll, Axis::Vertical, surface, lengths))
}

/// Paint as a sibling above the scroll content so the edge stays fixed while rows move.
pub(crate) fn scroll_edge_blur(
    scroll: &ScrollHandle,
    axis: Axis,
    surface: impl Into<ScrollEdgeSurface>,
    lengths: [Pixels; 2],
) -> impl IntoElement {
    let scroll = scroll.clone();
    edge_blur(axis, surface.into(), lengths, move |_| {
        // Scroll handles have the current frame's clamped offsets by paint time.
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
        move |bounds| (bounds, [Pixels::ZERO, offset]),
    )
}

pub(crate) fn fixed_edge_blur(
    axis: Axis,
    surface: impl Into<ScrollEdgeSurface>,
    lengths: [Pixels; 2],
) -> impl IntoElement {
    edge_blur(axis, surface.into(), lengths, move |bounds| {
        (bounds, lengths)
    })
}

pub(crate) fn relative_edge_blur(
    axis: Axis,
    surface: ScrollEdgeSurface,
    trailing: f32,
) -> impl IntoElement {
    edge_blur(axis, surface, [Pixels::ZERO, px(f32::MAX)], move |bounds| {
        let extent = match axis {
            Axis::Horizontal => bounds.size.width,
            Axis::Vertical => bounds.size.height,
        };
        (bounds, [Pixels::ZERO, extent * trailing])
    })
}

fn edge_blur(
    axis: Axis,
    surface: ScrollEdgeSurface,
    lengths: [Pixels; 2],
    geometry: impl Fn(Bounds<Pixels>) -> (Bounds<Pixels>, [Pixels; 2]) + 'static,
) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |canvas_bounds, (), window, _| {
            let (bounds, distances) = geometry(canvas_bounds);
            let extent = match axis {
                Axis::Horizontal => bounds.size.width,
                Axis::Vertical => bounds.size.height,
            };
            for ((leading, distance), limit) in
                [true, false].into_iter().zip(distances).zip(lengths)
            {
                let length = distance.min(limit).min(extent / 2.);
                if length <= Pixels::ZERO {
                    continue;
                }
                let edge = match axis {
                    Axis::Horizontal => Bounds::new(
                        point(
                            if leading {
                                bounds.origin.x
                            } else {
                                bounds.right() - length
                            },
                            bounds.origin.y,
                        ),
                        size(length, bounds.size.height),
                    ),
                    Axis::Vertical => Bounds::new(
                        point(
                            bounds.origin.x,
                            if leading {
                                bounds.origin.y
                            } else {
                                bounds.bottom() - length
                            },
                        ),
                        size(bounds.size.width, length),
                    ),
                };
                window.paint_quad(fill(
                    edge,
                    edge_background(axis, leading, &surface, edge, window),
                ));
            }
        },
    )
    .absolute()
    .inset_0()
}

fn edge_background(
    axis: Axis,
    leading: bool,
    surface: &ScrollEdgeSurface,
    edge: Bounds<Pixels>,
    _window: &Window,
) -> Background {
    let (stops, placement) = match surface {
        ScrollEdgeSurface::Ambient(stops) => (*stops, 1.),
        ScrollEdgeSurface::Fullscreen(surface) => {
            #[cfg(not(target_os = "macos"))]
            let color = {
                let viewport = _window.viewport_size();
                let mut sample = edge.center();
                match (axis, leading) {
                    (Axis::Horizontal, true) => sample.x = edge.origin.x,
                    (Axis::Horizontal, false) => sample.x = edge.right(),
                    (Axis::Vertical, true) => sample.y = edge.origin.y,
                    (Axis::Vertical, false) => sample.y = edge.bottom(),
                }
                surface.get().color_at(
                    sample.x / viewport.width.max(px(1.)),
                    sample.y / viewport.height.max(px(1.)),
                )
            };
            // On Metal, the glass edge pass samples the actual stage just
            // beyond the edge. It only needs opacity from the supplied color.
            #[cfg(target_os = "macos")]
            let color = surface.get().colors[0];
            ([color; 2], 0.)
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
    #[cfg(target_os = "macos")]
    {
        let sentinel = match (axis, leading) {
            (Axis::Vertical, true) => -7335.,
            (Axis::Vertical, false) => -7336.,
            (Axis::Horizontal, true) => -7337.,
            (Axis::Horizontal, false) => -7338.,
        };
        // The first stop carries the canvas angle for the Metal pass.
        linear_gradient(
            sentinel,
            linear_color_stop(top, AMBIENT_GRADIENT_ANGLE / 360.),
            linear_color_stop(bottom, placement),
        )
    }
    #[cfg(not(target_os = "macos"))]
    {
        let viewport = _window.viewport_size();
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
        linear_color_stop(color.alpha(0.), 0.),
        linear_color_stop(color, 1.),
    )
}
