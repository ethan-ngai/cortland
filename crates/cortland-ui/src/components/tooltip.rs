use crate::{
    app::CortlandApp,
    theme::{CortlandTheme, TOOLTIP_TEXT_SIZE, ui_font},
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
const REVEAL_SPRING: Spring = Spring::new(Duration::from_millis(235));
const CLOSE_SPRING: Spring = Spring::new(Duration::from_millis(150));
const SWITCH_SPRING: Spring = Spring::new(Duration::from_millis(170));
const SWITCH_START_SCALE: f32 = 0.96;
const LINE_HEIGHT: Pixels = px(16.0);
const VERTICAL_PADDING: f32 = 0.25;

#[derive(Default)]
struct TooltipHosts(HashMap<WindowId, WeakEntity<CortlandApp>>);

impl Global for TooltipHosts {}

#[derive(Clone)]
pub(crate) struct TooltipHint {
    label: SharedString,
    theme: CortlandTheme,
    placement: Placement,
}

impl TooltipHint {
    pub(crate) fn new(
        label: impl Into<SharedString>,
        theme: CortlandTheme,
        placement: Placement,
    ) -> Self {
        Self {
            label: label.into(),
            theme,
            placement,
        }
    }
}

#[derive(Clone)]
pub(crate) struct Tooltips {
    pub(crate) overlay: Entity<TooltipOverlay>,
    owner: Rc<RefCell<Option<GlobalElementId>>>,
    revealing: Rc<Cell<bool>>,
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
        let revealing = Rc::new(Cell::new(false));
        let reveal_target = revealing.clone();
        let overlay = cx.new(|_| {
            let last_epoch = Cell::new(None);
            TooltipOverlay::new().render_with(move |label, transition, window, cx| {
                let label = match label.downcast::<TooltipLabel>() {
                    Ok(label) => label,
                    Err(label) => return label.into_any_element(),
                };
                let reduce_motion = cx.reduce_motion() || label.read(cx).hint.theme.reduce_motion;
                let (epoch, switching) = match transition {
                    TooltipTransition::Enter { epoch } => (epoch, false),
                    TooltipTransition::Switch { epoch, .. } => (epoch, true),
                };
                let initial = last_epoch.replace(Some(epoch)) != Some(epoch);
                if initial && !reduce_motion {
                    Self::start_motion(window, cx);
                }
                let revealing = reveal_target.get();
                let reveal_motion = if revealing {
                    REVEAL_SPRING
                } else {
                    CLOSE_SPRING
                };
                let progress = spring(
                    "tooltip-reveal",
                    if revealing && (switching || !initial || reduce_motion) {
                        1.0_f32
                    } else {
                        0.0
                    },
                    reveal_motion
                        .with_travel(!(reduce_motion || initial || switching && revealing)),
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);
                let scale = if switching && !reduce_motion {
                    let progress = spring(
                        "tooltip-switch",
                        if initial { 0.0_f32 } else { 1.0 },
                        SWITCH_SPRING.with_travel(!initial),
                        window,
                        cx,
                    )
                    .clamp(0.0, 1.0);
                    SWITCH_START_SCALE + (1.0 - SWITCH_START_SCALE) * progress
                } else {
                    1.0
                };
                let label = label.read(cx);
                let popup = div().child(label.render_scaled(scale)).into_any_element();
                if progress == 1.0 {
                    return popup;
                }

                TooltipReveal {
                    popup,
                    anchor_x: label.side_anchor_x,
                    progress,
                }
                .into_any()
            })
        });
        Self {
            overlay,
            owner: Rc::default(),
            revealing,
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
        self.revealing.set(false);
        self.overlay.update(cx, |overlay, cx| overlay.hide(cx));
    }

    fn close(&self, window: &mut Window, cx: &mut App) {
        self.revealing.set(false);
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
        self.revealing.set(true);
        let placement = hint.placement;
        let label: AnyView = cx
            .new(|_| TooltipLabel {
                hint,
                side_anchor_x: matches!(placement, Placement::Left | Placement::Right)
                    .then(|| bounds.center().x),
            })
            .into();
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
    side_anchor_x: Option<Pixels>,
}

impl TooltipLabel {
    fn render_scaled(&self, scale: f32) -> Tooltip {
        let theme = self.hint.theme;
        let surface = theme.glass_pill.alpha(1.0);
        Tooltip::new("cortland-tooltip")
            .max_w(rems(16.0 * scale))
            .px(rems(0.5 * scale))
            .py(rems(VERTICAL_PADDING * scale))
            .rounded(rems(0.375 * scale))
            .border_1()
            .border_color(surface.blend(theme.glass_border))
            // Equal opaque stops keep the fill in the ordered paint pass above artwork.
            .bg(linear_gradient(
                180.,
                linear_color_stop(surface, 0.),
                linear_color_stop(surface, 1.),
            ))
            .text_color(theme.text_primary)
            .font(ui_font())
            .text_size(TOOLTIP_TEXT_SIZE * scale)
            .line_height(LINE_HEIGHT * scale)
            .child(div().truncate().child(self.hint.label.clone()))
    }
}

impl Render for TooltipLabel {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        self.render_scaled(1.0)
    }
}

struct TooltipReveal {
    popup: AnyElement,
    anchor_x: Option<Pixels>,
    progress: f32,
}

impl Element for TooltipReveal {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.popup.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        self.popup.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        mut bounds: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        // Clip the paint so positioning uses the full label width even when it flips sides.
        let visible_width = bounds.size.width * self.progress;
        bounds.origin.x = match self.anchor_x {
            Some(anchor_x) if bounds.center().x < anchor_x => bounds.right() - visible_width,
            Some(_) => bounds.left(),
            None => bounds.center().x - visible_width / 2.0,
        };
        bounds.size.width = visible_width;
        window.with_content_mask(Some(ContentMask { bounds }), |window| {
            self.popup.paint(window, cx);
        });
    }
}
