use gpui_kit::*;

/// Schedule work as an element approaches its clipped scroll viewport.
pub(crate) fn viewport_intent(
    overscan: Rems,
    action: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    let action = std::rc::Rc::new(action);
    observe_viewport(overscan, move |window, cx| {
        let action = action.clone();
        window.defer(cx, move |_, cx| action(cx));
    })
}

pub(crate) fn observe_viewport(
    overscan: Rems,
    action: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    canvas(
        move |bounds, window, cx| {
            let clip = window.content_mask().bounds;
            if clip.size.width > Pixels::ZERO
                && clip.size.height > Pixels::ZERO
                && bounds.intersects(&clip.dilate(overscan.to_pixels(window.rem_size())))
            {
                action(window, cx);
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}
