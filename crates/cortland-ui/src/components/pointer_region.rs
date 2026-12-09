use gpui_kit::*;

/// Gives custom pointer feedback the same clipping and occlusion as GPUI controls.
pub(crate) fn pointer_region(
    prepaint: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) + 'static,
    paint: impl FnOnce(Hitbox, &mut Window, &mut App) + 'static,
) -> Canvas<Hitbox> {
    canvas(
        move |bounds, window, cx| {
            prepaint(bounds, window, cx);
            window.insert_hitbox(bounds, HitboxBehavior::Normal)
        },
        move |_, hitbox, window, cx| paint(hitbox, window, cx),
    )
    .absolute()
    .inset_0()
}
