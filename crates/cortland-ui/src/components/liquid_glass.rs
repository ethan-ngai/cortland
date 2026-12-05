//! Faithful Apple Liquid Glass interactive surface for GPUI.
//!
//! Combines the mathematically-derived SDF + Snell refraction + two-sided bevel
//! lens (`liquid_glass_optics`) with Apple's SwiftUI `.glassEffect(.regular.interactive())`
//! motion model:
//! - Fixed outer layout slot so neighboring controls never jitter during animation
//! - Press down scales subtly to `1.04` (`spring(damping = 0.55, stiffness = 900)`)
//! - Press up settles to `1.00` (`spring(damping = 0.72, stiffness = 700)`)
//! - Internal Gaussian touch illumination (`sigma = min(w, h)`, calibrated `+0.06` peak
//!   luminance) tracking the pointer while pressed and freezing while fading out on release
//! - Subtle velocity-driven gel flexibility (`<= 6%` along drag axis, reciprocal across)
//!   during active drag gestures (`spring(damping = 0.60, stiffness = 500)`)
//! - Full Reduce Motion compliance (disables scale/bounce/gel, keeps 50% touch glow)

use crate::{
    artwork::BackdropAsset,
    liquid_glass_optics::{GlassLensParams, cached_glass_lens},
    theme::{AppearanceMode, CortlandTheme, RADIUS_FULL},
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::{Duration, Instant};

// Calibrated to Apple's interactive Liquid Glass spring model:
// response = 2*pi / sqrt(stiffness)
// stiffness 900 -> 209 ms, damping 0.55 (one subtle ~1.3% overshoot on press)
const SCALE_DOWN_SPRING: Spring = Spring::new(Duration::from_millis(209)).with_damping(0.55);
// stiffness 700 -> 237 ms, damping 0.72 (crisp return on release)
const SCALE_UP_SPRING: Spring = Spring::new(Duration::from_millis(237)).with_damping(0.72);
// stiffness 500 -> 281 ms, damping 0.60 (subtle gel flexibility during active drag)
const GEL_SPRING: Spring = Spring::new(Duration::from_millis(281)).with_damping(0.60);
// Illumination channels: fast 90ms press rise, calm 260ms ease-out decay
const TOUCH_IN_SPRING: Spring = Spring::new(Duration::from_millis(90)).with_damping(1.0);
const TOUCH_OUT_SPRING: Spring = Spring::new(Duration::from_millis(260)).with_damping(1.0);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassKind {
    Pill,
    Dock,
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
    last_pos: Option<Point<Pixels>>,
    last_move_at: Option<Instant>,
    /// Pointer velocity in px/sec during active drag for subtle gel flexibility.
    drag_velocity: (f32, f32),
}

impl Default for InteractiveGlassState {
    fn default() -> Self {
        Self {
            bounds: Bounds::default(),
            window_size: size(px(1360.), px(860.)),
            hovered: false,
            pressed: false,
            touch_uv: (0.5, 0.5),
            last_pos: None,
            last_move_at: None,
            drag_velocity: (0.0, 0.0),
        }
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
pub struct LiquidGlass {
    id: SharedString,
    theme: CortlandTheme,
    kind: GlassKind,
    active: bool,
    radius: Pixels,
    width: f32,
    height: f32,
    backdrop: Option<BackdropAsset>,
    backdrop_id: u64,
    style: StyleRefinement,
    children: Vec<AnyElement>,
    on_click: Option<ClickHandler>,
}

impl LiquidGlass {
    pub fn new(id: impl Into<SharedString>, kind: GlassKind, theme: CortlandTheme) -> Self {
        let (width, height) = match kind {
            GlassKind::Dock => (680.0, 56.0),
            GlassKind::PrimaryPill => (124.0, 38.0),
            GlassKind::Pill => (36.0, 36.0),
        };
        Self {
            id: id.into(),
            theme,
            kind,
            active: false,
            radius: RADIUS_FULL,
            width,
            height,
            backdrop: None,
            backdrop_id: 0,
            style: StyleRefinement::default(),
            children: Vec::new(),
            on_click: None,
        }
    }

    pub fn active(mut self, active: bool) -> Self {
        self.active = active;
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

    pub fn backdrop(mut self, backdrop: BackdropAsset, backdrop_id: u64) -> Self {
        self.backdrop = Some(backdrop);
        self.backdrop_id = backdrop_id;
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
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state_key = ElementId::from(SharedString::from(format!("lg-phys-{}", self.id)));
        let state = window.use_keyed_state(state_key, cx, |_, _| InteractiveGlassState::default());
        let snap = *state.read(cx);

        let reduce_motion = self.theme.reduce_motion || cx.reduce_motion();

        // Channel 1: Press scale (Apple: 1.00 -> 1.04 on down with damping 0.55, back with 0.72)
        // Dock scales more subtly (1.015) because large surfaces have smaller angular travel.
        let max_scale_delta = match self.kind {
            GlassKind::Dock => 0.015,
            GlassKind::PrimaryPill => 0.04,
            GlassKind::Pill => 0.045,
        };
        let target_scale = if reduce_motion {
            1.0
        } else if snap.pressed {
            1.0 + max_scale_delta
        } else if snap.hovered {
            1.0 + max_scale_delta * 0.25
        } else {
            1.0
        };
        let scale_policy = if snap.pressed {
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

        // Channel 2: Subtle velocity-coupled gel flexibility during active drag (<= 6%)
        let (target_gel_x, target_gel_y) = if reduce_motion || !snap.pressed {
            (1.0_f32, 1.0_f32)
        } else {
            let vx = snap.drag_velocity.0.abs();
            let vy = snap.drag_velocity.1.abs();
            let speed = vx.hypot(vy);
            if speed > 15.0 {
                let stretch = 1.0 + 0.06 * (speed / 1200.0).min(1.0);
                let recip = 1.0 / stretch;
                let dir_x = vx / speed;
                let dir_y = vy / speed;
                (
                    stretch * dir_x + recip * dir_y,
                    stretch * dir_y + recip * dir_x,
                )
            } else {
                (1.0, 1.0)
            }
        };
        let gel_x = spring(
            ("lg-gel-x", self.id.clone()),
            target_gel_x,
            GEL_SPRING,
            window,
            cx,
        );
        let gel_y = spring(
            ("lg-gel-y", self.id.clone()),
            target_gel_y,
            GEL_SPRING,
            window,
            cx,
        );

        // Channel 3: Internal Gaussian illumination under touch/cursor (uTouchAmt)
        // Device-measured: +0.06 peak luminance on press (0.5x under Reduce Motion).
        let target_touch = if snap.pressed {
            if reduce_motion { 0.5 } else { 1.0 }
        } else if snap.hovered {
            0.35
        } else {
            0.0
        };
        let touch_policy = if snap.pressed {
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

        // Compute normalized window UV rect for real outward Snell refraction sampling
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
        let effective_radius = f32::from(self.radius).min(self.width.min(self.height) * 0.5);
        let lens_image = if self.kind != GlassKind::PrimaryPill {
            Some(cached_glass_lens(
                GlassLensParams {
                    width: self.width.round() as u32,
                    height: self.height.round() as u32,
                    radius: effective_radius,
                    dark,
                    active: self.active,
                    reduce_transparency: self.theme.reduce_transparency,
                    tint: if self.active {
                        self.theme.accent
                    } else {
                        self.theme.glass_dock
                    },
                    uv_rect,
                    backdrop_id: self.backdrop_id,
                },
                self.backdrop.as_ref(),
            ))
        } else {
            None
        };

        // Symmetric expansion around the fixed outer slot so neighbors NEVER shift!
        let sx = (scale * gel_x).clamp(0.95, 1.09);
        let sy = (scale * gel_y).clamp(0.95, 1.09);
        let grow_x = self.width * (sx - 1.0) * 0.5;
        let grow_y = self.height * (sy - 1.0) * 0.5;

        let white = hsla(0., 0., 1., 1.);
        let drop_shadow = match self.kind {
            GlassKind::Dock => BoxShadow::new(
                Pixels::ZERO,
                px(18.0 + (scale - 1.0) * 80.0),
                self.theme.dock_shadow_color.alpha(0.42),
            )
            .blur_radius(px(40.0 + (scale - 1.0) * 120.0)),
            GlassKind::PrimaryPill => BoxShadow::new(
                Pixels::ZERO,
                px(8.0 + (scale - 1.0) * 40.0),
                self.theme.dock_shadow_color.alpha(0.28),
            )
            .blur_radius(px(20.0)),
            GlassKind::Pill => BoxShadow::new(
                Pixels::ZERO,
                px(4.0 + (scale - 1.0) * 30.0),
                self.theme.dock_shadow_color.alpha(0.22),
            )
            .blur_radius(px(14.0)),
        };

        // Capture element bounds & window pointer interaction cleanly
        let tracker = state.clone();
        let tracker_canvas = canvas(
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
                    }
                    bounds
                }
            },
            move |_, _, window, _| {
                let move_st = tracker.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let cur = *move_st.read(cx);
                    let b = cur.bounds;
                    if b.size.width <= px(0.) || b.size.height <= px(0.) {
                        return;
                    }
                    let inside = b.contains(&event.position);
                    if inside || cur.hovered || cur.pressed {
                        let u = ((event.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                        let v = ((event.position.y - b.origin.y) / b.size.height).clamp(0.0, 1.0);
                        let now = Instant::now();
                        let velocity = if cur.pressed && !cx.has_active_drag() {
                            match (cur.last_pos, cur.last_move_at) {
                                (Some(prev), Some(prev_t)) => {
                                    let dt = now.duration_since(prev_t).as_secs_f32().max(0.008);
                                    (
                                        (f32::from(event.position.x - prev.x) / dt)
                                            .clamp(-1600.0, 1600.0),
                                        (f32::from(event.position.y - prev.y) / dt)
                                            .clamp(-1600.0, 1600.0),
                                    )
                                }
                                _ => (0.0, 0.0),
                            }
                        } else {
                            (0.0, 0.0)
                        };

                        move_st.update(cx, |s, cx| {
                            let changed = s.hovered != inside
                                || (s.pressed
                                    && ((s.touch_uv.0 - u).abs() > 0.01
                                        || (s.touch_uv.1 - v).abs() > 0.01))
                                || (!s.pressed && inside && (s.touch_uv.0 - u).abs() > 0.02);
                            s.hovered = inside;
                            if inside || s.pressed {
                                s.touch_uv = (u, v);
                            }
                            s.last_pos = Some(event.position);
                            s.last_move_at = Some(now);
                            s.drag_velocity = velocity;
                            if changed {
                                cx.notify();
                            }
                        });
                    }
                });

                let down_st = tracker.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if !phase.bubble() || event.button != MouseButton::Left {
                        return;
                    }
                    let b = down_st.read(cx).bounds;
                    if b.contains(&event.position) {
                        let u = ((event.position.x - b.origin.x) / b.size.width).clamp(0.0, 1.0);
                        let v = ((event.position.y - b.origin.y) / b.size.height).clamp(0.0, 1.0);
                        down_st.update(cx, |s, cx| {
                            s.pressed = true;
                            s.touch_uv = (u, v);
                            s.last_pos = Some(event.position);
                            s.last_move_at = Some(Instant::now());
                            s.drag_velocity = (0.0, 0.0);
                            cx.notify();
                        });
                    }
                });

                let up_st = tracker;
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if !phase.bubble() || event.button != MouseButton::Left {
                        return;
                    }
                    if up_st.read(cx).pressed {
                        up_st.update(cx, |s, cx| {
                            // Freeze touch_uv at last position while illumination fades out
                            s.pressed = false;
                            s.drag_velocity = (0.0, 0.0);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        // Calibrated Gaussian internal glow: sigma = min(w, h), +0.06 peak luminance
        let sigma = self.width.min(self.height);
        let glow_diameter = px(sigma * 2.0);
        let glow_alpha = if dark {
            0.065 * touch_amt
        } else {
            0.10 * touch_amt
        };

        // Visual glass surface expands symmetrically via negative inset inside fixed layout slot
        let visual_surface = div()
            .absolute()
            .left(px(-grow_x))
            .right(px(-grow_x))
            .top(px(-grow_y))
            .bottom(px(-grow_y))
            .rounded(self.radius)
            .overflow_hidden()
            .shadow(vec![drop_shadow.clone()])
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
                    drop_shadow,
                    BoxShadow::new(Pixels::ZERO, px(1.), white.alpha(if dark { 0.45 } else { 0.2 }))
                        .inset(),
                ])
            })
            // Calibrated internal illumination under pointer/touch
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
                            BoxShadow::new(Pixels::ZERO, Pixels::ZERO, white.alpha(glow_alpha))
                                .blur_radius(px(sigma * 0.65)),
                        ]),
                )
            });

        // Content container inside the fixed outer slot
        let mut content = div().relative().size_full();
        content.style().refine(&self.style);
        content = content.children(self.children);

        // Fixed-size layout slot guarantees zero sibling layout reflow during scale/gel motion
        div()
            .id(self.id)
            .relative()
            .flex_none()
            .w(px(self.width))
            .h(px(self.height))
            .when_some(self.on_click, |el, handler| {
                el.cursor_pointer().on_click(handler)
            })
            .child(tracker_canvas)
            .child(visual_surface)
            .child(content)
    }
}
