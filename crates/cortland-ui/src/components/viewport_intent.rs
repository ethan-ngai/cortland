use gpui_kit::*;

/// Schedule work as an element approaches its clipped scroll viewport.
pub(crate) fn viewport_intent(
    overscan: Rems,
    action: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    let action = std::rc::Rc::new(action);
    canvas(
        move |bounds, window, cx| {
            let clip = window.content_mask().bounds;
            if clip.size.width > Pixels::ZERO
                && clip.size.height > Pixels::ZERO
                && bounds.intersects(&clip.dilate(overscan.to_pixels(window.rem_size())))
            {
                let action = action.clone();
                window.defer(cx, move |_, cx| action(cx));
            }
        },
        |_, (), _, _| {},
    )
    .absolute()
    .inset_0()
}
