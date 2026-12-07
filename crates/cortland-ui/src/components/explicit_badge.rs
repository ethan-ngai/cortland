use crate::{
    assets::CortlandIcon,
    theme::{CortlandTheme, EXPLICIT_BADGE_SIZE},
};
use gpui_kit::*;

pub(crate) fn explicit_badge(theme: CortlandTheme) -> Stateful<Div> {
    div()
        .id("explicit-badge")
        .flex_none()
        .role(Role::Image)
        .aria_label("Explicit")
        .child(
            svg()
                .path(CortlandIcon::Explicit.path())
                .size(EXPLICIT_BADGE_SIZE)
                .text_color(theme.explicit_badge_fill),
        )
}
