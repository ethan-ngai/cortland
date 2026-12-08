use crate::{
    assets::{CortlandIcon, INLINE_BADGE_FONT},
    theme::{CortlandTheme, EXPLICIT_BADGE_SIZE},
};
use gpui_kit::*;

pub(crate) fn title_with_explicit_badge(title: Div, explicit: bool, theme: CortlandTheme) -> Div {
    div()
        .flex()
        .items_center()
        .gap_1p5()
        .min_w_0()
        .child(title.min_w_0())
        .children(explicit.then(|| explicit_badge(theme)))
}

pub(crate) fn wrapped_title_with_explicit_badge(
    title: Div,
    text: impl Into<SharedString>,
    explicit: bool,
    theme: CortlandTheme,
) -> AnyElement {
    let text = text.into();
    if !explicit {
        return title.child(text).into_any_element();
    }

    // The word joiner keeps the badge with the last word during native text layout.
    let label = format!("{text}, Explicit");
    let marked = format!("{text}\u{2060}\u{E000}");
    let glyph = marked.len() - '\u{E000}'.len_utf8()..marked.len();
    title
        .id("wrapped-explicit-title")
        .role(Role::Heading)
        .aria_label(label)
        .child(
            StyledText::new(marked)
                .with_highlights([(
                    glyph.clone(),
                    HighlightStyle {
                        color: Some(theme.explicit_badge_fill),
                        ..Default::default()
                    },
                )])
                .with_font_family_overrides([(glyph, INLINE_BADGE_FONT.into())]),
        )
        .into_any_element()
}

pub(crate) fn explicit_badge(theme: CortlandTheme) -> Stateful<Div> {
    div()
        .id("explicit-badge")
        .flex_none()
        .role(Role::Image)
        .aria_label("Explicit")
        .child(explicit_badge_glyph(theme))
}

pub(crate) fn explicit_badge_glyph(theme: CortlandTheme) -> Svg {
    svg()
        .path(CortlandIcon::Explicit.path())
        .size(EXPLICIT_BADGE_SIZE)
        .text_color(theme.explicit_badge_fill)
}
