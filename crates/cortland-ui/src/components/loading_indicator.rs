use crate::theme::{CortlandTheme, LOADING_INDICATOR_CENTERED, LOADING_INDICATOR_INLINE};
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use std::{
    f32::consts::{FRAC_PI_2, PI, TAU},
    time::Duration,
};

struct LoadingDelay {
    elapsed: bool,
    _timer: Task<()>,
}

/// Call only while pending so completion drops the timer with the keyed state.
pub(crate) fn delayed_loading_opacity(
    id: ElementId,
    delay: Duration,
    reduce_motion: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    window.with_id(id, |window| {
        let state = window.use_keyed_state("delay", cx, |_, cx| LoadingDelay {
            elapsed: false,
            _timer: cx.spawn(async move |this, cx| {
                cx.background_executor().timer(delay).await;
                let _ = this.update(cx, |state: &mut LoadingDelay, cx| {
                    state.elapsed = true;
                    cx.notify();
                });
            }),
        });
        spring(
            "opacity",
            f32::from(state.read(cx).elapsed),
            Spring::new(Duration::from_millis(110)).with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.)
    })
}

pub fn loading_indicator(theme: &CortlandTheme, color: Hsla) -> AnyElement {
    sized_loading_indicator(theme, color, LOADING_INDICATOR_INLINE)
}

/// Overlay the viewport so loading occupies no space in the scroll content.
pub(crate) fn centered_loading_indicator(
    theme: &CortlandTheme,
    label: &'static str,
    opacity: f32,
) -> AnyElement {
    div()
        .id(label)
        .role(Role::Status)
        .aria_label(label)
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity)
        .child(sized_loading_indicator(
            theme,
            theme.text_secondary,
            LOADING_INDICATOR_CENTERED,
        ))
        .into_any_element()
}

pub(crate) fn sized_loading_indicator(
    theme: &CortlandTheme,
    color: Hsla,
    diameter: f32,
) -> AnyElement {
    let frame = div().size(rems(diameter)).flex_none();
    if theme.reduce_motion {
        frame.child(ring(color, 0.)).into_any_element()
    } else {
        frame
            .with_animation(
                "loading-indicator-spin",
                Animation::new(Duration::from_millis(1200)).repeat(),
                move |frame, phase| frame.child(ring(color, phase)),
            )
            .into_any_element()
    }
}

fn ring(color: Hsla, phase: f32) -> impl IntoElement {
    canvas(
        |_, _, _| (),
        move |bounds, (), window, _| {
            let width = (bounds.size.width * 0.085).max(px(1.25));
            let radius = (bounds.size.width - width) / 2.;
            let center = bounds.center();
            let at = |angle: f32| center + point(radius * angle.cos(), radius * angle.sin());
            let radii = point(radius, radius);

            let mut track = PathBuilder::stroke(width);
            track.move_to(at(0.));
            track.arc_to(radii, px(0.), false, true, at(PI));
            track.arc_to(radii, px(0.), false, true, at(0.));
            track.close();
            if let Ok(track) = track.build() {
                window.paint_path(track, color.alpha(color.a * 0.2));
            }

            let angle = phase * TAU - FRAC_PI_2;
            let sweep = (0.32 - 0.09 * (phase * TAU).cos()) * TAU;
            let mut arc = PathBuilder::stroke(width).with_style(PathStyle::Stroke(StrokeOptions {
                line_width: width.as_f32(),
                line_cap: LineCap::Round,
                ..StrokeOptions::default()
            }));
            arc.move_to(at(angle));
            arc.arc_to(radii, px(0.), false, true, at(angle + sweep));
            if let Ok(arc) = arc.build() {
                window.paint_path(arc, color);
            }
        },
    )
    .size_full()
}
