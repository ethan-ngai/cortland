use crate::{
    components::prose::Prose,
    theme::{
        ARTWORK_CAPTION_INSET, ARTWORK_CAPTION_LINE_HEIGHT, ARTWORK_CAPTION_LINES, CortlandTheme,
    },
};
use gpui_kit::*;

pub(crate) fn artwork_caption(
    id: ElementId,
    source: &str,
    radius: Pixels,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let text = Prose::cached((id, "artwork-caption"), source, window, cx).text();
    div()
        .absolute()
        .inset_0()
        .rounded(radius)
        .bg(linear_gradient(
            0.,
            linear_color_stop(theme.artwork_scrim, 0.),
            linear_color_stop(theme.artwork_scrim.alpha(0.), 0.44),
        ))
        .flex()
        .flex_col()
        .justify_end()
        .p(ARTWORK_CAPTION_INSET)
        .child(
            div()
                .text_size(rems(0.75))
                .line_height(rems(ARTWORK_CAPTION_LINE_HEIGHT))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.artwork_foreground)
                .line_clamp(ARTWORK_CAPTION_LINES)
                .text_ellipsis()
                .child(text),
        )
}
