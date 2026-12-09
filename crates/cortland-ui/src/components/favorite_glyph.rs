use super::glass::icon;
use crate::{assets::CortlandIcon, theme::CortlandTheme};
use cortland_core::FavoriteIconStyle;
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use std::time::Duration;

const FAVORITE_GLYPH_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(1.0);

#[derive(Clone, Copy)]
pub(crate) struct FavoriteGlyphAppearance {
    pub(crate) theme: CortlandTheme,
    pub(crate) idle_outline: Hsla,
}

impl From<CortlandTheme> for FavoriteGlyphAppearance {
    fn from(theme: CortlandTheme) -> Self {
        Self {
            theme,
            idle_outline: theme.text_primary,
        }
    }
}

pub(crate) fn favorite_glyph(
    id: impl Into<ElementId>,
    filled: bool,
    target_hovered: bool,
    size: Pixels,
    appearance: impl Into<FavoriteGlyphAppearance>,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let FavoriteGlyphAppearance {
        theme,
        idle_outline,
    } = appearance.into();
    let motion = FAVORITE_GLYPH_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion());
    let (tint, heart, fill) = window.with_id(id.into(), |window| {
        let tint = spring(
            "favorite-tint",
            f32::from(target_hovered),
            motion,
            window,
            cx,
        )
        .clamp(0., 1.);
        (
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

    let mut glyph = div().relative().flex_none().size(size);
    for (style, shape_opacity) in [
        (FavoriteIconStyle::Star, 1. - heart),
        (FavoriteIconStyle::Heart, heart),
    ] {
        let accent = theme.favorite_icon_color(style);
        let outline = idle_outline.blend(accent.alpha(tint));
        for (filled, fill_opacity) in [(false, 1. - fill), (true, fill)] {
            let opacity = shape_opacity * fill_opacity;
            if opacity > 0. {
                let color = if filled { accent } else { outline };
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
