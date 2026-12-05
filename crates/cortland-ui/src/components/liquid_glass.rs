use crate::theme::{CortlandTheme, HAIRLINE, RADIUS_FULL};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

/// Elastic spring for cursor-pull & gel snap-back (juicy Apple Liquid Glass overshoot).
const PULL_SPRING: Spring = Spring::new(Duration::from_millis(330)).with_damping(0.52);
/// Responsive spring for hover luminosity & caustic light tracking.
const LIGHT_SPRING: Spring = Spring::new(Duration::from_millis(185)).with_damping(0.84);
/// Tactile spring for press compression & lens swell.
const PRESS_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.56);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlassKind {
    Pill,
    Dock,
    PrimaryPill,
}

#[derive(Default, Clone, Copy)]
struct GlassPhysics {
    bounds: Bounds<Pixels>,
    hovered: bool,
    pressed: bool,
    press_origin: Option<Point<Pixels>>,
    cursor_norm: (f32, f32),
    drag_delta: (f32, f32),
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Interactive Liquid Glass surface with:
/// - 120 FPS damped spring press/hover feedback
/// - Rubber-band elastic cursor pull & volume-preserving gel squash-and-stretch
/// - Cursor-tracking Fresnel specular caustic + counter-refracted chromatic rim dispersion
#[derive(IntoElement)]
pub struct LiquidGlass {
    id: SharedString,
    theme: CortlandTheme,
    kind: GlassKind,
    active: bool,
    radius: Pixels,
    pull_limit: f32,
    base_width: Option<f32>,
    base_height: Option<f32>,
    style: StyleRefinement,
    children: Vec<AnyElement>,
    on_click: Option<ClickHandler>,
}

impl LiquidGlass {
    pub fn new(id: impl Into<SharedString>, kind: GlassKind, theme: CortlandTheme) -> Self {
        let pull_limit = match kind {
            GlassKind::Dock => 12.0,
            GlassKind::PrimaryPill => 6.5,
            GlassKind::Pill => 5.5,
        };
        Self {
            id: id.into(),
            theme,
            kind,
            active: false,
            radius: RADIUS_FULL,
            pull_limit,
            base_width: None,
            base_height: None,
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
        self.base_width = Some(width);
        self.base_height = Some(height);
        self
    }

    pub fn glass_circle(self, diameter: f32) -> Self {
        self.glass_size(diameter, diameter)
    }

    pub fn pull_limit(mut self, px_limit: f32) -> Self {
        self.pull_limit = px_limit;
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
        let state_key = ElementId::from(SharedString::from(format!("lg-state-{}", self.id)));
        let physics = window.use_keyed_state(state_key, cx, |_, _| GlassPhysics::default());
        let snap = *physics.read(cx);

        // Magnetic lean on hover + elastic rubber-band gel pull while holding & pulling
        let (target_pull_x, target_pull_y) = if snap.pressed {
            (
                rubber_band(snap.drag_delta.0, self.pull_limit),
                rubber_band(snap.drag_delta.1, self.pull_limit * 0.65),
            )
        } else if snap.hovered {
            (
                snap.cursor_norm.0 * (self.pull_limit * 0.25),
                snap.cursor_norm.1 * (self.pull_limit * 0.18),
            )
        } else {
            (0.0, 0.0)
        };

        let target_hover = if snap.hovered || snap.pressed {
            1.0_f32
        } else {
            0.0
        };
        let target_press = if snap.pressed { 1.0_f32 } else { 0.0 };
        let target_light_x = if snap.hovered || snap.pressed {
            snap.cursor_norm.0
        } else {
            0.0
        };
        let target_light_y = if snap.hovered || snap.pressed {
            snap.cursor_norm.1
        } else {
            -0.38
        };

        let hover_t = spring(
            ("lg-hover", self.id.clone()),
            target_hover,
            LIGHT_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.25);
        let press_t = spring(
            ("lg-press", self.id.clone()),
            target_press,
            PRESS_SPRING,
            window,
            cx,
        );
        let pull_x = spring(
            ("lg-px", self.id.clone()),
            target_pull_x,
            PULL_SPRING,
            window,
            cx,
        );
        let pull_y = spring(
            ("lg-py", self.id.clone()),
            target_pull_y,
            PULL_SPRING,
            window,
            cx,
        );
        let light_x = spring(
            ("lg-lx", self.id.clone()),
            target_light_x,
            LIGHT_SPRING,
            window,
            cx,
        )
        .clamp(-1.0, 1.0);
        let light_y = spring(
            ("lg-ly", self.id.clone()),
            target_light_y,
            LIGHT_SPRING,
            window,
            cx,
        )
        .clamp(-1.0, 1.0);

        // Volume-preserving liquid gel deformation:
        // Pulling horizontally stretches width & slims height; pressing gently swells/compresses.
        let pull_mag_x = (pull_x.abs() / self.pull_limit.max(1.0)).clamp(0.0, 1.35);
        let pull_mag_y = (pull_y.abs() / self.pull_limit.max(1.0)).clamp(0.0, 1.35);
        let deform_scale = match self.kind {
            GlassKind::Dock => 8.0,
            GlassKind::PrimaryPill => 4.2,
            GlassKind::Pill => 3.2,
        };
        let press_compress = press_t
            * match self.kind {
                GlassKind::Dock => 1.8,
                GlassKind::PrimaryPill => 2.2,
                GlassKind::Pill => 1.8,
            };
        let delta_w =
            pull_mag_x * deform_scale - pull_mag_y * (deform_scale * 0.42) - press_compress
                + hover_t * 0.9;
        let delta_h = pull_mag_y * (deform_scale * 0.85)
            - pull_mag_x * (deform_scale * 0.35)
            - press_compress
            + hover_t * 0.6;

        let theme = self.theme;
        let dark = theme.mode == crate::theme::AppearanceMode::Dark;
        let white = hsla(0., 0., 1., 1.);
        let caustic_pct_x = (light_x * 0.44 + 0.50).clamp(0.06, 0.94);
        let counter_pct_x = (-light_x * 0.40 + 0.50).clamp(0.06, 0.94);
        let caustic_pct_y = (light_y * 0.36 + 0.32).clamp(0.0, 0.86);

        let (base_bg, base_border, base_specular) = match self.kind {
            GlassKind::Dock => (
                theme.glass_dock,
                theme.glass_dock_border,
                theme.glass_dock_specular,
            ),
            GlassKind::PrimaryPill => (
                theme.primary_button_bg,
                white.alpha(if dark { 0.45 } else { 0.14 }),
                white.alpha(if dark { 0.62 } else { 0.34 }),
            ),
            GlassKind::Pill => {
                if self.active {
                    (
                        theme.accent_soft,
                        theme.accent.alpha(0.48),
                        theme.glass_specular,
                    )
                } else {
                    (theme.glass_pill, theme.glass_border, theme.glass_specular)
                }
            }
        };

        let sheen_boost =
            (hover_t * 0.58 + press_t.max(0.0) * 0.46 + (pull_mag_x + pull_mag_y) * 0.35)
                .clamp(0.0, 1.45);
        let rim_color = base_specular
            .alpha((base_specular.a + sheen_boost * if dark { 0.28 } else { 0.18 }).min(0.96));
        let bg_color = if self.kind == GlassKind::PrimaryPill {
            base_bg.alpha((base_bg.a - press_t.max(0.0) * 0.06).clamp(0.84, 1.0))
        } else {
            base_bg
                .alpha(1.0)
                .blend(white.alpha(sheen_boost * if dark { 0.085 } else { 0.14 }))
                .alpha((base_bg.a + sheen_boost * 0.06).min(0.96))
        };

        // Prismatic chromatic edge refraction (Apple Liquid Glass signature)
        let chroma_alpha = (0.08 + sheen_boost * 0.19 + (pull_mag_x + pull_mag_y) * 0.16).min(0.42);
        let cyan_prism = hsla(
            200. / 360.,
            0.90,
            if dark { 0.80 } else { 0.56 },
            chroma_alpha,
        );
        let warm_prism = hsla(
            344. / 360.,
            0.86,
            if dark { 0.80 } else { 0.58 },
            chroma_alpha * 0.90,
        );

        let shadow_dx = px(-pull_x * 0.40);
        let shadow_dy = px(match self.kind {
            GlassKind::Dock => 20.0 + pull_y * 0.40 - press_t * 3.5,
            GlassKind::PrimaryPill => 8.0 + pull_y * 0.28 - press_t * 2.2,
            GlassKind::Pill => 5.0 + pull_y * 0.28 - press_t * 1.6,
        });
        let shadow_blur = px(match self.kind {
            GlassKind::Dock => 48.0 + hover_t * 9.0 - press_t * 6.0,
            GlassKind::PrimaryPill => 22.0 + hover_t * 6.0,
            GlassKind::Pill => 16.0 + hover_t * 5.0,
        });
        let drop_shadow = BoxShadow::new(
            shadow_dx,
            shadow_dy,
            theme.dock_shadow_color.alpha(match self.kind {
                GlassKind::Dock => 0.54,
                GlassKind::PrimaryPill => 0.34,
                GlassKind::Pill => 0.26,
            }),
        )
        .blur_radius(shadow_blur);

        let tracker_state = physics.clone();
        let tracker_canvas = canvas(
            {
                let state = tracker_state.clone();
                move |bounds, _, cx| {
                    if state.read(cx).bounds != bounds {
                        state.update(cx, |s, _| s.bounds = bounds);
                    }
                    bounds
                }
            },
            move |_, _, window, _| {
                let move_state = tracker_state.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    let current = *move_state.read(cx);
                    let b = current.bounds;
                    if b.size.width <= px(0.) || b.size.height <= px(0.) {
                        return;
                    }
                    let inside = b.contains(&event.position);
                    if inside || current.hovered || current.pressed {
                        let nx = (((event.position.x - b.origin.x) / b.size.width) * 2.0 - 1.0)
                            .clamp(-1.0, 1.0);
                        let ny = (((event.position.y - b.origin.y) / b.size.height) * 2.0 - 1.0)
                            .clamp(-1.0, 1.0);
                        // Don't tug the whole dock if a child slider is actively being dragged
                        let drag_delta = if current.pressed && !cx.has_active_drag() {
                            current.press_origin.map_or((0.0, 0.0), |origin| {
                                (
                                    f32::from(event.position.x - origin.x),
                                    f32::from(event.position.y - origin.y),
                                )
                            })
                        } else {
                            (0.0, 0.0)
                        };
                        move_state.update(cx, |s, cx| {
                            let changed = s.hovered != inside
                                || (s.cursor_norm.0 - nx).abs() > 0.008
                                || (s.cursor_norm.1 - ny).abs() > 0.008
                                || (s.drag_delta.0 - drag_delta.0).abs() > 0.4
                                || (s.drag_delta.1 - drag_delta.1).abs() > 0.4;
                            if changed {
                                s.hovered = inside;
                                s.cursor_norm = (nx, ny);
                                s.drag_delta = drag_delta;
                                cx.notify();
                            }
                        });
                    }
                });

                let down_state = tracker_state.clone();
                window.on_mouse_event(move |event: &MouseDownEvent, phase, _, cx| {
                    if !phase.bubble() || event.button != MouseButton::Left {
                        return;
                    }
                    let b = down_state.read(cx).bounds;
                    if b.contains(&event.position) {
                        down_state.update(cx, |s, cx| {
                            s.pressed = true;
                            s.press_origin = Some(event.position);
                            s.drag_delta = (0.0, 0.0);
                            cx.notify();
                        });
                    }
                });

                let up_state = tracker_state;
                window.on_mouse_event(move |event: &MouseUpEvent, phase, _, cx| {
                    if !phase.bubble() || event.button != MouseButton::Left {
                        return;
                    }
                    if up_state.read(cx).pressed {
                        up_state.update(cx, |s, cx| {
                            s.pressed = false;
                            s.press_origin = None;
                            s.drag_delta = (0.0, 0.0);
                            cx.notify();
                        });
                    }
                });
            },
        )
        .absolute()
        .inset_0();

        let mut outer = div()
            .id(self.id)
            .relative()
            .overflow_hidden()
            .rounded(self.radius)
            .bg(bg_color)
            .border_1()
            .border_color(base_border)
            .left(px(pull_x))
            .top(px(pull_y))
            .shadow(vec![
                drop_shadow,
                BoxShadow::new(Pixels::ZERO, HAIRLINE, rim_color).inset(),
                BoxShadow::new(
                    Pixels::ZERO,
                    px(-1.),
                    white.alpha(if dark {
                        0.08 + sheen_boost * 0.06
                    } else {
                        0.38
                    }),
                )
                .inset(),
            ])
            .when_some(self.on_click, |el, handler| {
                el.cursor_pointer().on_click(handler)
            });

        // Apply caller styles first, then apply real elastic width/height deformation
        outer.style().refine(&self.style);
        if let Some(w) = self.base_width {
            outer = outer.w(px((w + delta_w).max(16.0)));
        }
        if let Some(h) = self.base_height {
            outer = outer.h(px((h + delta_h).max(16.0)));
        }

        // Optical Liquid Glass light-bending overlays
        let dome_sheen = div()
            .absolute()
            .inset_0()
            .bg(linear_gradient(
                180.,
                linear_color_stop(
                    white.alpha(if self.kind == GlassKind::PrimaryPill {
                        0.18
                    } else if dark {
                        0.10 + sheen_boost * 0.06
                    } else {
                        0.48
                    }),
                    0.,
                ),
                linear_color_stop(white.alpha(0.), 0.52),
            ))
            .rounded(self.radius);

        let caustic_size = match self.kind {
            GlassKind::Dock => px(190.),
            GlassKind::PrimaryPill => px(92.),
            GlassKind::Pill => px(66.),
        };
        let caustic_alpha = if self.kind == GlassKind::PrimaryPill {
            0.14 + sheen_boost * 0.16
        } else if dark {
            0.06 + sheen_boost * 0.18
        } else {
            0.24 + sheen_boost * 0.24
        };
        let caustic_lens = div()
            .absolute()
            .left(relative(caustic_pct_x))
            .top(relative(caustic_pct_y))
            .ml(-caustic_size * 0.5)
            .mt(-caustic_size * 0.5)
            .size(caustic_size)
            .rounded(RADIUS_FULL)
            .shadow(vec![
                BoxShadow::new(Pixels::ZERO, Pixels::ZERO, white.alpha(caustic_alpha))
                    .blur_radius(caustic_size * 0.42),
            ]);

        // Top-lip refracted specular + cool cyan chromatic dispersion following cursor
        let top_refraction = div()
            .absolute()
            .top_0()
            .left(relative((caustic_pct_x - 0.18).clamp(0.0, 0.64)))
            .w(relative(0.36))
            .h(px(1.5))
            .rounded(RADIUS_FULL)
            .bg(linear_gradient(
                90.,
                linear_color_stop(cyan_prism.alpha(0.), 0.),
                linear_color_stop(white.alpha((0.28 + sheen_boost * 0.46).min(0.92)), 0.5),
            ))
            .shadow(vec![
                BoxShadow::new(px(4.), px(1.), cyan_prism).blur_radius(px(5.)),
            ]);

        // Bottom-lip counter-refracted warm dispersion glint (convex glass lens optics)
        let bottom_refraction = div()
            .absolute()
            .bottom_0()
            .left(relative((counter_pct_x - 0.16).clamp(0.0, 0.68)))
            .w(relative(0.32))
            .h(px(1.5))
            .rounded(RADIUS_FULL)
            .bg(linear_gradient(
                90.,
                linear_color_stop(warm_prism.alpha(0.), 0.),
                linear_color_stop(warm_prism, 0.55),
            ))
            .shadow(vec![
                BoxShadow::new(px(-3.), px(-1.), warm_prism).blur_radius(px(5.)),
            ]);

        outer
            .child(tracker_canvas)
            .child(dome_sheen)
            .child(caustic_lens)
            .child(top_refraction)
            .child(bottom_refraction)
            .children(self.children)
    }
}

fn rubber_band(delta: f32, limit: f32) -> f32 {
    if limit <= 0.0 {
        return 0.0;
    }
    let sign = delta.signum();
    let mag = delta.abs();
    sign * limit * (1.0 - 1.0 / (1.0 + mag / (limit * 2.2)))
}
