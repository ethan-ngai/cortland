use gpui_kit::{
    base::{Spring, TransitionId, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

pub(crate) fn image_replacement(
    id: impl Into<TransitionId>,
    fallback: Div,
    image: Option<ArtworkWithBleed>,
    bounds: Size<Pixels>,
    reduce_motion: bool,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let opacity = spring(
        id,
        f32::from(image.is_some()),
        Spring::new(Duration::from_millis(175)).with_travel(!reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let opacity = if image.is_some() { opacity } else { 0. };

    div()
        .relative()
        .flex()
        .flex_col()
        .justify_center()
        .min_h(bounds.height * opacity)
        .child(fallback.opacity(1. - opacity))
        .when_some(image, |el, ArtworkWithBleed { image, bleed }| {
            let size = image.size(0);
            let bleed = bleed as f32;
            let width = size.width.0 as f32;
            let height = size.height.0 as f32;
            let scale = (f32::from(bounds.width) / (width - 2. * bleed))
                .min(f32::from(bounds.height) / (height - 2. * bleed));
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .opacity(opacity)
                    .child(
                        img(image)
                            .relative()
                            .flex_shrink_0()
                            .left(px(-bleed * scale))
                            .w(px(width * scale))
                            .h(px(height * scale))
                            .object_fit(ObjectFit::Contain),
                    ),
            )
        })
}
use crate::artwork::ArtworkWithBleed;
