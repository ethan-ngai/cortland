use crate::theme::SQUIRCLE_EXPONENT;
use gpui_kit::*;

pub(crate) fn squircle_surface(radius: Pixels, fill: Hsla, border: Hsla) -> impl IntoElement {
    canvas(
        move |bounds, _, _| {
            let edge = px(0.5);
            let bounds = Bounds::new(
                bounds.origin + point(edge, edge),
                bounds.size - size(edge * 2., edge * 2.),
            );
            let radius = radius.min(bounds.size.width.min(bounds.size.height) * 0.5);
            // Match the artwork superellipse at the corner's diagonal.
            let bend = radius * ((0.5_f32.powf(1. / SQUIRCLE_EXPONENT) - 0.5) / 0.375);
            let (l, t, r, b) = (bounds.left(), bounds.top(), bounds.right(), bounds.bottom());
            let shape = |mut path: PathBuilder| {
                path.move_to(point(l + radius, t));
                path.line_to(point(r - radius, t));
                path.cubic_bezier_to(
                    point(r, t + radius),
                    point(r - radius + bend, t),
                    point(r, t + radius - bend),
                );
                path.line_to(point(r, b - radius));
                path.cubic_bezier_to(
                    point(r - radius, b),
                    point(r, b - radius + bend),
                    point(r - radius + bend, b),
                );
                path.line_to(point(l + radius, b));
                path.cubic_bezier_to(
                    point(l, b - radius),
                    point(l + radius - bend, b),
                    point(l, b - radius + bend),
                );
                path.line_to(point(l, t + radius));
                path.cubic_bezier_to(
                    point(l + radius, t),
                    point(l, t + radius - bend),
                    point(l + radius - bend, t),
                );
                path.close();
                path.build().ok()
            };
            (
                shape(PathBuilder::fill()),
                shape(PathBuilder::stroke(px(1.))),
            )
        },
        move |_, (surface, outline), window, _| {
            if let Some(path) = surface {
                window.paint_path(path, fill);
            }
            if let Some(path) = outline {
                window.paint_path(path, border);
            }
        },
    )
    .absolute()
    .inset_0()
}
