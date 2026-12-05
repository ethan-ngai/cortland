use crate::theme::{CortlandTheme, HAIRLINE, RADIUS_FULL};
use gpui_kit::{
    assets::IconName,
    base::{
        Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack,
        slider::{SliderState, SliderValue},
    },
    *,
};
use std::sync::Arc;

pub fn icon(name: IconName, size: Pixels, color: Hsla) -> Svg {
    svg().path(name.path()).size(size).text_color(color)
}

pub fn format_duration(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins}:{rem:02}")
}

pub fn glass_capsule(theme: &CortlandTheme) -> Div {
    div()
        .rounded(RADIUS_FULL)
        .bg(theme.glass_pill)
        .border_1()
        .border_color(theme.glass_border)
        .shadow(vec![specular_rim(theme.glass_specular)])
}

pub fn glass_circle_btn(
    id: impl Into<ElementId>,
    glyph: IconName,
    active: bool,
    size: Pixels,
    icon_size: Pixels,
    theme: &CortlandTheme,
) -> Stateful<Div> {
    let specular = theme.glass_specular;
    let bg = if active {
        theme.accent_soft
    } else {
        theme.glass_pill
    };
    let hover_bg = if active {
        theme.accent_soft
    } else {
        theme.glass_pill_hover
    };
    let border = if active {
        theme.accent.alpha(0.38)
    } else {
        theme.glass_border
    };
    let fg = if active {
        theme.accent_text
    } else {
        theme.text_primary.alpha(0.92)
    };

    div()
        .id(id)
        .size(size)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS_FULL)
        .bg(bg)
        .border_1()
        .border_color(border)
        .shadow(vec![specular_rim(specular)])
        .cursor_pointer()
        .hover(move |s| {
            s.bg(hover_bg).shadow(vec![specular_rim(
                specular.alpha((specular.a + 0.08).min(1.)),
            )])
        })
        .child(icon(glyph, icon_size, fg))
}

pub fn glass_dock_shell(theme: &CortlandTheme) -> Div {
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

pub fn cover_image(
    image: Arc<Image>,
    size: Pixels,
    radius: Pixels,
    theme: &CortlandTheme,
    elevated: bool,
) -> Div {
    let shadow = if elevated {
        vec![
            BoxShadow::new(Pixels::ZERO, px(14.), theme.cover_shadow).blur_radius(px(34.)),
            BoxShadow::new(Pixels::ZERO, px(4.), theme.dock_shadow_color.alpha(0.28))
                .blur_radius(px(12.)),
        ]
    } else {
        vec![]
    };

    div()
        .relative()
        .size(size)
        .flex_none()
        .rounded(radius)
        .overflow_hidden()
        .shadow(shadow)
        .child(
            img(image)
                .size(size)
                .object_fit(ObjectFit::Cover)
                .rounded(radius),
        )
        .child(
            div()
                .absolute()
                .inset_0()
                .rounded(radius)
                .border_1()
                .border_color(theme.artwork_rim()),
        )
}

/// True continuous draggable Alcove-style hairline slider backed by `gpui_base::Slider`.
pub fn hairline_slider(
    state: &Entity<SliderState>,
    fill_color: Hsla,
    track_color: Hsla,
    thumb_color: Hsla,
    track_height: Pixels,
    hit_height: Pixels,
    cx: &App,
) -> impl IntoElement {
    let slider = state.read(cx);
    let min = slider.min_value();
    let max = slider.max_value();
    let current = match slider.value() {
        SliderValue::Single(v) => v,
        SliderValue::Range(_, end) => end,
    };
    let ratio = if max > min {
        ((current - min) / (max - min)).clamp(0.0, 1.0)
    } else {
        0.0
    };

    BaseSlider::new(state)
        .axis(Axis::Horizontal)
        .w_full()
        .h(hit_height)
        .flex()
        .items_center()
        .cursor_pointer()
        .child(
            SliderTrack::new(state)
                .axis(Axis::Horizontal)
                .w_full()
                .h(hit_height)
                .flex()
                .items_center()
                .child(
                    SliderIndicator::new(state)
                        .relative()
                        .w_full()
                        .h(track_height)
                        .rounded(RADIUS_FULL)
                        .bg(track_color)
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .bottom_0()
                                .left_0()
                                .w(relative(ratio))
                                .rounded(RADIUS_FULL)
                                .bg(fill_color),
                        )
                        .child(
                            SliderThumb::new(state)
                                .axis(Axis::Horizontal)
                                .start(false)
                                .absolute()
                                .top(px(-3.5))
                                .left(relative(ratio))
                                .ml(px(-5.))
                                .size(px(10.))
                                .rounded(RADIUS_FULL)
                                .bg(thumb_color)
                                .opacity(0.0)
                                .hover(|s| s.opacity(1.0)),
                        ),
                ),
        )
}

pub(crate) fn specular_rim(color: Hsla) -> BoxShadow {
    BoxShadow::new(Pixels::ZERO, HAIRLINE, color).inset()
}
