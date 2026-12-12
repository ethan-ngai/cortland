use crate::{
    assets::CortlandIcon,
    components::{glass::icon, pointer_region::pointer_region},
    theme::{AppearanceMode, CortlandTheme, RADIUS_FULL, display_font, tabular_sans_font, ui_font},
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{cell::Cell, rc::Rc, time::Duration};

const HOVER_SPRING: Spring = Spring::new(Duration::from_millis(155)).with_damping(0.90);
const PRESS_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.62);
const TOGGLE_SPRING: Spring = Spring::new(Duration::from_millis(200)).with_damping(0.76);
const ACTIVE_SPRING: Spring = Spring::new(Duration::from_millis(190)).with_damping(0.84);
const SEGMENT_SPRING: Spring = Spring::new(Duration::from_millis(240)).with_damping(0.74);
const SEGMENT_DRAG_SPRING: Spring = Spring::new(Duration::from_millis(65)).with_damping(0.95);
const MENU_OPEN_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.84);
const MENU_CLOSE_SPRING: Spring = Spring::new(Duration::from_millis(120)).with_damping(0.94);

const TOGGLE_WIDTH: f32 = 40.0;
const TOGGLE_HEIGHT: f32 = 22.0;
const TOGGLE_INSET: f32 = 2.0;
const TOGGLE_THUMB_BASE: f32 = 18.0;
const TOGGLE_THUMB_STRETCH: f32 = 3.0;

#[derive(Default, Clone, Copy)]
struct InteractiveState {
    hovered: bool,
    pressed: bool,
}

#[derive(Default, Clone, Copy)]
struct SelectState {
    open: bool,
    hovered: bool,
    pressed: bool,
}

fn lerp_color(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let a = from.to_rgb();
    let b = to.to_rgb();
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

fn reduce_motion(theme: CortlandTheme, cx: &App) -> bool {
    theme.reduce_motion || cx.reduce_motion()
}

pub(crate) fn flat_opaque_fill(color: Hsla) -> Background {
    let solid = color.alpha(1.);
    // Equal opaque stops keep the solid fill in GPUI's ordered paint pass above artwork and glass.
    linear_gradient(
        180.,
        linear_color_stop(solid, 0.),
        linear_color_stop(solid, 1.),
    )
}

pub fn settings_section_header(title: impl Into<SharedString>, theme: CortlandTheme) -> Div {
    div()
        .font(display_font())
        .text_size(rems(0.9375))
        .line_height(rems(1.25))
        .text_color(theme.text_primary)
        .px(rems(0.125))
        .child(title.into())
}

pub fn settings_card(theme: CortlandTheme, rows: Vec<AnyElement>) -> Div {
    let mut card = div()
        .w_full()
        .rounded(rems(0.75))
        .bg(flat_opaque_fill(theme.settings_card_bg))
        .border_1()
        .border_color(theme.settings_card_border)
        .overflow_hidden()
        .flex()
        .flex_col();

    for (index, row) in rows.into_iter().enumerate() {
        if index > 0 {
            card = card.child(div().w_full().h(px(1.)).bg(theme.row_divider));
        }
        card = card.child(row);
    }

    card
}

fn settings_row_layout(
    title: AnyElement,
    description: Option<AnyElement>,
    control: AnyElement,
    theme: CortlandTheme,
) -> Div {
    div()
        .w_full()
        .px(rems(1.))
        .py(rems(0.8125))
        .flex()
        .items_center()
        .justify_between()
        .gap(rems(1.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(rems(0.1875))
                .child(
                    div()
                        .font(ui_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(rems(0.84375))
                        .line_height(rems(1.1875))
                        .text_color(theme.text_primary)
                        .child(title),
                )
                .when_some(description, |col, desc| {
                    col.child(
                        div()
                            .font(ui_font())
                            .text_size(rems(0.75))
                            .line_height(rems(1.0625))
                            .text_color(theme.text_secondary)
                            .child(desc),
                    )
                }),
        )
        .child(div().flex_none().child(control))
}

pub fn settings_row_rich(
    title: impl IntoElement,
    description: impl IntoElement,
    control: impl IntoElement,
    theme: CortlandTheme,
) -> Div {
    settings_row_layout(
        title.into_any_element(),
        Some(description.into_any_element()),
        control.into_any_element(),
        theme,
    )
}

pub fn settings_row(
    title: impl Into<SharedString>,
    description: impl Into<SharedString>,
    control: impl IntoElement,
    theme: CortlandTheme,
) -> Div {
    let title: SharedString = title.into();
    let description: SharedString = description.into();
    settings_row_layout(
        title.into_any_element(),
        (!description.is_empty()).then(|| description.into_any_element()),
        control.into_any_element(),
        theme,
    )
}

type ToggleHandler = Rc<dyn Fn(bool, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct SettingsToggle {
    id: SharedString,
    checked: bool,
    disabled: bool,
    aria_label: Option<SharedString>,
    theme: CortlandTheme,
    on_toggle: ToggleHandler,
}

impl SettingsToggle {
    pub fn new(
        id: impl Into<SharedString>,
        checked: bool,
        theme: CortlandTheme,
        on_toggle: impl Fn(bool, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            checked,
            disabled: false,
            aria_label: None,
            theme,
            on_toggle: Rc::new(on_toggle),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.aria_label = Some(label.into());
        self
    }
}

impl RenderOnce for SettingsToggle {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-toggle-{}", self.id))),
            cx,
            |_, _| InteractiveState::default(),
        );
        let snap = *state.read(cx);
        let reduced = reduce_motion(self.theme, cx);

        let checked_t = spring(
            ("st-checked", self.id.clone()),
            if self.checked { 1.0_f32 } else { 0.0 },
            TOGGLE_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let hover_t = spring(
            ("st-hover", self.id.clone()),
            if snap.hovered && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            HOVER_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("st-press", self.id.clone()),
            if snap.pressed && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let off_bg = lerp_color(
            self.theme.toggle_track_off,
            self.theme
                .toggle_track_off
                .alpha((self.theme.toggle_track_off.a + 0.08).min(1.0)),
            hover_t,
        );
        let on_bg = lerp_color(self.theme.accent, self.theme.accent_text, hover_t * 0.25);
        let track_bg = lerp_color(off_bg, on_bg, checked_t);

        let thumb_w = TOGGLE_THUMB_BASE + press_t * TOGGLE_THUMB_STRETCH;
        let max_left = TOGGLE_WIDTH - TOGGLE_INSET - thumb_w;
        let thumb_left = TOGGLE_INSET + (max_left - TOGGLE_INSET) * checked_t;

        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let up_out_state = state;
        let next_checked = !self.checked;
        let disabled = self.disabled;
        let on_click_cb = self.on_toggle.clone();
        let on_key_cb = self.on_toggle;

        div()
            .id(self.id)
            .relative()
            .w(px(TOGGLE_WIDTH))
            .h(px(TOGGLE_HEIGHT))
            .flex_none()
            .rounded(RADIUS_FULL)
            .bg(track_bg)
            .border_1()
            .border_color(lerp_color(
                self.theme.settings_card_border,
                self.theme.accent.alpha(0.35),
                checked_t,
            ))
            .role(Role::Switch)
            .when_some(self.aria_label, |el, label| el.aria_label(label))
            .when(disabled, |el| el.opacity(0.45))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_color(self.theme.accent_text))
            })
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if !disabled {
                    down_state.update(cx, |s, cx| {
                        s.pressed = true;
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_click(move |_, window, cx| {
                if !disabled {
                    (on_click_cb)(next_checked, window, cx);
                }
            })
            .on_key_down(move |event, window, cx| {
                if !disabled
                    && matches!(event.keystroke.key.as_str(), "space" | "enter")
                    && !event.keystroke.modifiers.modified()
                {
                    cx.stop_propagation();
                    (on_key_cb)(next_checked, window, cx);
                }
            })
            .child(
                div()
                    .absolute()
                    .top(px(TOGGLE_INSET - 1.0))
                    .left(px(thumb_left - 1.0))
                    .w(px(thumb_w))
                    .h(px(TOGGLE_THUMB_BASE))
                    .rounded(RADIUS_FULL)
                    .bg(self.theme.toggle_thumb)
                    .shadow(vec![
                        BoxShadow::new(Pixels::ZERO, px(1.5), hsla(0., 0., 0., 0.24))
                            .blur_radius(px(3.)),
                    ]),
            )
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct SettingsOptionPill {
    id: SharedString,
    label: SharedString,
    active: bool,
    disabled: bool,
    theme: CortlandTheme,
    on_click: ClickHandler,
}

impl SettingsOptionPill {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        active: bool,
        theme: CortlandTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            active,
            disabled: false,
            theme,
            on_click: Box::new(on_click),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SettingsOptionPill {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-pill-{}", self.id))),
            cx,
            |_, _| InteractiveState::default(),
        );
        let snap = *state.read(cx);
        let reduced = reduce_motion(self.theme, cx);

        let active_t = spring(
            ("sp-active", self.id.clone()),
            if self.active { 1.0_f32 } else { 0.0 },
            ACTIVE_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let hover_t = spring(
            ("sp-hover", self.id.clone()),
            if snap.hovered && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            HOVER_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("sp-press", self.id.clone()),
            if snap.pressed && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let inactive_bg = lerp_color(
            hsla(0., 0., 0., 0.),
            self.theme.settings_control_hover,
            hover_t,
        );
        let bg = lerp_color(inactive_bg, self.theme.sidebar_item_active, active_t);
        let border = lerp_color(hsla(0., 0., 0., 0.), self.theme.glass_dock_border, active_t);
        let fg = lerp_color(
            lerp_color(self.theme.text_secondary, self.theme.text_primary, hover_t),
            self.theme.text_primary,
            active_t,
        );

        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let up_out_state = state;
        let disabled = self.disabled;

        div()
            .id(self.id)
            .px(rems(0.625))
            .py(rems(0.28125))
            .rounded(rems(0.4375))
            .bg(bg)
            .border_1()
            .border_color(border)
            .font(ui_font())
            .font_weight(if self.active {
                FontWeight::MEDIUM
            } else {
                FontWeight::NORMAL
            })
            .text_size(rems(0.78125))
            .line_height(rems(1.0625))
            .text_color(fg)
            .opacity(if disabled { 0.45 } else { 1.0 - press_t * 0.14 })
            .role(Role::Button)
            .aria_label(self.label.clone())
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_color(self.theme.accent_text))
            })
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if !disabled {
                    down_state.update(cx, |s, cx| {
                        s.pressed = true;
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_click(move |event, window, cx| {
                if !disabled {
                    (self.on_click)(event, window, cx);
                }
            })
            .child(self.label)
    }
}

type ValueHandler<T> = Rc<dyn Fn(T, &mut Window, &mut App) + 'static>;

#[derive(Default)]
struct SegmentedState {
    dragging: bool,
    pressed: bool,
    press_origin_x: Option<f32>,
    drag_index: Option<f32>,
    hovered_index: Option<usize>,
    track_bounds: Rc<Cell<Bounds<Pixels>>>,
}

enum SegmentLabel {
    Text(SharedString),
    Custom(AnyElement, &'static str),
}

#[derive(IntoElement)]
pub struct SettingsSegmented<T: Clone + PartialEq + 'static> {
    id: SharedString,
    name: SharedString,
    selected: T,
    options: Vec<(SegmentLabel, T)>,
    disabled: bool,
    theme: CortlandTheme,
    on_select: ValueHandler<T>,
}

impl<T: Clone + PartialEq + 'static> SettingsSegmented<T> {
    pub fn new(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        selected: T,
        options: Vec<(SharedString, T)>,
        theme: CortlandTheme,
        on_select: impl Fn(T, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            selected,
            options: options
                .into_iter()
                .map(|(label, value)| (SegmentLabel::Text(label), value))
                .collect(),
            disabled: false,
            theme,
            on_select: Rc::new(on_select),
        }
    }

    pub fn new_rich(
        id: impl Into<SharedString>,
        name: impl Into<SharedString>,
        selected: T,
        options: Vec<(AnyElement, &'static str, T)>,
        theme: CortlandTheme,
        on_select: impl Fn(T, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name: name.into(),
            selected,
            options: options
                .into_iter()
                .map(|(label, text, value)| (SegmentLabel::Custom(label, text), value))
                .collect(),
            disabled: false,
            theme,
            on_select: Rc::new(on_select),
        }
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl<T: Clone + PartialEq + 'static> RenderOnce for SettingsSegmented<T> {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let base_id = self.id;
        let theme = self.theme;
        let disabled = self.disabled;
        let on_select = self.on_select;
        let count = self.options.len();

        let selected_index = self
            .options
            .iter()
            .position(|(_, value)| *value == self.selected)
            .unwrap_or(0);

        let accessible_name = self
            .options
            .get(selected_index)
            .map(|(label, _)| {
                let value = match label {
                    SegmentLabel::Text(value) => value.as_ref(),
                    SegmentLabel::Custom(_, value) => *value,
                };
                format!("{}, {value}", self.name)
            })
            .unwrap_or_else(|| self.name.to_string());
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-seg-{base_id}"))),
            cx,
            |_, _| SegmentedState::default(),
        );
        let (dragging, pressed, drag_index, hovered_index, track_bounds_cell) = {
            let s = state.read(cx);
            (
                s.dragging,
                s.pressed,
                s.drag_index,
                s.hovered_index,
                s.track_bounds.clone(),
            )
        };
        let reduced = reduce_motion(theme, cx);
        let max_index = count.saturating_sub(1) as f32;

        let target_index = if dragging && !disabled {
            drag_index.unwrap_or(selected_index as f32)
        } else {
            selected_index as f32
        }
        .clamp(0.0, max_index);

        let motion = if dragging {
            SEGMENT_DRAG_SPRING
        } else {
            SEGMENT_SPRING
        };
        let animated_index = spring(
            ("sseg-idx", base_id.clone()),
            target_index,
            motion.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, max_index);

        let lift_t = spring(
            ("sseg-lift", base_id.clone()),
            if (pressed || dragging) && !disabled {
                1.0_f32
            } else {
                0.0
            },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let visual_active = if dragging && !disabled {
            drag_index.map_or(selected_index, |idx| idx.round() as usize)
        } else {
            selected_index
        };

        let values: Rc<Vec<T>> = Rc::new(self.options.iter().map(|(_, v)| v.clone()).collect());
        let measured = track_bounds_cell.get();
        let inner_w = f32::from(measured.size.width);
        let inner_h = f32::from(measured.size.height);
        let has_bounds = count > 0 && inner_w > 0.0 && inner_h > 0.0;

        let dark = theme.mode == AppearanceMode::Dark;
        let thumb = has_bounds.then(|| {
            let segment_w = inner_w / count as f32;
            let grow_x = if reduced { 0.0 } else { lift_t * 1.5 };
            let grow_y = if reduced { 0.0 } else { lift_t * 0.75 };
            let raw_left = animated_index * segment_w - grow_x;
            let thumb_w = (segment_w + grow_x * 2.0).min(inner_w);
            let thumb_left = raw_left.clamp(0.0, (inner_w - thumb_w).max(0.0));
            let thumb_top = -grow_y;
            let thumb_h = inner_h + grow_y * 2.0;

            let (top_fill, bottom_fill) = if dark {
                let top_alpha = if theme.reduce_transparency {
                    0.94
                } else {
                    0.78 + lift_t * 0.08
                };
                let bottom_alpha = if theme.reduce_transparency {
                    0.92
                } else {
                    0.62 + lift_t * 0.06
                };
                (
                    theme
                        .glass_pill
                        .blend(theme.glass_specular.alpha(0.24 + lift_t * 0.10))
                        .alpha(top_alpha.min(0.98)),
                    theme.glass_pill.alpha(bottom_alpha.min(0.96)),
                )
            } else {
                let top_alpha = if theme.reduce_transparency {
                    0.99
                } else {
                    0.95 + lift_t * 0.04
                };
                let bottom_alpha = if theme.reduce_transparency {
                    0.96
                } else {
                    0.86 + lift_t * 0.05
                };
                (
                    theme.settings_card_bg.alpha(top_alpha.min(0.99)),
                    theme.glass_pill.alpha(bottom_alpha.min(0.98)),
                )
            };

            let rim_border = lerp_color(
                theme.glass_dock_border,
                theme.glass_specular.alpha(theme.glass_specular.a.min(0.36)),
                lift_t * 0.5,
            );
            let catchlight =
                theme
                    .glass_specular
                    .alpha(if dark { 0.34 + lift_t * 0.12 } else { 0.85 });
            let shadow_alpha = if dark {
                0.30 + lift_t * 0.10
            } else {
                0.14 + lift_t * 0.06
            };

            div()
                .absolute()
                .top(px(thumb_top))
                .left(px(thumb_left))
                .w(px(thumb_w))
                .h(px(thumb_h))
                .rounded(rems(0.4375))
                .overflow_hidden()
                .bg(linear_gradient(
                    180.,
                    linear_color_stop(top_fill, 0.),
                    linear_color_stop(bottom_fill, 1.),
                ))
                .border_1()
                .border_color(rim_border)
                .shadow(vec![
                    BoxShadow::new(
                        Pixels::ZERO,
                        px(1.5 + lift_t * 2.0),
                        theme.dock_shadow_color.alpha(shadow_alpha),
                    )
                    .blur_radius(px(4.0 + lift_t * 5.0)),
                ])
                .child(
                    div()
                        .absolute()
                        .top_0()
                        .left(px(5.))
                        .right(px(5.))
                        .h(px(1.))
                        .bg(catchlight),
                )
        });

        let prepaint_bounds = track_bounds_cell.clone();
        let move_state = state.clone();
        let up_state = state.clone();
        let up_values = values.clone();
        let up_on_select = on_select.clone();

        let tracker_canvas = pointer_region(
            move |bounds, window, _| {
                let prev = prepaint_bounds.get();
                if prev != bounds {
                    prepaint_bounds.set(bounds);
                    if (prev.size.width - bounds.size.width).abs() > px(0.5)
                        || (prev.size.height - bounds.size.height).abs() > px(0.5)
                    {
                        window.request_animation_frame();
                    }
                }
            },
            move |hitbox, window, cx| {
                let bounds = hitbox.bounds;
                let width = f32::from(bounds.size.width);
                if disabled || count == 0 || width <= 0. {
                    return;
                }
                let segment_width = width / count as f32;
                let segment_at = move |x: Pixels| {
                    ((f32::from(x - bounds.origin.x) / segment_width) - 0.5)
                        .clamp(0., (count - 1) as f32)
                };
                let hitbox_id = hitbox.id;
                let hovered_segment = move |window: &Window| {
                    hitbox_id
                        .is_hovered(window)
                        .then(|| segment_at(window.mouse_position().x).round() as usize)
                };
                let set_hover = move_state.clone();
                let update_hover = move |hovered, cx: &mut App| {
                    if set_hover.read(cx).hovered_index != hovered {
                        set_hover.update(cx, |s, cx| {
                            s.hovered_index = hovered;
                            cx.notify();
                        });
                    }
                };
                let hovered = hovered_segment(window);
                if !move_state.read(cx).dragging && move_state.read(cx).hovered_index != hovered {
                    let update_hover = update_hover.clone();
                    window.defer(cx, move |_, cx| update_hover(hovered, cx));
                }

                window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    if !move_state.read(cx).dragging {
                        update_hover(hovered_segment(window), cx);
                        return;
                    }
                    let frac = segment_at(event.position.x);
                    let nearest = frac.round() as usize;
                    move_state.update(cx, |s, cx| {
                        let moved_enough = s
                            .press_origin_x
                            .is_none_or(|origin| (f32::from(event.position.x) - origin).abs() > 2.);
                        let next_drag = if moved_enough {
                            Some(frac)
                        } else {
                            s.drag_index
                        };
                        let changed = s.drag_index != next_drag || s.hovered_index != Some(nearest);
                        s.drag_index = next_drag;
                        s.hovered_index = Some(nearest);
                        if changed {
                            cx.notify();
                        }
                    });
                });

                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if !phase.bubble()
                        || event.button != MouseButton::Left
                        || !up_state.read(cx).dragging
                    {
                        return;
                    }
                    up_state.update(cx, |s, cx| {
                        s.dragging = false;
                        s.pressed = false;
                        s.press_origin_x = None;
                        s.drag_index = None;
                        cx.notify();
                    });
                    // An owned drag may finish outside the track. A covered track
                    // must never turn a release into a selection.
                    if bounds.contains(&event.position) && !hitbox.is_hovered(window) {
                        return;
                    }
                    let index = segment_at(event.position.x).round() as usize;
                    if let Some(value) = up_values.get(index) {
                        (up_on_select)(value.clone(), window, cx);
                    }
                });
            },
        );

        let segments: Vec<AnyElement> = self
            .options
            .into_iter()
            .enumerate()
            .map(|(index, (label, _))| {
                let is_active = index == visual_active;
                let is_hovered = !disabled && hovered_index == Some(index);

                let active_t = spring(
                    format!("sseg-act-{base_id}-{index}"),
                    if is_active { 1.0_f32 } else { 0.0 },
                    ACTIVE_SPRING.with_travel(!reduced),
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);
                let hover_t = spring(
                    format!("sseg-hov-{base_id}-{index}"),
                    if is_hovered { 1.0_f32 } else { 0.0 },
                    HOVER_SPRING.with_travel(!reduced),
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);

                let fg = lerp_color(
                    lerp_color(theme.text_secondary, theme.text_primary, hover_t * 0.85),
                    theme.text_primary,
                    active_t,
                );

                let cell = div()
                    .px(rems(0.6875))
                    .py(rems(0.28125))
                    .flex()
                    .items_center()
                    .justify_center()
                    .whitespace_nowrap()
                    .font(ui_font())
                    .font_weight(if is_active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_size(rems(0.78125))
                    .line_height(rems(1.0625))
                    .text_color(fg);

                match label {
                    SegmentLabel::Text(text) => cell.child(text).into_any_element(),
                    SegmentLabel::Custom(el, _) => cell.child(el).into_any_element(),
                }
            })
            .collect();

        let down_bounds = track_bounds_cell;
        let down_state = state;
        let key_values = values;
        let key_select = on_select;

        div()
            .id(base_id)
            .relative()
            .p(px(2.))
            .rounded(rems(0.5625))
            .bg(theme.settings_control_bg)
            .border_1()
            .border_color(theme.settings_card_border)
            .role(Role::Group)
            .aria_label(accessible_name)
            .when(disabled, |el| el.opacity(0.45))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_color(theme.accent_text))
            })
            .on_mouse_down(MouseButton::Left, move |event, _, cx| {
                if disabled || count == 0 {
                    return;
                }
                cx.stop_propagation();
                let b = down_bounds.get();
                let width = f32::from(b.size.width);
                let x = f32::from(event.position.x);
                let initial_drag = if width > 0.0 {
                    let seg_w = width / count as f32;
                    let frac =
                        ((x - f32::from(b.origin.x)) / seg_w - 0.5).clamp(0.0, (count - 1) as f32);
                    let clicked_idx = frac.round() as usize;
                    if clicked_idx == selected_index {
                        Some(selected_index as f32)
                    } else {
                        Some(frac)
                    }
                } else {
                    None
                };
                down_state.update(cx, |s, cx| {
                    s.dragging = true;
                    s.pressed = true;
                    s.press_origin_x = Some(x);
                    s.drag_index = initial_drag;
                    cx.notify();
                });
            })
            .on_key_down(move |event, window, cx| {
                if disabled || count == 0 || event.keystroke.modifiers.modified() {
                    return;
                }
                let Some(idx) = segment_target(event.keystroke.key.as_str(), selected_index, count)
                else {
                    return;
                };
                cx.stop_propagation();
                if idx != selected_index
                    && let Some(value) = key_values.get(idx)
                {
                    (key_select)(value.clone(), window, cx);
                }
            })
            .child(
                div()
                    .relative()
                    .child(tracker_canvas)
                    .when_some(thumb, |el, thumb| el.child(thumb))
                    .child(
                        div()
                            .relative()
                            .grid()
                            .grid_cols(count.max(1) as u16)
                            .children(segments),
                    ),
            )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectOption {
    pub value: SharedString,
    pub label: SharedString,
}

impl SelectOption {
    pub fn new(value: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self {
            value: value.into(),
            label: label.into(),
        }
    }
}

type SelectHandler = Rc<dyn Fn(SharedString, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct SettingsSelect {
    id: SharedString,
    name: Option<SharedString>,
    selected: SharedString,
    options: Vec<SelectOption>,
    disabled: bool,
    min_width: Pixels,
    theme: CortlandTheme,
    on_select: SelectHandler,
}

impl SettingsSelect {
    pub fn new(
        id: impl Into<SharedString>,
        selected: impl Into<SharedString>,
        options: Vec<SelectOption>,
        theme: CortlandTheme,
        on_select: impl Fn(SharedString, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            name: None,
            selected: selected.into(),
            options,
            disabled: false,
            min_width: px(140.),
            theme,
            on_select: Rc::new(on_select),
        }
    }

    pub fn aria_label(mut self, label: impl Into<SharedString>) -> Self {
        self.name = Some(label.into());
        self
    }
    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn min_width(mut self, width: Pixels) -> Self {
        self.min_width = width;
        self
    }
}

impl RenderOnce for SettingsSelect {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-select-{}", self.id))),
            cx,
            |_, _| SelectState::default(),
        );
        let snap = *state.read(cx);
        let reduced = reduce_motion(self.theme, cx);

        let open_motion = if snap.open {
            MENU_OPEN_SPRING
        } else {
            MENU_CLOSE_SPRING
        };
        let open_t = spring(
            ("ss-open", self.id.clone()),
            if snap.open && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            open_motion.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let hover_t = spring(
            ("ss-hover", self.id.clone()),
            if (snap.hovered || snap.open) && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            HOVER_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("ss-press", self.id.clone()),
            if snap.pressed && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let current_label = self
            .options
            .iter()
            .find(|opt| opt.value == self.selected)
            .map(|opt| opt.label.clone())
            .unwrap_or_else(|| self.selected.clone());

        let bg = lerp_color(
            self.theme.settings_control_bg,
            self.theme.settings_control_hover,
            hover_t,
        );
        let border = lerp_color(
            self.theme.settings_card_border,
            self.theme.glass_dock_border,
            open_t,
        );

        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let up_out_state = state.clone();
        let click_state = state.clone();
        let outside_state = state.clone();
        let disabled = self.disabled;
        let theme = self.theme;
        let show_menu = (snap.open || open_t > 0.01) && !disabled;

        let menu = show_menu.then(|| {
            let slide = if reduced { 0.0 } else { (1.0 - open_t) * 4.0 };
            let surface = theme.settings_dropdown_bg;
            let select_id = self.id.clone();
            let selected_val = self.selected.clone();
            let on_select = self.on_select;
            let options = self.options;

            div().absolute().top_full().right_0().child(
                deferred(
                    anchored()
                        .anchor(Anchor::TopRight)
                        .offset(point(px(0.), px(4. + slide)))
                        .snap_to_window_with_margin(px(8.))
                        .child(
                            div()
                                .id(SharedString::from(format!("{}-menu", select_id)))
                                .min_w(self.min_width.max(px(164.)))
                                .p(rems(0.25))
                                .rounded(rems(0.625))
                                .bg(flat_opaque_fill(surface))
                                .border_1()
                                .border_color(theme.glass_dock_border)
                                .shadow(vec![
                                    BoxShadow::new(Pixels::ZERO, px(12.), theme.dock_shadow_color)
                                        .blur_radius(px(28.)),
                                ])
                                .opacity(open_t)
                                .flex()
                                .flex_col()
                                .gap(px(2.))
                                .occlude()
                                .on_mouse_down_out(move |_, _, cx| {
                                    outside_state.update(cx, |s, cx| {
                                        if s.open {
                                            s.open = false;
                                            cx.notify();
                                        }
                                    });
                                })
                                .on_click(|_, _, cx| cx.stop_propagation())
                                .children(options.into_iter().enumerate().map(|(index, opt)| {
                                    let is_selected = opt.value == selected_val;
                                    let cb = on_select.clone();
                                    let close_state = state.clone();
                                    let value = opt.value;
                                    SettingsSelectRow {
                                        id: SharedString::from(format!("{select_id}-item-{index}")),
                                        label: opt.label,
                                        selected: is_selected,
                                        theme,
                                        on_click: Box::new(move |_, window, cx| {
                                            close_state.update(cx, |s, cx| {
                                                s.open = false;
                                                cx.notify();
                                            });
                                            (cb)(value.clone(), window, cx);
                                        }),
                                    }
                                })),
                        ),
                )
                .with_priority(10),
            )
        });

        div()
            .id(self.id)
            .relative()
            .min_w(self.min_width)
            .h(rems(1.875))
            .px(rems(0.6875))
            .rounded(rems(0.5))
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(0.5))
            .opacity(if disabled { 0.45 } else { 1.0 - press_t * 0.12 })
            .role(Role::Button)
            .aria_label(self.name.map_or_else(
                || current_label.clone(),
                |name| SharedString::from(format!("{name}, {current_label}")),
            ))
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_color(theme.accent_text))
            })
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if !disabled {
                    down_state.update(cx, |s, cx| {
                        s.pressed = true;
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_click(move |_, _, cx| {
                if !disabled {
                    cx.stop_propagation();
                    click_state.update(cx, |s, cx| {
                        s.open = !s.open;
                        cx.notify();
                    });
                }
            })
            .child(
                div()
                    .font(ui_font())
                    .text_size(rems(0.8125))
                    .text_color(theme.text_primary)
                    .truncate()
                    .child(current_label),
            )
            .child(icon(
                CortlandIcon::ChevronDown,
                px(13.),
                lerp_color(theme.text_secondary, theme.text_primary, open_t),
            ))
            .when_some(menu, |el, menu| el.child(menu))
    }
}

#[derive(IntoElement)]
struct SettingsSelectRow {
    id: SharedString,
    label: SharedString,
    selected: bool,
    theme: CortlandTheme,
    on_click: ClickHandler,
}

impl RenderOnce for SettingsSelectRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-sel-row-{}", self.id))),
            cx,
            |_, _| InteractiveState::default(),
        );
        let snap = *state.read(cx);
        let reduced = reduce_motion(self.theme, cx);

        let hover_t = spring(
            ("ssr-hover", self.id.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            HOVER_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let bg = if self.selected {
            lerp_color(
                self.theme.row_active,
                self.theme.settings_control_hover,
                hover_t * 0.5,
            )
        } else {
            self.theme.row_hover.alpha(self.theme.row_hover.a * hover_t)
        };

        let hover_state = state;

        div()
            .id(self.id)
            .w_full()
            .px(rems(0.5625))
            .py(rems(0.4375))
            .rounded(rems(0.375))
            .bg(bg)
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(0.625))
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(self.label.clone())
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_click)
            .child(
                div()
                    .font(ui_font())
                    .font_weight(if self.selected {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_size(rems(0.8125))
                    .text_color(if self.selected {
                        self.theme.text_primary
                    } else {
                        self.theme.text_secondary
                    })
                    .child(self.label),
            )
            .child(
                div()
                    .w(px(14.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .justify_center()
                    .when(self.selected, |slot| {
                        slot.child(icon(CortlandIcon::Check, px(13.), self.theme.text_primary))
                    }),
            )
    }
}

#[derive(IntoElement)]
pub struct SettingsNavItem {
    id: SharedString,
    glyph: CortlandIcon,
    label: SharedString,
    active: bool,
    theme: CortlandTheme,
    on_click: ClickHandler,
}

impl SettingsNavItem {
    pub fn new(
        id: impl Into<SharedString>,
        glyph: CortlandIcon,
        label: impl Into<SharedString>,
        active: bool,
        theme: CortlandTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            glyph,
            label: label.into(),
            active,
            theme,
            on_click: Box::new(on_click),
        }
    }
}

impl RenderOnce for SettingsNavItem {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-nav-{}", self.id))),
            cx,
            |_, _| InteractiveState::default(),
        );
        let snap = *state.read(cx);
        let reduced = reduce_motion(self.theme, cx);

        let active_t = spring(
            ("sni-active", self.id.clone()),
            if self.active { 1.0_f32 } else { 0.0 },
            ACTIVE_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let hover_t = spring(
            ("sni-hover", self.id.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            HOVER_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("sni-press", self.id.clone()),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let inactive_bg = lerp_color(hsla(0., 0., 0., 0.), self.theme.sidebar_item_hover, hover_t);
        let bg = lerp_color(inactive_bg, self.theme.sidebar_item_active, active_t);
        let icon_color = lerp_color(
            lerp_color(self.theme.text_secondary, self.theme.text_primary, hover_t),
            self.theme.text_primary,
            active_t,
        );
        let label_color = lerp_color(
            lerp_color(self.theme.text_secondary, self.theme.text_primary, hover_t),
            self.theme.text_primary,
            active_t,
        );

        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let up_out_state = state;

        div()
            .id(self.id)
            .w_full()
            .px(rems(0.625))
            .py(rems(0.46875))
            .rounded(rems(0.5))
            .bg(bg)
            .flex()
            .items_center()
            .gap(rems(0.5625))
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.opacity(0.76))
            .opacity(1.0 - press_t * 0.12)
            .role(Role::Button)
            .aria_label(self.label.clone())
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down_state.update(cx, |s, cx| {
                    s.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_click)
            .child(icon(self.glyph, px(15.), icon_color))
            .child(
                div()
                    .font(ui_font())
                    .font_weight(if self.active {
                        FontWeight::MEDIUM
                    } else {
                        FontWeight::NORMAL
                    })
                    .text_size(rems(0.8125))
                    .line_height(rems(1.125))
                    .text_color(label_color)
                    .truncate()
                    .child(self.label),
            )
    }
}

#[derive(IntoElement)]
pub struct SettingsActionButton {
    id: SharedString,
    label: SharedString,
    glyph: Option<CortlandIcon>,
    primary: bool,
    destructive: bool,
    disabled: bool,
    theme: CortlandTheme,
    on_click: ClickHandler,
}

impl SettingsActionButton {
    pub fn new(
        id: impl Into<SharedString>,
        label: impl Into<SharedString>,
        theme: CortlandTheme,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            glyph: None,
            primary: false,
            destructive: false,
            disabled: false,
            theme,
            on_click: Box::new(on_click),
        }
    }

    pub fn icon(mut self, glyph: CortlandIcon) -> Self {
        self.glyph = Some(glyph);
        self
    }

    pub fn primary(mut self, primary: bool) -> Self {
        self.primary = primary;
        self
    }

    pub fn destructive(mut self, destructive: bool) -> Self {
        self.destructive = destructive;
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }
}

impl RenderOnce for SettingsActionButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("settings-action-{}", self.id))),
            cx,
            |_, _| InteractiveState::default(),
        );
        let snap = *state.read(cx);
        let reduced = reduce_motion(self.theme, cx);

        let hover_t = spring(
            ("sab-hover", self.id.clone()),
            if snap.hovered && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            HOVER_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("sab-press", self.id.clone()),
            if snap.pressed && !self.disabled {
                1.0_f32
            } else {
                0.0
            },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let rest_bg = if self.primary {
            self.theme.primary_button_bg
        } else if self.destructive {
            self.theme.accent_soft
        } else {
            self.theme.settings_control_bg
        };
        let hover_bg = if self.primary {
            self.theme
                .primary_button_bg
                .blend(self.theme.primary_button_fg.alpha(0.14))
        } else if self.destructive {
            self.theme
                .accent
                .alpha((self.theme.accent_soft.a + 0.10).min(0.32))
        } else {
            self.theme.settings_control_hover
        };
        let bg = lerp_color(rest_bg, hover_bg, hover_t);
        let fg = if self.primary {
            self.theme.primary_button_fg
        } else if self.destructive {
            self.theme.accent_text
        } else {
            lerp_color(self.theme.text_secondary, self.theme.text_primary, hover_t)
        };
        let border = if self.destructive {
            self.theme.accent.alpha(0.30)
        } else {
            self.theme.settings_card_border
        };

        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let up_out_state = state;
        let disabled = self.disabled;

        div()
            .id(self.id)
            .h(rems(1.8125))
            .px(rems(0.6875))
            .rounded(RADIUS_FULL)
            .bg(bg)
            .border_1()
            .border_color(border)
            .flex()
            .items_center()
            .gap(rems(0.375))
            .font(ui_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(rems(0.78125))
            .line_height(rems(1.0625))
            .text_color(fg)
            .opacity(if disabled { 0.45 } else { 1.0 - press_t * 0.14 })
            .role(Role::Button)
            .aria_label(self.label.clone())
            .when(!disabled, |el| {
                el.cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|s| s.border_color(self.theme.accent_text))
            })
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                if !disabled {
                    down_state.update(cx, |s, cx| {
                        s.pressed = true;
                        cx.notify();
                    });
                }
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_click(move |event, window, cx| {
                if !disabled {
                    (self.on_click)(event, window, cx);
                }
            })
            .when_some(self.glyph, |el, glyph| el.child(icon(glyph, px(13.), fg)))
            .child(self.label)
    }
}

#[derive(IntoElement)]
pub struct SettingsKeycap {
    label: SharedString,
    theme: CortlandTheme,
}

impl SettingsKeycap {
    pub fn new(label: impl Into<SharedString>, theme: CortlandTheme) -> Self {
        Self {
            label: label.into(),
            theme,
        }
    }
}

impl RenderOnce for SettingsKeycap {
    fn render(self, _window: &mut Window, _cx: &mut App) -> impl IntoElement {
        div()
            .min_w(rems(1.375))
            .h(rems(1.375))
            .px(rems(0.375))
            .rounded(rems(0.3125))
            .bg(self.theme.settings_control_bg)
            .border_1()
            .border_color(self.theme.settings_card_border)
            .flex()
            .items_center()
            .justify_center()
            .font(tabular_sans_font())
            .font_weight(FontWeight::MEDIUM)
            .text_size(rems(0.6875))
            .line_height(rems(0.875))
            .text_color(self.theme.text_secondary)
            .child(self.label)
    }
}

fn segment_target(key: &str, current: usize, count: usize) -> Option<usize> {
    let last = count.checked_sub(1)?;
    match key {
        "left" => Some(current.saturating_sub(1)),
        "right" => Some((current + 1).min(last)),
        "home" => Some(0),
        "end" => Some(last),
        _ => None,
    }
}

#[cfg(test)]
mod navigation_tests {
    use super::segment_target;
    #[test]
    fn segment_navigation_consumes_edges_without_changing_selection() {
        assert_eq!(segment_target("left", 0, 3), Some(0));
        assert_eq!(segment_target("right", 2, 3), Some(2));
        assert_eq!(segment_target("home", 2, 3), Some(0));
        assert_eq!(segment_target("end", 0, 3), Some(2));
        assert_eq!(segment_target("right", 0, 0), None);
        assert_eq!(segment_target("q", 1, 3), None);
    }
}
