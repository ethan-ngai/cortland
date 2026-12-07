use crate::theme::CortlandTheme;
use gpui_kit::{
    base::{Link, Spring, spring},
    *,
};
use std::{rc::Rc, time::Duration};

pub(crate) type DestinationLinkAction = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(crate) fn destination_link(
    id: impl Into<ElementId>,
    content: Div,
    target: Option<(DestinationLinkAction, String)>,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    match target {
        Some(target) => destination_link_with_hover(id, |_| content, target, theme, window, cx)
            .into_any_element(),
        None => content.min_w_0().max_w_full().into_any_element(),
    }
}

pub(crate) fn destination_link_with_hover(
    id: impl Into<ElementId>,
    content: impl FnOnce(bool) -> Div,
    target: (DestinationLinkAction, String),
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Link {
    let (activate, label) = target;
    let id = id.into();
    let hovered = window.use_keyed_state((id.clone(), "hover"), cx, |_, _| false);
    let is_hovered = *hovered.read(cx);
    let hover_t = spring(
        (id.clone(), "hover-opacity"),
        f32::from(is_hovered),
        Spring::new(Duration::from_millis(160))
            .with_travel(!theme.reduce_motion && !cx.reduce_motion()),
        window,
        cx,
    );
    Link::new(id)
        .max_w_full()
        .min_w_0()
        .cursor_pointer()
        .accessibility_label(label)
        .focus_visible(|style| style.opacity(0.72))
        .on_hover(move |entered, _, cx| {
            if hovered.read(cx) != entered {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *entered;
                    cx.notify();
                });
            }
        })
        .on_activate(move |event, window, cx| {
            cx.stop_propagation();
            activate(event, window, cx);
        })
        .child(
            content(is_hovered)
                .min_w_0()
                .max_w_full()
                .opacity(1.0 - 0.18 * hover_t),
        )
}
