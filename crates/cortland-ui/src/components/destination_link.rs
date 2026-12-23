use super::artwork_intent::ArtworkIntentTarget;
use crate::{app::CortlandApp, theme::CortlandTheme};
use cortland_core::Track;
use gpui_kit::{
    base::{Link, Spring, spring},
    *,
};
use std::{rc::Rc, time::Duration};

pub(crate) type DestinationLinkAction = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(crate) fn track_album_link(
    app: &CortlandApp,
    track: &Track,
    cx: &Context<CortlandApp>,
) -> Option<(DestinationLinkAction, String)> {
    let id = app.track_album_id(track)?.to_owned();
    let jump = app.track_jump_for(track, None);
    let action = cx.listener(move |app, _, _, cx| {
        app.open_collection_at_track(&id, jump.clone(), cx);
    });
    Some((Rc::new(action), format!("Open album {}", track.album)))
}

pub(crate) fn destination_link(
    id: impl Into<ElementId>,
    content: Div,
    target: Option<(DestinationLinkAction, String)>,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    destination_link_with_focus(id, content, target, None, theme, window, cx)
}

pub(crate) fn destination_link_with_focus(
    id: impl Into<ElementId>,
    content: Div,
    target: Option<(DestinationLinkAction, String)>,
    focus: Option<&FocusHandle>,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    match (target, focus) {
        (Some((activate, label)), Some(focus)) => {
            let id = id.into();
            // Use the stage's focus handle even while this link is outside the viewport.
            let link = div()
                .id(id.clone())
                .role(Role::Link)
                .aria_label(label)
                .track_focus(focus)
                .on_click(activate_destination(activate));
            present_link(link, id, |_| content, None, theme, window, cx).into_any_element()
        }
        (Some(target), None) => {
            destination_link_with_hover(id, |_| content, target, None, theme, window, cx)
                .into_any_element()
        }
        (None, _) => content.min_w_0().max_w_full().into_any_element(),
    }
}

pub(crate) fn destination_link_with_hover(
    id: impl Into<ElementId>,
    content: impl FnOnce(bool) -> Div,
    target: (DestinationLinkAction, String),
    artwork_target: Option<ArtworkIntentTarget>,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Link {
    let (activate, label) = target;
    let id = id.into();
    let link = Link::new(id.clone())
        .accessibility_label(label)
        .on_activate(activate_destination(activate));
    present_link(link, id, content, artwork_target, theme, window, cx)
}

fn activate_destination(
    activate: DestinationLinkAction,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) {
    move |event, window, cx| {
        // Modified clicks select the row that holds the link.
        if event.modifiers().shift || event.modifiers().secondary(cx) {
            return;
        }
        cx.stop_propagation();
        activate(event, window, cx);
    }
}

fn present_link<T: StatefulInteractiveElement + Styled + ParentElement>(
    link: T,
    id: ElementId,
    content: impl FnOnce(bool) -> Div,
    artwork_target: Option<ArtworkIntentTarget>,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> T {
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
    let link = if let Some(target) = &artwork_target {
        target.track_pointer(link)
    } else {
        link
    };
    link.max_w_full()
        .min_w_0()
        .cursor_pointer()
        .focus_visible(|style| style.opacity(0.72))
        .on_hover(move |entered, _, cx| {
            if let Some(target) = &artwork_target {
                target.hover_changed(*entered, cx);
            }
            if hovered.read(cx) != entered {
                hovered.update(cx, |hovered, cx| {
                    *hovered = *entered;
                    cx.notify();
                });
            }
        })
        .child(
            content(is_hovered)
                .min_w_0()
                .max_w_full()
                .opacity(1.0 - 0.18 * hover_t),
        )
}
