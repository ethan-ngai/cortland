use crate::theme::{
    CortlandTheme, HAIRLINE, METADATA_LINE_HEIGHT, METADATA_SIZE, RADIUS_CARD, RADIUS_FULL,
    SPACING_SM, SPACING_XS, artwork_colors, metadata_font,
};
use cortland_core::{ArtworkPalette, AudioQuality};
use gpui_kit::{assets::IconName, *};

pub fn icon(name: IconName, size: Pixels, color: Hsla) -> Svg {
    svg().path(name.path()).size(size).text_color(color)
}

pub fn format_duration(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins}:{rem:02}")
}

/// Controls can add an ID and apply `glass_pill_active` as the pressed fill.
pub fn glass_pill(theme: &CortlandTheme) -> Div {
    let specular = theme.glass_specular;
    let hover = theme.glass_pill_hover;
    div()
        .rounded(RADIUS_FULL)
        .bg(theme.glass_pill)
        .border_1()
        .border_color(theme.glass_border)
        .shadow(vec![specular_rim(specular)])
        .hover(move |style| {
            style.bg(hover).shadow(vec![specular_rim(
                specular.alpha((specular.a + 0.10).min(1.)),
            )])
        })
}

pub fn glass_icon_button(
    id: impl Into<ElementId>,
    glyph: IconName,
    active: bool,
    size: Pixels,
    icon_size: Pixels,
    theme: &CortlandTheme,
) -> Stateful<Div> {
    let specular = theme.glass_specular;
    let hover = if active {
        theme.accent_soft
    } else {
        theme.glass_pill_hover
    };
    let fg = if active {
        theme.accent_text
    } else {
        theme.text_primary
    };
    let bg = if active {
        theme.accent_soft
    } else {
        theme.glass_pill
    };
    let border = if active {
        theme.accent.alpha(0.45)
    } else {
        theme.glass_border
    };

    div()
        .id(id)
        .size(size)
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_FULL)
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow(vec![specular_rim(specular)])
        .cursor_pointer()
        .hover(move |style| {
            style.bg(hover).shadow(vec![specular_rim(
                specular.alpha((specular.a + 0.12).min(1.)),
            )])
        })
        .child(icon(glyph, icon_size, fg))
}

pub fn glass_card(theme: &CortlandTheme) -> Div {
    div()
        .rounded(RADIUS_CARD)
        .bg(theme.glass_surface)
        .border_1()
        .border_color(theme.glass_border)
        .shadow(vec![specular_rim(theme.glass_specular)])
}

pub fn glass_dock_container(theme: &CortlandTheme) -> Div {
    div()
        .rounded(RADIUS_FULL)
        .bg(theme.glass_dock)
        .border_1()
        .border_color(theme.glass_dock_border)
        .shadow(vec![
            theme.dock_shadow(),
            specular_rim(theme.glass_dock_specular),
        ])
}

pub fn artwork_tile(
    palette: ArtworkPalette,
    size: Pixels,
    radius: Pixels,
    theme: &CortlandTheme,
) -> Div {
    let [dominant, secondary, highlight] = artwork_colors(palette);

    div()
        .relative()
        .size(size)
        .flex_none()
        .rounded(radius)
        .overflow_hidden()
        .bg(gradient(132., dominant, secondary, 1.))
        .border_1()
        .border_color(theme.artwork_rim())
        .shadow(vec![
            BoxShadow::new(Pixels::ZERO, size * 0.08, dominant.alpha(0.46))
                .blur_radius(size * 0.20),
        ])
        .child(fill().bg(gradient(
            132.,
            highlight.alpha(0.48),
            highlight.alpha(0.),
            0.65,
        )))
        .child(glow(
            highlight.alpha(0.86),
            0.06,
            0.03,
            size * 0.36,
            size * 0.16,
        ))
        .child(glow(
            dominant.alpha(0.86),
            0.12,
            0.53,
            size * 0.46,
            size * 0.20,
        ))
        .child(glow(
            secondary.alpha(0.92),
            0.61,
            0.39,
            size * 0.37,
            size * 0.18,
        ))
        .child(glow(
            highlight.alpha(0.38),
            0.51,
            0.65,
            size * 0.18,
            size * 0.12,
        ))
        .child(fill().shadow(vec![specular_rim(theme.glass_specular.alpha(0.45))]))
}

pub fn quality_badge(quality: AudioQuality, theme: &CortlandTheme) -> Div {
    let glyph = match quality {
        AudioQuality::DolbyAtmos => IconName::Sparkles,
        AudioQuality::Lossless { .. }
        | AudioQuality::HiResLossless { .. }
        | AudioQuality::Aac256 => IconName::AudioLines,
    };

    div()
        .flex()
        .items_center()
        .gap_1()
        .flex_none()
        .rounded(RADIUS_FULL)
        .border_1()
        .border_color(theme.badge_border)
        .bg(theme.badge_bg)
        .px(SPACING_SM)
        .py(SPACING_XS)
        .font(metadata_font())
        .text_size(METADATA_SIZE)
        .line_height(relative(METADATA_LINE_HEIGHT))
        .whitespace_nowrap()
        .text_color(theme.badge_text)
        .child(icon(glyph, px(11.), theme.accent_text))
        .child(quality.badge_label())
}

/// Place behind content in the nearest positioned container.
pub fn ambient_backdrop(theme: &CortlandTheme) -> Div {
    let primary = theme.ambient_primary;
    let secondary = theme.ambient_secondary;
    let accent = theme.accent;

    fill()
        .overflow_hidden()
        .bg(theme.background)
        .child(fill().bg(gradient(148., primary, primary.alpha(0.), 0.74)))
        .child(fill().bg(gradient(324., secondary, secondary.alpha(0.), 0.68)))
        .child(glow(primary.alpha(0.55), 0.16, -0.08, px(460.), px(140.)))
        .child(glow(accent.alpha(0.18), 0.36, 0.04, px(340.), px(130.)))
        .child(glow(secondary.alpha(0.45), 0.74, 0.18, px(420.), px(140.)))
}

pub(crate) fn specular_rim(color: Hsla) -> BoxShadow {
    BoxShadow::new(Pixels::ZERO, HAIRLINE, color).inset()
}

fn fill() -> Div {
    div().absolute().inset_0()
}

fn gradient(angle: f32, from: Hsla, to: Hsla, end: f32) -> Background {
    linear_gradient(
        angle,
        linear_color_stop(from, 0.),
        linear_color_stop(to, end),
    )
    .color_space(ColorSpace::Oklab)
}

fn glow(color: Hsla, x: f32, y: f32, diameter: Pixels, blur: Pixels) -> Div {
    div()
        .absolute()
        .left(relative(x))
        .top(relative(y))
        .size(diameter)
        .rounded(RADIUS_FULL)
        .shadow(vec![
            BoxShadow::new(Pixels::ZERO, Pixels::ZERO, color).blur_radius(blur),
        ])
}
