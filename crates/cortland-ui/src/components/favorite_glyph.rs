use super::glass::icon;
use crate::{assets::CortlandIcon, theme::CortlandTheme};
use cortland_core::FavoriteIconStyle;
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use std::time::Duration;

const FAVORITE_GLYPH_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(1.0);

pub(crate) fn favorite_glyph(
    id: impl Into<ElementId>,
    filled: bool,
    size: Pixels,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let id = id.into();
    let motion = FAVORITE_GLYPH_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion());
    let (hovered, tint, heart, fill) = window.with_id(id.clone(), |window| {
        let hovered = window.use_keyed_state("favorite-hover", cx, |_, _| false);
        let tint = spring(
            "favorite-tint",
            f32::from(*hovered.read(cx)),
            motion,
            window,
            cx,
        )
        .clamp(0., 1.);
        (
            hovered,
            tint,
            spring(
                "favorite-shape",
                f32::from(theme.favorite_icon == FavoriteIconStyle::Heart),
                motion,
                window,
                cx,
            )
            .clamp(0., 1.),
            spring("favorite-fill", f32::from(filled), motion, window, cx).clamp(0., 1.),
        )
    });

    let mut glyph =
        div()
            .id(id)
            .relative()
            .flex_none()
            .size(size)
            .on_hover(move |entered, _, cx| {
                hovered.update(cx, |hover, cx| {
                    *hover = *entered;
                    cx.notify();
                });
            });
    for (style, shape_opacity) in [
        (FavoriteIconStyle::Star, 1. - heart),
        (FavoriteIconStyle::Heart, heart),
    ] {
        let color = theme
            .text_primary
            .blend(theme.favorite_icon_color(style).alpha(tint));
        for (filled, fill_opacity) in [(false, 1. - fill), (true, fill)] {
            let opacity = shape_opacity * fill_opacity;
            if opacity > 0. {
                glyph = glyph.child(div().absolute().inset_0().child(icon(
                    CortlandIcon::favorite(style, filled),
                    size,
                    color.opacity(opacity),
                )));
            }
        }
    }
    glyph
}
