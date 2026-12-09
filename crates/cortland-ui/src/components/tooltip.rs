use crate::{
    app::CortlandApp,
    theme::{CortlandTheme, SIDEBAR_RAIL_WIDTH, TOOLTIP_RADIUS, TOOLTIP_TEXT_SIZE, ui_font},
};
use gpui_kit::{
    base::{
        ElementExt, Placement, Spring, Tooltip, TooltipOverlay, TooltipRequest, TooltipTransition,
        spring,
    },
    *,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Duration,
};

const SHOW_DELAY: Duration = Duration::from_secs(1);
const ENTER_SPRING: Spring = Spring::new(Duration::from_millis(140));
const EXIT_SPRING: Spring = Spring::new(Duration::from_millis(90));
const SWAP_DURATION: Duration = Duration::from_millis(60);
const SWAP_START_OPACITY: f32 = 0.8;
const LINE_HEIGHT: Pixels = px(16.0);
const VERTICAL_PADDING: f32 = 0.25;

#[derive(Default)]
struct TooltipHosts(HashMap<WindowId, WeakEntity<CortlandApp>>);

impl Global for TooltipHosts {}

#[derive(Clone)]
pub(crate) struct TooltipHint {
    label: SharedString,
    theme: CortlandTheme,
}

impl TooltipHint {
    pub(crate) fn new(label: impl Into<SharedString>, theme: CortlandTheme) -> Self {
        Self {
            label: label.into(),
            theme,
        }
    }
}

fn preferred_placement(trigger: Bounds<Pixels>, viewport: Size<Pixels>) -> Placement {
    let center = trigger.center();
    let rail_width = px(SIDEBAR_RAIL_WIDTH);
    if center.x < rail_width {
        Placement::Right
    } else if center.x > viewport.width - rail_width {
        Placement::Left
    } else if center.y < viewport.height / 3.0 {
        Placement::Bottom
    } else {
        Placement::Top
    }
}

#[derive(Clone)]
pub(crate) struct Tooltips {
    pub(crate) overlay: Entity<TooltipOverlay>,
    owner: Rc<RefCell<Option<GlobalElementId>>>,
    showing: Rc<Cell<bool>>,
}

impl Tooltips {
    pub(crate) fn bind_window(window: &Window, cx: &mut Context<CortlandApp>) {
        let app = cx.weak_entity();
        let id = window.window_handle().window_id();
        if cx
            .try_global::<TooltipHosts>()
            .and_then(|hosts| hosts.0.get(&id))
            == Some(&app)
        {
            return;
        }
        // The desktop host can wrap Cortland in a cached view beneath the window root.
        let hosts = &mut cx.default_global::<TooltipHosts>().0;
        hosts.retain(|_, host| host.upgrade().is_some());
        hosts.insert(id, app);
    }

    pub(crate) fn new(cx: &mut App) -> Self {
        let showing = Rc::new(Cell::new(false));
        let show_target = showing.clone();
        let overlay = cx.new(|_| {
            let last_epoch = Cell::new(None);
            TooltipOverlay::new().render_with(move |label, transition, window, cx| {
                let label = match label.downcast::<TooltipLabel>() {
                    Ok(label) => label,
                    Err(label) => return label.into_any_element(),
                };
                let reduce_motion = cx.reduce_motion() || label.read(cx).hint.theme.reduce_motion;
                let (epoch, entering) = match transition {
                    TooltipTransition::Enter { epoch } => (epoch, true),
                    TooltipTransition::Switch { epoch, .. } => (epoch, false),
                };
                let initial = last_epoch.replace(Some(epoch)) != Some(epoch);
                let showing = show_target.get();
                let start_fade = initial && entering && showing && !reduce_motion;
                if start_fade {
                    Self::start_motion(window, cx);
                }
                let fade = if showing { ENTER_SPRING } else { EXIT_SPRING };
                let opacity = spring(
                    "tooltip-opacity",
                    if showing && !start_fade { 1.0_f32 } else { 0.0 },
                    fade.with_travel(!reduce_motion && !initial),
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);
                let swap_epoch = (!entering && !reduce_motion).then_some(epoch);
                label
                    .read(cx)
                    .popup(swap_epoch)
                    .opacity(opacity)
                    .into_any_element()
            })
        });
        Self {
            overlay,
            owner: Rc::default(),
            showing,
        }
    }

    fn start_motion(window: &Window, cx: &mut App) {
        // The first sample seeds the spring. Invalidate the overlay after this draw.
        window.defer(cx, |window, cx| {
            if let Some(tooltips) = Self::for_window(window, cx) {
                tooltips.overlay.update(cx, |_, cx| cx.notify());
            }
        });
    }

    fn for_window(window: &Window, cx: &App) -> Option<Self> {
        let id = window.window_handle().window_id();
        let app = cx.try_global::<TooltipHosts>()?.0.get(&id)?.upgrade()?;
        Some(app.read(cx).tooltips().clone())
    }

    pub(crate) fn dismiss(&self, cx: &mut App) {
        self.owner.borrow_mut().take();
        self.showing.set(false);
        self.overlay.update(cx, |overlay, cx| overlay.hide(cx));
    }

    fn close(&self, window: &mut Window, cx: &mut App) {
        self.showing.set(false);
        self.overlay.update(cx, |overlay, cx| {
            overlay.request_hide(window, cx);
            cx.notify();
        });
    }

    fn show(
        &self,
        id: GlobalElementId,
        bounds: Bounds<Pixels>,
        hint: TooltipHint,
        window: &mut Window,
        cx: &mut App,
    ) {
        let mut owner = self.owner.borrow_mut();
        if owner.as_ref() == Some(&id) {
            return;
        }
        *owner = Some(id);
        self.showing.set(true);
        let placement = preferred_placement(bounds, window.viewport_size());
        let label: AnyView = cx.new(|_| TooltipLabel { hint }).into();
        let request = TooltipRequest::new(bounds, move |_, _| label.clone())
            .with_placement(placement)
            .with_offset(px(6.))
            .with_show_delay(SHOW_DELAY);
        self.overlay
            .update(cx, |overlay, cx| overlay.request_show(request, window, cx));
    }
}

pub(crate) fn hover_with_tooltip(
    trigger: Stateful<Div>,
    tip: Option<TooltipHint>,
    hovered: bool,
    on_hover: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let Some(hint) = tip else {
        return trigger.on_hover(on_hover);
    };
    let anchor = Rc::new(RefCell::new(None));
    let bounds_writer = anchor.clone();
    let stationary_hint = hint.clone();

    trigger
        .on_prepaint(move |bounds, window, cx| {
            let id = window.with_global_id("tooltip-trigger".into(), |id, _| id.clone());
            *bounds_writer.borrow_mut() = Some((id.clone(), bounds));
            if hovered
                && bounds.contains(&window.mouse_position())
                && let Some(tooltips) = Tooltips::for_window(window, cx)
                && tooltips.owner.borrow().is_none()
            {
                // A collapsed rail can make an already-hovered control eligible mid-gesture.
                let hint = stationary_hint.clone();
                let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
                window.defer(cx, move |window, cx| {
                    if tooltips.owner.borrow().is_none()
                        && hitbox.is_hovered_at(window.mouse_position(), window)
                    {
                        tooltips.show(id, bounds, hint, window, cx);
                    }
                });
            }
        })
        .on_hover(move |entered, window, cx| {
            on_hover(entered, window, cx);
            let Some((id, bounds)) = anchor.borrow().clone() else {
                return;
            };
            let Some(tooltips) = Tooltips::for_window(window, cx) else {
                return;
            };
            if *entered {
                tooltips.show(id, bounds, hint.clone(), window, cx);
            } else if tooltips.owner.borrow().as_ref() == Some(&id) {
                // The previous trigger can report its exit after the next one enters.
                tooltips.owner.borrow_mut().take();
                tooltips.close(window, cx);
            }
        })
        .on_mouse_down(MouseButton::Left, |_, window, cx| {
            if let Some(tooltips) = Tooltips::for_window(window, cx) {
                tooltips.close(window, cx);
            }
        })
}

struct TooltipLabel {
    hint: TooltipHint,
}

impl TooltipLabel {
    fn popup(&self, swap_epoch: Option<usize>) -> Tooltip {
        let theme = self.hint.theme;
        let surface = theme.glass_pill.alpha(1.0);
        let text = div().truncate().child(self.hint.label.clone());
        let text = if let Some(epoch) = swap_epoch {
            text.with_animation(
                ("tooltip-label-swap", epoch),
                Animation::new(SWAP_DURATION),
                |text, progress| {
                    text.opacity(SWAP_START_OPACITY + (1.0 - SWAP_START_OPACITY) * progress)
                },
            )
            .into_any_element()
        } else {
            text.into_any_element()
        };
        Tooltip::new("cortland-tooltip")
            .max_w(rems(16.0))
            .px(rems(0.5))
            .py(rems(VERTICAL_PADDING))
            .rounded(TOOLTIP_RADIUS)
            // Equal opaque stops keep the fill in the ordered paint pass above artwork.
            .bg(linear_gradient(
                180.,
                linear_color_stop(surface, 0.),
                linear_color_stop(surface, 1.),
            ))
            .text_color(theme.text_primary)
            .font(ui_font())
            .text_size(TOOLTIP_TEXT_SIZE)
            .line_height(LINE_HEIGHT)
            .child(text)
    }
}

impl Render for TooltipLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.popup(None)
    }
}

#[cfg(test)]
mod tests {
    use super::{Placement, preferred_placement};
    use gpui_kit::{Bounds, point, px, size};

    #[test]
    fn places_tooltips_toward_the_viewport_interior() {
        let viewport = size(px(960.0), px(620.0));
        let control_size = size(px(28.0), px(28.0));
        for (x, y, expected) in [
            (250.0, 16.0, Placement::Bottom),
            (600.0, 180.0, Placement::Bottom),
            (450.0, 564.0, Placement::Top),
            (16.0, 564.0, Placement::Right),
            (916.0, 280.0, Placement::Left),
        ] {
            let trigger = Bounds::new(point(px(x), px(y)), control_size);
            assert_eq!(preferred_placement(trigger, viewport), expected);
        }
    }
}
