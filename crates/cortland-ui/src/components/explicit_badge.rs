use crate::{
    assets::INLINE_BADGE_FONT,
    theme::{CortlandTheme, EXPLICIT_BADGE_FONT_SIZE, EXPLICIT_BADGE_GAP, EXPLICIT_BADGE_SIZE},
};
use gpui_kit::*;

const BADGE_GLYPH: &str = "\u{E000}";

pub(crate) fn title_with_explicit_badge(title: Div, explicit: bool, theme: CortlandTheme) -> Div {
    div()
        .flex()
        .items_center()
        .gap(EXPLICIT_BADGE_GAP)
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
    let marked = format!("{text}\u{2060}{BADGE_GLYPH}");
    title
        .id("wrapped-explicit-title")
        .role(Role::Heading)
        .aria_label(label)
        .child(badge_text(marked.into(), theme))
        .into_any_element()
}

pub(crate) fn explicit_badge(theme: CortlandTheme) -> Stateful<Div> {
    compact_badge(theme)
        .id("explicit-badge")
        .role(Role::Image)
        .aria_label("Explicit")
}

pub(crate) fn fading_explicit_badge(theme: CortlandTheme, active: bool) -> AnyElement {
    // Crossfade layers share an ID scope, so only the active badge owns semantics.
    if active {
        explicit_badge(theme).into_any_element()
    } else {
        compact_badge(theme).into_any_element()
    }
}

fn compact_badge(theme: CortlandTheme) -> Div {
    div()
        .flex_none()
        .size(EXPLICIT_BADGE_SIZE)
        .flex()
        .justify_end()
        .items_center()
        .text_size(EXPLICIT_BADGE_FONT_SIZE)
        .line_height(EXPLICIT_BADGE_SIZE)
        // The inline glyph's leading space sits outside the compact badge bounds.
        .child(div().flex_none().child(badge_text(BADGE_GLYPH.into(), theme)))
}

fn badge_text(text: SharedString, theme: CortlandTheme) -> StyledText {
    let glyph = text.len() - BADGE_GLYPH.len()..text.len();
    let fill = theme.explicit_badge_fill;
    StyledText::new(text)
        .with_highlights([(
            glyph.clone(),
            HighlightStyle {
                // GPUI blends highlight colors over the title color before applying fade_out.
                color: Some(fill.alpha(1.)),
                fade_out: Some(1. - fill.a),
                font_weight: Some(FontWeight::NORMAL),
                font_style: Some(FontStyle::Normal),
                ..Default::default()
            },
        )])
        .with_font_family_overrides([(glyph, INLINE_BADGE_FONT.into())])
}
