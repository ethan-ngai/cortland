//! Faithful Apple Liquid Glass interactive surface for GPUI.
//!
//! Combines the continuous-corner surface distance field + Snell refraction + two-sided bevel lens (`liquid_glass_optics`)
//! with Apple's SwiftUI `.glassEffect(.regular.interactive())` motion model:
//! - Fixed outer layout slot so neighboring controls never jitter
//! - Press down scales subtly (`1.00 -> 1.04` on pills, `1.015` on dock) with
//!   `spring(damping = 0.55, stiffness = 900)` and settles with `damping = 0.72`
//! - Smooth, zero-jitter monotonic displacement elasticity (`tanh`) during active
//!   drag (never noisy frame-to-frame velocity differentiation), automatically
//!   yielding whenever a child slider or drag gesture owns the pointer
//! - Calibrated `+0.06` Gaussian internal touch illumination (`sigma = min(w, h)`)
//!   that tracks while pressed and freezes while fading out (`260ms`) on release

#[cfg(not(feature = "baked-glass"))]
use crate::liquid_glass_optics::FROSTED_GLASS_BEVEL_WIDTH;
pub use crate::liquid_glass_optics::GlassClarity;
#[cfg(feature = "baked-glass")]
use crate::liquid_glass_optics::{GlassLensParams, cached_glass_lens};
use crate::{
    artwork::BackdropAsset,
    components::pointer_region::pointer_region,
    theme::{AppearanceMode, CortlandTheme, DOCK_HEIGHT, DOCK_RADIUS, RADIUS_FULL},
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

const SCALE_DOWN_SPRING: Spring = Spring::new(Duration::from_millis(209)).with_damping(0.55);
const SCALE_UP_SPRING: Spring = Spring::new(Duration::from_millis(237)).with_damping(0.72);
const GEL_SPRING: Spring = Spring::new(Duration::from_millis(270)).with_damping(0.66);
const TOUCH_IN_SPRING: Spring = Spring::new(Duration::from_millis(90)).with_damping(1.0);
const TOUCH_OUT_SPRING: Spring = Spring::new(Duration::from_millis(260)).with_damping(1.0);
const BUTTON_REVEAL_SPRING: Spring = Spring::new(Duration::from_millis(160)).with_damping(1.0);
const ICON_HOVER_SCOPE: &str = "liquid-glass-icon-hover";

fn individual_icon_hover_allowed(path: &[ElementId]) -> bool {
    path.iter()
        .rev()
        .find_map(|id| match id {
            ElementId::NamedInteger(name, enabled) if name.as_ref() == ICON_HOVER_SCOPE => {
                Some(*enabled != 0)
            }
            _ => None,
        })
        .unwrap_or(true)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassKind {
    Pill,
    Dock,
    Menu,
    PrimaryPill,
}

#[derive(Clone, Copy)]
struct InteractiveGlassState {
    bounds: Bounds<Pixels>,
    window_size: Size<Pixels>,
    hovered: bool,
    pressed: bool,
    /// Pointer position in local `[0.0 .. 1.0]` space; freezes on release while glow fades.
    touch_uv: (f32, f32),
    press_origin: Option<Point<Pixels>>,
    /// Smooth pointer displacement in px from `press_origin` while actively pulling.
    drag_delta: (f32, f32),
}

impl Default for InteractiveGlassState {
    fn default() -> Self {
        Self {
            bounds: Bounds::default(),
            window_size: size(px(1360.), px(860.)),
            hovered: false,
            pressed: false,
            touch_uv: (0.5, 0.5),
            press_origin: None,
            drag_delta: (0.0, 0.0),
        }
    }
}

type HoverHandler = Box<dyn Fn(&bool, &mut Window, &mut App) + 'static>;
type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

struct EmbeddedButton {
    focus: FocusHandle,
    label: SharedString,
    revealed: bool,
}

#[derive(IntoElement)]
pub struct LiquidGlass {
    id: SharedString,
    theme: CortlandTheme,
    kind: GlassKind,
    clarity: GlassClarity,
    readable_body: bool,
    active: bool,
    individual_icon_hover: bool,
    embedded_button: Option<EmbeddedButton>,
    radius: Pixels,
    width: f32,
    height: f32,
    width_motion: Option<(Spring, Pixels)>,
    height_motion: Option<(Spring, Pixels)>,
    backdrop: Option<BackdropAsset>,
    backdrop_id: u64,
    style: StyleRefinement,
    children: Vec<AnyElement>,
    on_click: Option<ClickHandler>,
    on_hover: Option<HoverHandler>,
}

impl LiquidGlass {
    pub fn new(id: impl Into<SharedString>, kind: GlassKind, theme: CortlandTheme) -> Self {
        let (width, height, radius) = match kind {
            GlassKind::Dock => (700.0, DOCK_HEIGHT.into(), DOCK_RADIUS),
            GlassKind::Menu => (272.0, 160.0, RADIUS_FULL),
            GlassKind::PrimaryPill => (124.0, 38.0, RADIUS_FULL),
            GlassKind::Pill => (36.0, 36.0, RADIUS_FULL),
        };
        Self {
            id: id.into(),
            theme,
            kind,
            clarity: GlassClarity::default(),
            readable_body: false,
            active: false,
            individual_icon_hover: false,
            embedded_button: None,
            radius,
            width,
            height,
            width_motion: None,
            height_motion: None,
            backdrop: None,
            backdrop_id: 0,
            style: StyleRefinement::default(),
            children: Vec::new(),
            on_click: None,
            on_hover: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
        self
    }

    pub fn clarity(mut self, clarity: GlassClarity) -> Self {
        self.clarity = clarity;
        self
    }

    pub(crate) fn with_readable_body(mut self) -> Self {
        self.readable_body = true;
        self
    }

    pub(crate) fn with_individual_icon_hover(mut self) -> Self {
        self.individual_icon_hover = true;
        self
    }

    fn content_id(&self) -> ElementId {
        ElementId::NamedInteger(
            ICON_HOVER_SCOPE.into(),
            u64::from(self.individual_icon_hover),
        )
    }

    pub(crate) fn allows_individual_icon_hover(window: &mut Window, id: &SharedString) -> bool {
        window.with_global_id(id.clone().into(), |path, _| {
            individual_icon_hover_allowed(path)
        })
    }

    pub(crate) fn embedded_button(
        mut self,
        focus: FocusHandle,
        label: impl Into<SharedString>,
        revealed: bool,
    ) -> Self {
        self.embedded_button = Some(EmbeddedButton {
            focus,
            label: label.into(),
            revealed,
        });
        self
    }

    pub fn radius(mut self, radius: Pixels) -> Self {
        self.radius = radius;
        self
    }

    pub fn glass_size(mut self, width: f32, height: f32) -> Self {
        self.width = width;
        self.height = height;
        self
    }

    pub fn glass_circle(self, diameter: f32) -> Self {
        self.glass_size(diameter, diameter)
    }

    pub(crate) fn animate_height(mut self, motion: Spring, maximum: Pixels) -> Self {
        self.height_motion = Some((motion, maximum));
        self
    }

    pub(crate) fn animate_width(mut self, motion: Spring, maximum: Pixels) -> Self {
        self.width_motion = Some((motion, maximum));
        self
    }

    pub fn backdrop(mut self, backdrop: BackdropAsset, backdrop_id: u64) -> Self {
        self.backdrop = Some(backdrop);
        self.backdrop_id = backdrop_id;
        self
    }

    pub fn on_hover(mut self, handler: impl Fn(&bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_hover = Some(Box::new(handler));
        self
    }

    pub fn on_click(
        mut self,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(handler));
        self
    }
}

impl ParentElement for LiquidGlass {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl Styled for LiquidGlass {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for LiquidGlass {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_key = ElementId::from(SharedString::from(format!("lg-phys-{}", self.id)));
        let state = window.use_keyed_state(state_key, cx, |_, _| InteractiveGlassState::default());
        let snap = *state.read(cx);

        let reduce_motion = self.theme.reduce_motion || cx.reduce_motion();
        #[cfg(feature = "baked-glass")]
        let (lens_width, lens_height) = (self.width, self.height);
        if let Some((motion, maximum)) = self.width_motion {
            self.width = spring(
                ("lg-width", self.id.clone()),
                self.width,
                motion.with_travel(!reduce_motion),
                window,
                cx,
            )
            .clamp(1.0, f32::from(maximum).max(1.0));
        }
        if let Some((motion, maximum)) = self.height_motion {
            self.height = spring(
                ("lg-height", self.id.clone()),
                self.height,
                motion.with_travel(!reduce_motion),
                window,
                cx,
            )
            .clamp(1.0, f32::from(maximum).max(1.0));
        }
        let menu = self.kind == GlassKind::Menu;
        let active_press = !menu && snap.pressed && !cx.has_active_drag();
        let revealed = self.embedded_button.as_ref().is_none_or(|button| {
            button.revealed
                || active_press
                || (window.last_input_was_keyboard() && button.focus.is_focused(window))
        });
        let opacity = self.embedded_button.as_ref().map_or(1., |_| {
            spring(
                ("lg-reveal", self.id.clone()),
                f32::from(revealed),
                BUTTON_REVEAL_SPRING.with_travel(!reduce_motion && !active_press),
                window,
                cx,
            )
            .clamp(0., 1.)
        });

        let standalone = self.embedded_button.is_none();
        let content_id = self.content_id();
        let button = div()
            .id(self.id.clone())
            .relative()
            .flex_none()
            .w(px(self.width))
            .h(px(self.height))
            // Menu panels own hit testing while their glass fades out independently.
            .when(standalone && !menu, |el| el.block_mouse_except_scroll())
            .when_some(self.embedded_button, |el, button| {
                let focus = button.focus.tab_stop(true);
                el.rounded(self.radius)
                    .track_focus(&focus)
                    .role(Role::Button)
                    .aria_label(button.label)
                    .focus_visible(|style| style.border_1().border_color(self.theme.text_primary))
                    // Keep a pull that ends on the card from activating its link.
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        focus.focus(window, cx);
                        cx.stop_propagation();
                    })
            })
            .when(!menu || self.on_hover.is_some(), |el| {
                let hover_state = state.clone();
                let on_hover = self.on_hover;
                el.on_hover(move |entered, window, cx| {
                    if !menu && hover_state.read(cx).hovered != *entered {
                        hover_state.update(cx, |s, cx| {
                            s.hovered = *entered;
                            cx.notify();
                        });
                    }
                    if let Some(handler) = &on_hover {
                        handler(entered, window, cx);
                    }
                })
            })
            .when_some(self.on_click, |el, handler| {
                el.cursor_pointer().on_click(handler)
            });

        if opacity <= 0. {
            return button;
        }

        // Channel 1: Press scale (1.00 -> 1.04 on pills, 1.014 on large squircle dock)
        let (scale, gel_x, gel_y, shift_x, shift_y, touch_amt) = if menu {
            (1.0_f32, 1.0_f32, 1.0_f32, 0.0_f32, 0.0_f32, 0.0_f32)
        } else {
            let max_scale_delta = match self.kind {
                GlassKind::Dock => 0.014,
                GlassKind::Menu => 0.0,
                GlassKind::PrimaryPill => 0.04,
                GlassKind::Pill => 0.045,
            };
            let target_scale = if reduce_motion {
                1.0
            } else if active_press {
                1.0 + max_scale_delta
            } else if snap.hovered && self.kind != GlassKind::Dock {
                1.0 + max_scale_delta * 0.28
            } else {
                1.0
            };
            let scale_policy = if active_press {
                SCALE_DOWN_SPRING
            } else {
                SCALE_UP_SPRING
            };
            let scale = spring(
                ("lg-scale", self.id.clone()),
                target_scale,
                scale_policy,
                window,
                cx,
            );

            // Channel 2: Smooth monotonic displacement elasticity (tanh — zero frame-dt spikes!)
            let (target_norm_x, target_norm_y) = if reduce_motion || !active_press {
                (0.0_f32, 0.0_f32)
            } else {
                (
                    (snap.drag_delta.0 / 68.0).tanh(),
                    (snap.drag_delta.1 / 52.0).tanh(),
                )
            };
            // Keep short pulls under the pointer, then spring back from the actual displacement.
            let pull_motion = GEL_SPRING.with_travel(standalone || !active_press);
            let norm_x = spring(
                ("lg-nx", self.id.clone()),
                target_norm_x,
                pull_motion,
                window,
                cx,
            );
            let norm_y = spring(
                ("lg-ny", self.id.clone()),
                target_norm_y,
                pull_motion,
                window,
                cx,
            );

            // Subtle volume-conserving gel stretch + gentle magnetic follow shift inside slot
            let (max_stretch, max_shift) = match self.kind {
                GlassKind::Dock => (0.022_f32, 3.5_f32),
                GlassKind::Menu => (0., 0.),
                GlassKind::PrimaryPill => (0.045_f32, 2.5_f32),
                GlassKind::Pill => (0.05_f32, 2.5_f32),
            };
            let gel_x = 1.0 + max_stretch * norm_x.abs() - max_stretch * 0.45 * norm_y.abs();
            let gel_y = 1.0 + max_stretch * norm_y.abs() - max_stretch * 0.45 * norm_x.abs();
            let shift_x = norm_x * max_shift;
            let shift_y = norm_y * max_shift * 0.65;

            // Channel 3: Internal Gaussian touch illumination (+0.06 peak luminance)
            let target_touch = if active_press {
                if reduce_motion { 0.5 } else { 1.0 }
            } else if snap.hovered {
                0.38
            } else {
                0.0
            };
            let touch_policy = if active_press {
                TOUCH_IN_SPRING
            } else {
                TOUCH_OUT_SPRING
            };
            let touch_amt = spring(
                ("lg-touch", self.id.clone()),
                target_touch,
                touch_policy,
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            (scale, gel_x, gel_y, shift_x, shift_y, touch_amt)
        };

        let button = if menu && cfg!(not(feature = "baked-glass")) {
            button
        } else {
            let tracker = state.clone();
            let tracker_canvas = pointer_region(
                {
                    let st = tracker.clone();
                    move |bounds, window, cx| {
                        let viewport = window.viewport_size();
                        let cur = *st.read(cx);
                        if cur.bounds != bounds || cur.window_size != viewport {
                            st.update(cx, |s, _| {
                                s.bounds = bounds;
                                s.window_size = viewport;
                            });
                            if menu
                                && (cur.bounds.size.width == px(0.)
                                    || cur.bounds.origin != bounds.origin
                                    || cur.window_size != viewport)
                            {
                                window.request_animation_frame();
                            }
                        }
                    }
                },
                move |hitbox, window, _| {
                    if menu {
                        return;
                    }
                    let move_st = tracker.clone();
                    let hover_hitbox = hitbox.id;
                    window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                        if !phase.bubble() {
                            return;
                        }
                        let cur = *move_st.read(cx);
                        let b = cur.bounds;
                        if b.size.width <= px(0.) || b.size.height <= px(0.) {
                            return;
                        }
                        // If a child slider claimed a drag, immediately release dock pull cleanly
                        if cur.pressed && cx.has_active_drag() {
                            move_st.update(cx, |s, cx| {
                                s.pressed = false;
                                s.press_origin = None;
                                s.drag_delta = (0.0, 0.0);
                                cx.notify();
                            });
                            return;
                        }

                        let inside = hover_hitbox.is_hovered(window);
                        if inside || cur.pressed {
                            let u =
                                ((event.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                            let v =
                                ((event.position.y - b.origin.y) / b.size.height).clamp(0.0, 1.0);
                            let drag_delta = if cur.pressed {
                                cur.press_origin.map_or((0.0, 0.0), |origin| {
                                    (
                                        f32::from(event.position.x - origin.x),
                                        f32::from(event.position.y - origin.y),
                                    )
                                })
                            } else {
                                (0.0, 0.0)
                            };

                            move_st.update(cx, |s, cx| {
                                let changed = (s.pressed
                                    && ((s.drag_delta.0 - drag_delta.0).abs() > 0.5
                                        || (s.drag_delta.1 - drag_delta.1).abs() > 0.5
                                        || (s.touch_uv.0 - u).abs() > 0.015
                                        || (s.touch_uv.1 - v).abs() > 0.015))
                                    || (!s.pressed && inside && (s.touch_uv.0 - u).abs() > 0.02);
                                s.touch_uv = (u, v);
                                s.drag_delta = drag_delta;
                                if changed {
                                    cx.notify();
                                }
                            });
                        }
                    });

                    let down_st = tracker.clone();
                    window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                        if !phase.bubble()
                            || event.button != MouseButton::Left
                            || cx.has_active_drag()
                            || !hitbox.is_hovered(window)
                        {
                            return;
                        }
                        let b = hitbox.bounds;
                        let u = ((event.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                        let v = ((event.position.y - b.origin.y) / b.size.height).clamp(0.0, 1.0);
                        down_st.update(cx, |s, cx| {
                            s.pressed = true;
                            s.touch_uv = (u, v);
                            s.press_origin = Some(event.position);
                            s.drag_delta = (0.0, 0.0);
                            cx.notify();
                        });
                    });

                    let up_st = tracker;
                    window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                        if phase.bubble() || event.button != MouseButton::Left {
                            return;
                        }
                        if up_st.read(cx).pressed {
                            up_st.update(cx, |s, cx| {
                                s.pressed = false;
                                s.press_origin = None;
                                s.drag_delta = (0.0, 0.0);
                                cx.notify();
                            });
                        }
                    });
                },
            );
            button.child(tracker_canvas)
        };

        let win_w = f32::from(snap.window_size.width).max(1.0);
        let win_h = f32::from(snap.window_size.height).max(1.0);
        let uv_rect = if snap.bounds.size.width > px(0.) && snap.bounds.size.height > px(0.) {
            [
                f32::from(snap.bounds.origin.x) / win_w,
                f32::from(snap.bounds.origin.y) / win_h,
                f32::from(snap.bounds.size.width) / win_w,
                f32::from(snap.bounds.size.height) / win_h,
            ]
        } else {
            [0.3, 0.5, self.width / win_w, self.height / win_h]
        };

        let dark = self.theme.mode == AppearanceMode::Dark;
        #[cfg(not(feature = "baked-glass"))]
        let effective_radius = f32::from(self.radius).min(self.width.min(self.height) * 0.5);
        let glass_tint = match self.clarity {
            GlassClarity::Tinted => self.theme.glass_tinted,
            GlassClarity::Frosted => self.theme.glass_frosted,
            GlassClarity::Clear if self.active => self.theme.accent,
            GlassClarity::Clear => self.theme.glass_dock,
        };

        // Metal, Direct3D and wgpu decode the same gradient metadata.
        #[cfg(not(feature = "baked-glass"))]
        let (lens_image, gpu_glass_bg) = {
            let _ = uv_rect;
            let bg = if self.kind != GlassKind::PrimaryPill {
                let sentinel_angle = match (self.clarity, dark) {
                    (GlassClarity::Clear, true) => -7331.0,
                    (GlassClarity::Clear, false) => -7332.0,
                    (GlassClarity::Frosted, true) => -7333.0,
                    (GlassClarity::Frosted, false) => -7334.0,
                    (GlassClarity::Tinted, true) => -7339.0,
                    (GlassClarity::Tinted, false) => -7340.0,
                };
                let tint_strength = if self.clarity == GlassClarity::Tinted {
                    glass_tint.a
                } else if self.clarity == GlassClarity::Frosted {
                    if self.theme.reduce_transparency {
                        0.94
                    } else {
                        0.78
                    }
                } else if self.theme.reduce_transparency {
                    if dark { 0.80 } else { 0.84 }
                } else if self.active {
                    if dark { 0.26 } else { 0.22 }
                } else if dark {
                    0.055
                } else {
                    0.22
                };
                // The shader owns the corner so GPUI never splits the lens into strips.
                let corner_fraction = effective_radius / self.width.min(self.height).max(1.);
                let material_parameter = match self.clarity {
                    GlassClarity::Clear => {
                        f32::from(self.active) + 0.25 * f32::from(self.readable_body)
                    }
                    GlassClarity::Frosted => FROSTED_GLASS_BEVEL_WIDTH * window.scale_factor(),
                    GlassClarity::Tinted => window.scale_factor(),
                };
                Some(linear_gradient(
                    sentinel_angle,
                    // Keep material density separate from element opacity.
                    linear_color_stop(glass_tint.alpha(1.0), tint_strength),
                    linear_color_stop(hsla(0., 0., corner_fraction, 1.), material_parameter),
                ))
            } else {
                None
            };
            (None::<std::sync::Arc<Image>>, bg)
        };

        #[cfg(feature = "baked-glass")]
        let (lens_image, gpu_glass_bg) = {
            let lens = if self.kind != GlassKind::PrimaryPill {
                // Stretch the target lens during resize instead of baking a texture per frame.
                let mut lens_uv = uv_rect;
                if self.width_motion.is_some() {
                    lens_uv[2] = lens_width / win_w;
                }
                if self.height_motion.is_some() {
                    lens_uv[3] = lens_height / win_h;
                }
                Some(cached_glass_lens(
                    GlassLensParams {
                        width: lens_width.round() as u32,
                        height: lens_height.round() as u32,
                        radius: f32::from(self.radius).min(lens_width.min(lens_height) * 0.5),
                        dark,
                        active: self.active,
                        clarity: self.clarity,
                        readable_body: self.readable_body && self.clarity == GlassClarity::Clear,
                        reduce_transparency: self.theme.reduce_transparency,
                        tint: glass_tint,
                        uv_rect: lens_uv,
                        backdrop_id: self.backdrop_id,
                    },
                    self.backdrop.as_ref(),
                ))
            } else {
                None
            };
            (lens, None::<Background>)
        };

        let sx = (scale * gel_x).clamp(0.96, 1.08);
        let sy = (scale * gel_y).clamp(0.96, 1.08);
        let grow_x = self.width * (sx - 1.0) * 0.5;
        let grow_y = self.height * (sy - 1.0) * 0.5;

        let white = hsla(0., 0., 1., 1.);
        // A menu shadow painted here would be captured by its own backdrop.
        let drop_shadow = match self.kind {
            GlassKind::Menu => None,
            GlassKind::Dock => Some(
                BoxShadow::new(
                    px(-shift_x * 0.35),
                    px(18.0 + shift_y * 0.35 + (scale - 1.0) * 60.0),
                    self.theme.dock_shadow_color.alpha(0.42),
                )
                .blur_radius(px(40.0 + (scale - 1.0) * 90.0)),
            ),
            GlassKind::PrimaryPill => Some(
                BoxShadow::new(
                    px(-shift_x * 0.25),
                    px(8.0 + (scale - 1.0) * 35.0),
                    self.theme.dock_shadow_color.alpha(0.28),
                )
                .blur_radius(px(20.0)),
            ),
            GlassKind::Pill => Some(
                BoxShadow::new(
                    px(-shift_x * 0.25),
                    px(4.0 + (scale - 1.0) * 26.0),
                    self.theme.dock_shadow_color.alpha(0.22),
                )
                .blur_radius(px(14.0)),
            ),
        };

        let sigma = self.width.min(self.height);
        let glow_diameter = px(sigma * 2.0);
        let glow_alpha = if dark {
            0.065 * touch_amt
        } else {
            0.10 * touch_amt
        };

        let visual_surface = div()
            .absolute()
            .left(px(shift_x - grow_x))
            .right(px(-shift_x - grow_x))
            .top(px(shift_y - grow_y))
            .bottom(px(-shift_y - grow_y))
            .rounded(self.radius)
            .when_some(drop_shadow, |surface, shadow| surface.shadow(vec![shadow]))
            .when_some(gpu_glass_bg, |surface, bg| {
                surface.child(div().absolute().inset_0().bg(bg))
            })
            .child(
                div()
                    .relative()
                    .size_full()
                    .rounded(self.radius)
                    .overflow_hidden()
                    .when_some(lens_image, |el, lens| {
                        el.child(
                            img(lens)
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        )
                    })
                    .when(self.kind == GlassKind::PrimaryPill, |el| {
                        el.bg(self.theme.primary_button_bg).shadow(vec![
                            BoxShadow::new(
                                Pixels::ZERO,
                                px(1.),
                                white.alpha(if dark { 0.45 } else { 0.2 }),
                            )
                            .inset(),
                        ])
                    })
                    .when(touch_amt > 0.005, |el| {
                        el.child(
                            div()
                                .absolute()
                                .left(relative(snap.touch_uv.0))
                                .top(relative(snap.touch_uv.1))
                                .ml(-glow_diameter * 0.5)
                                .mt(-glow_diameter * 0.5)
                                .size(glow_diameter)
                                .rounded(RADIUS_FULL)
                                .shadow(vec![
                                    BoxShadow::new(
                                        Pixels::ZERO,
                                        Pixels::ZERO,
                                        white.alpha(glow_alpha),
                                    )
                                    .blur_radius(px(sigma * 0.65)),
                                ]),
                        )
                    }),
            );

        // GPUI keeps ancestor IDs in scope while laying out descendant components.
        let mut content = div()
            .id(content_id)
            .relative()
            .size_full()
            .left(px(shift_x * 0.55))
            .top(px(shift_y * 0.55));
        content.style().refine(&self.style);
        content = content.children(self.children);

        button
            .child(visual_surface.when(!standalone, |el| el.opacity(opacity)))
            .child(content.when(!standalone, |el| el.opacity(opacity)))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AppearanceMode, CortlandTheme, GlassKind, LiquidGlass, individual_icon_hover_allowed,
    };
    use gpui_kit::ElementId;

    #[test]
    fn nested_icon_buttons_follow_the_nearest_glass_surface() {
        let theme = CortlandTheme::from_palette(AppearanceMode::Dark, Default::default());
        let toolbar = LiquidGlass::new("toolbar", GlassKind::Pill, theme).content_id();
        let dock = LiquidGlass::new("dock", GlassKind::Dock, theme)
            .with_individual_icon_hover()
            .content_id();
        let wrapper = ElementId::from("wrapper");
        let button = ElementId::from("button");

        assert!(individual_icon_hover_allowed(&[
            wrapper.clone(),
            button.clone()
        ]));
        assert!(!individual_icon_hover_allowed(&[
            toolbar.clone(),
            wrapper.clone(),
            button.clone()
        ]));
        assert!(individual_icon_hover_allowed(&[
            dock.clone(),
            wrapper.clone(),
            button.clone()
        ]));
        assert!(individual_icon_hover_allowed(&[
            toolbar.clone(),
            dock.clone(),
            wrapper.clone(),
            button.clone()
        ]));
        assert!(!individual_icon_hover_allowed(&[
            dock, toolbar, wrapper, button
        ]));
    }
}
