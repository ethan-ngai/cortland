use crate::{
    artwork::CoverImage,
    assets::CortlandIcon,
    components::{
        liquid_glass::LiquidGlass,
        playback_glyph::{PlaybackGlyph, PlaybackIndicator},
        scroll_edge_blur::ScrollEdgeSurface,
        tooltip::{TooltipHint, hover_with_tooltip},
    },
    theme::{CortlandTheme, RADIUS_FULL, SONG_ARTWORK_WAVEFORM_SHADOW},
};
use gpui_kit::{
    base::{
        Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack, Spring,
        slider::{SliderEvent, SliderState, SliderValue},
        spring,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

const BUTTON_SPRING: Spring = Spring::new(Duration::from_millis(190)).with_damping(0.58);
const POP_SPRING: Spring = Spring::new(Duration::from_millis(260)).with_damping(0.46);
const ICON_SWAP_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(1.0);
const SLIDER_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.95);
const SLIDER_VALUE_SPRING: Spring = Spring::new(Duration::from_millis(135)).with_damping(0.96);
const SLIDER_WHEEL_TRAVEL: f32 = 240.0;
const SLIDER_PRECISE_TRAVEL: f32 = 300.0;
const SLIDER_MOMENTUM_GAIN: f32 = 0.25;
const SLIDER_MOMENTUM_GAP: Duration = Duration::from_millis(150);
const SHEET_OPEN_SPRING: Spring = Spring::new(Duration::from_millis(270)).with_damping(0.84);
const SHEET_CLOSE_SPRING: Spring = Spring::new(Duration::from_millis(100));

pub fn icon(glyph: CortlandIcon, size: Pixels, color: Hsla) -> Svg {
    svg().path(glyph.path()).size(size).text_color(color)
}

/// Draw a rounded strike progressively across a glyph, reversing in place.
pub fn slashed_icon(glyph: CortlandIcon, size: Pixels, color: Hsla, slash: f32) -> Div {
    div()
        .relative()
        .size(size)
        .child(icon(glyph, size, color))
        .when(slash > 0.001, |glyph| {
            glyph.child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, _| {
                        let side = bounds.size.width;
                        let start = bounds.origin + point(side * 0.22, side * 0.18);
                        let end = start + point(side * 0.56, side * 0.64) * slash;
                        let width = side * 0.083;
                        let mut mark = PathBuilder::stroke(width).with_style(PathStyle::Stroke(
                            StrokeOptions {
                                line_width: f32::from(width),
                                line_cap: LineCap::Round,
                                ..StrokeOptions::default()
                            },
                        ));
                        mark.move_to(start);
                        mark.line_to(end);
                        if let Ok(mark) = mark.build() {
                            window.paint_path(mark, color);
                        }
                    },
                )
                .absolute()
                .inset_0(),
            )
        })
}

pub fn icon_wh(glyph: CortlandIcon, width: Pixels, height: Pixels, color: Hsla) -> Svg {
    svg()
        .path(glyph.path())
        .w(width)
        .h(height)
        .text_color(color)
}

pub(crate) fn sheet_progress(
    id: &'static str,
    open: bool,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let (target, motion) = if open {
        (1.0_f32, SHEET_OPEN_SPRING)
    } else {
        (0.0, SHEET_CLOSE_SPRING)
    };
    spring(
        id,
        target,
        motion.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0)
}

pub(crate) fn opaque_sheet(
    theme: CortlandTheme,
    artwork_tones: [Hsla; 2],
) -> (Div, ScrollEdgeSurface) {
    let stops @ [top, bottom] = theme.sheet_stops(artwork_tones);
    let bounds = std::rc::Rc::new(std::cell::Cell::new(Bounds::default()));
    let surface = ScrollEdgeSurface::Sheet {
        stops,
        bounds: bounds.clone(),
    };
    let sheet = div()
        .max_w_full()
        .rounded(rems(1.5))
        // Opaque gradient stops keep the sheet in the ordered paint pass above artwork.
        .bg(linear_gradient(
            180.,
            linear_color_stop(top, 0.),
            linear_color_stop(bottom, 1.),
        ))
        .border_1()
        .border_color(theme.glass_dock_border)
        .shadow(vec![
            BoxShadow::new(Pixels::ZERO, px(24.), theme.dock_shadow_color)
                .blur_radius(px(58.)),
        ])
        .child(
            canvas(move |sheet_bounds, _, _| bounds.set(sheet_bounds), |_, (), _, _| {})
                .absolute().inset_0(),
        );
    (sheet, surface)
}

pub fn format_duration(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins}:{rem:02}")
}

pub(crate) fn drag_grip(theme: CortlandTheme) -> Div {
    div()
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h_full()
        .w(rems(1.25))
        .text_color(theme.text_secondary)
        .child("≡")
}

#[derive(Default, Clone, Copy)]
struct PressState {
    hovered: bool,
    pressed: bool,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Spring-animated icon button with tactile press compress + bouncy overshoot release.
type IconRenderer = Box<dyn FnOnce(Pixels, bool, &mut Window, &mut App) -> Div>;

pub enum SpringButtonGlyph {
    Icon(CortlandIcon),
    Custom(IconRenderer),
}

impl From<CortlandIcon> for SpringButtonGlyph {
    fn from(icon: CortlandIcon) -> Self {
        Self::Icon(icon)
    }
}

#[derive(IntoElement)]
pub struct SpringIconButton {
    id: SharedString,
    glyph: SpringButtonGlyph,
    accessibility_label: Option<SharedString>,
    tooltip_style: Option<CortlandTheme>,
    disabled: bool,
    active_glyph: Option<(CortlandIcon, Hsla)>,
    width: f32,
    size: f32,
    icon_size: f32,
    active: bool,
    fg: Hsla,
    active_bg: Hsla,
    hover_bg: Hsla,
    pop_key: bool,
    slide_distance: Pixels,
    slide_steps: u32,
    on_click: ClickHandler,
}

impl SpringIconButton {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<SharedString>,
        glyph: impl Into<SpringButtonGlyph>,
        size: f32,
        icon_size: f32,
        active: bool,
        fg: Hsla,
        active_bg: Hsla,
        hover_bg: Hsla,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            glyph: glyph.into(),
            accessibility_label: None,
            tooltip_style: None,
            disabled: false,
            active_glyph: None,
            width: size,
            size,
            icon_size,
            active,
            fg,
            active_bg,
            hover_bg,
            pop_key: active,
            slide_distance: Pixels::ZERO,
            slide_steps: 0,
            on_click: Box::new(on_click),
        }
    }

    pub fn slide_on_step(mut self, distance: Pixels, steps: u32) -> Self {
        self.slide_distance = distance;
        self.slide_steps = steps;
        self
    }

    pub fn width(mut self, width: f32) -> Self {
        self.width = width;
        self
    }

    pub fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }

    pub fn tooltip(mut self, label: impl Into<SharedString>, theme: CortlandTheme) -> Self {
        self.accessibility_label = Some(label.into());
        self.tooltip_style = Some(theme);
        self
    }

    pub fn disabled(mut self, disabled: bool) -> Self {
        self.disabled = disabled;
        self
    }

    pub fn active_glyph(mut self, glyph: CortlandIcon, color: Hsla) -> Self {
        self.active_glyph = Some((glyph, color));
        self
    }
}

impl RenderOnce for SpringIconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let press_state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("spring-btn-{}", self.id))),
            cx,
            |_, _| PressState::default(),
        );
        let snap = *press_state.read(cx);
        let directional = self.slide_distance != Pixels::ZERO;
        let swap_t = if directional {
            // Each whole step replaces the outgoing copy. Rapid steps extend the same spring.
            let target = self.slide_steps as f32;
            spring(
                ("sb-swap", self.id.clone()),
                target,
                ICON_SWAP_SPRING.with_travel(window.is_visible()),
                window,
                cx,
            )
            .min(target)
            .fract()
        } else {
            0.0
        };

        let press_t = spring(
            ("sb-press", self.id.clone()),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            BUTTON_SPRING,
            window,
            cx,
        );
        let hover_bg =
            LiquidGlass::allows_individual_icon_hover(window, &self.id).then_some(self.hover_bg);
        let hover_t = hover_bg.map_or(0.0, |_| {
            spring(
                ("sb-hover", self.id.clone()),
                f32::from(snap.hovered && !self.disabled),
                Spring::new(Duration::from_millis(160)).with_damping(0.88),
                window,
                cx,
            )
            .clamp(0.0, 1.0)
        });
        let pop_t = spring(
            ("sb-pop", self.id.clone()),
            if self.pop_key { 1.0_f32 } else { 0.0 },
            POP_SPRING,
            window,
            cx,
        );

        let animated_icon = (self.icon_size
            * (1.0 + hover_t * 0.06 - press_t * 0.16 + (pop_t - 0.5).abs().mul_add(-0.08, 0.06)))
        .clamp(self.icon_size * 0.72, self.icon_size * 1.24);
        let bg = if self.active {
            Some(self.active_bg)
        } else {
            hover_bg.map(|color| color.alpha(color.a * hover_t))
        };

        let tooltip = self
            .tooltip_style
            .filter(|_| !self.disabled)
            .and_then(|theme| {
                self.accessibility_label
                    .clone()
                    .map(|label| TooltipHint::new(label, theme))
            });
        let hover_state = press_state.clone();
        let down_state = press_state.clone();
        let up_state = press_state.clone();
        let up_out_state = press_state;
        div()
            .id(self.id)
            .relative()
            .w(px(self.width))
            .h(px(self.size))
            .flex_none()
            .rounded(RADIUS_FULL)
            .when_some(bg, |element, bg| element.bg(bg))
            .flex()
            .items_center()
            .justify_center()
            .role(Role::Button)
            .when_some(self.accessibility_label, |element, label| {
                element.aria_label(label)
            })
            .when(!self.disabled, |element| {
                element
                    .cursor_pointer()
                    .focusable()
                    .tab_stop(true)
                    .focus_visible(|style| style.opacity(0.72))
            })
            .when(directional, |el| el.overflow_hidden())
            .map(|button| {
                hover_with_tooltip(button, tooltip, snap.hovered, move |entered, _, cx| {
                    hover_state.update(cx, |s, cx| {
                        if s.hovered != *entered {
                            s.hovered = *entered;
                            cx.notify();
                        }
                    });
                })
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down_state.update(cx, |s, cx| {
                    s.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_click(move |event, window, cx| {
                if self.disabled {
                    return;
                }
                (self.on_click)(event, window, cx);
            })
            .map(|button| match self.glyph {
                SpringButtonGlyph::Custom(render) => button.child(render(
                    px(animated_icon),
                    snap.hovered && !self.disabled,
                    window,
                    cx,
                )),
                SpringButtonGlyph::Icon(asset) => {
                    let active_t = self.active_glyph.map_or(0.0, |_| pop_t.clamp(0.0, 1.0));
                    let glyph = |offset: f32, opacity: f32| {
                        icon(asset, px(animated_icon), self.fg).with_transformation(
                            Transformation::translate(point(
                                self.slide_distance * offset,
                                Pixels::ZERO,
                            ))
                            .with_alpha(opacity),
                        )
                    };
                    let overlay = if swap_t > 0.0 {
                        Some(glyph(swap_t - 1.0, swap_t))
                    } else {
                        self.active_glyph
                            .filter(|_| active_t > 0.0)
                            .map(|(glyph, color)| {
                                icon(glyph, px(animated_icon), color.opacity(active_t))
                            })
                    };

                    button
                        .child(glyph(swap_t, (1.0 - swap_t) * (1.0 - active_t)))
                        .when_some(overlay, |button, overlay| {
                            button.child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(overlay),
                            )
                        })
                }
            })
    }
}

/// Dedicated Play/Pause button with spring press compress, bouncy release, and
/// smooth crossfade + elastic scale morph whenever playback toggles.
#[derive(IntoElement)]
pub struct PlayPauseButton {
    id: SharedString,
    is_playing: bool,
    size: f32,
    icon_size: f32,
    fg: Hsla,
    hover_bg: Hsla,
    on_click: ClickHandler,
}

impl PlayPauseButton {
    pub fn new(
        id: impl Into<SharedString>,
        is_playing: bool,
        size: f32,
        icon_size: f32,
        fg: Hsla,
        hover_bg: Hsla,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            is_playing,
            size,
            icon_size,
            fg,
            hover_bg,
            on_click: Box::new(on_click),
        }
    }
}

impl RenderOnce for PlayPauseButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let press_state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("pp-btn-{}", self.id))),
            cx,
            |_, _| PressState::default(),
        );
        let snap = *press_state.read(cx);

        let press_t = spring(
            ("pp-press", self.id.clone()),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            BUTTON_SPRING,
            window,
            cx,
        );
        let hover_t = spring(
            ("pp-hover", self.id.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            Spring::new(Duration::from_millis(160)).with_damping(0.88),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let indicator = PlaybackIndicator {
            id: self.id.clone(),
            glyph: if self.is_playing {
                PlaybackGlyph::Pause
            } else {
                PlaybackGlyph::Play
            },
            size: px(self.icon_size * (1.0 + hover_t * 0.06 - press_t * 0.16).clamp(0.76, 1.12)),
            color: self.fg,
            reduce_motion: cx.reduce_motion(),
            waveform_gradient: None,
            waveform_on_artwork: false,
        };

        let hover_state = press_state.clone();
        let down_state = press_state.clone();
        let up_state = press_state.clone();
        let up_out_state = press_state;

        div()
            .id(self.id)
            .relative()
            .size(px(self.size))
            .flex_none()
            .rounded(RADIUS_FULL)
            .bg(self.hover_bg.alpha(self.hover_bg.a * hover_t))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(if self.is_playing {
                crate::labels::PAUSE.text()
            } else {
                crate::labels::PLAY.text()
            })
            .focusable()
            .tab_stop(true)
            .focus_visible(|style| style.opacity(0.72))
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
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_click(self.on_click)
            .child(indicator)
    }
}

/// Dedicated Volume button with spring press compress, bouncy release, and
/// smooth crossfade + elastic scale morph whenever volume crosses Mute / Low / High.
#[derive(IntoElement)]
pub struct VolumeIconButton {
    id: SharedString,
    volume: u8,
    size: f32,
    icon_size: f32,
    fg: Hsla,
    hover_bg: Hsla,
    on_click: ClickHandler,
}

impl VolumeIconButton {
    pub fn new(
        id: impl Into<SharedString>,
        volume: u8,
        size: f32,
        icon_size: f32,
        fg: Hsla,
        hover_bg: Hsla,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            volume,
            size,
            icon_size,
            fg,
            hover_bg,
            on_click: Box::new(on_click),
        }
    }
}

impl RenderOnce for VolumeIconButton {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let press_state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("vol-btn-{}", self.id))),
            cx,
            |_, _| PressState::default(),
        );
        let snap = *press_state.read(cx);

        let press_t = spring(
            ("vol-press", self.id.clone()),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            BUTTON_SPRING,
            window,
            cx,
        );
        let hover_t = spring(
            ("vol-hover", self.id.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            Spring::new(Duration::from_millis(160)).with_damping(0.88),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let show_mute = self.volume == 0;
        let show_wave1 = self.volume > 0;
        let show_wave2 = self.volume >= 50;

        let wave_spring = Spring::new(Duration::from_millis(190)).with_damping(0.86);
        let mute_t = spring(
            ("vol-mute", self.id.clone()),
            if show_mute { 1.0_f32 } else { 0.0 },
            wave_spring,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let wave1_t = spring(
            ("vol-wave1", self.id.clone()),
            if show_wave1 { 1.0_f32 } else { 0.0 },
            wave_spring,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let wave2_t = spring(
            ("vol-wave2", self.id.clone()),
            if show_wave2 { 1.0_f32 } else { 0.0 },
            wave_spring,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let interaction_scale = (1.0 + hover_t * 0.06 - press_t * 0.16).clamp(0.76, 1.12);
        let base_sz = (self.icon_size * interaction_scale).clamp(6.0, self.icon_size * 1.24);

        let hover_state = press_state.clone();
        let down_state = press_state.clone();
        let up_state = press_state.clone();
        let up_out_state = press_state;

        // Static speaker cone stays rock-steady; only the right-side waves or
        // mute X smoothly animate in and out without popping the whole icon.
        let mut root = div()
            .id(self.id)
            .relative()
            .size(px(self.size))
            .flex_none()
            .rounded(RADIUS_FULL)
            .bg(self.hover_bg.alpha(self.hover_bg.a * hover_t))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .role(Role::Button)
            .aria_label(if show_mute {
                crate::labels::UNMUTE.text()
            } else {
                crate::labels::MUTE.text()
            })
            .focusable()
            .tab_stop(true)
            .focus_visible(|style| style.opacity(0.72))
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
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_click(self.on_click)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(CortlandIcon::VolumeSpeaker, px(base_sz), self.fg)),
            );

        let right_layers = [
            (CortlandIcon::VolumeWave1, wave1_t, 1.4_f32),
            (CortlandIcon::VolumeWave2, wave2_t, 2.0_f32),
            (CortlandIcon::VolumeX, mute_t, 0.8_f32),
        ];
        for (glyph, t, slide_px) in right_layers {
            if t > 0.01 {
                let offset_x = (t - 1.0) * slide_px;
                root = root.child(
                    div()
                        .absolute()
                        .inset_0()
                        .ml(px(offset_x))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(t)
                        .child(icon(glyph, px(base_sz), self.fg)),
                );
            }
        }

        root
    }
}

/// Six independently animated, centered bars tinted by the album artwork.
#[derive(IntoElement)]
pub struct AnimatedWaveform {
    id: SharedString,
    appearance: WaveformAppearance,
}

#[derive(Clone, Copy, PartialEq)]
struct WaveformAppearance {
    playing: bool,
    reduce_motion: bool,
    bar_gradients: [(Hsla, Hsla); 6],
    on_artwork: bool,
}

impl AnimatedWaveform {
    pub fn new(
        id: impl Into<SharedString>,
        playing: bool,
        reduce_motion: bool,
        bar_gradients: [(Hsla, Hsla); 6],
    ) -> Self {
        Self {
            id: id.into(),
            appearance: WaveformAppearance {
                playing,
                reduce_motion,
                bar_gradients,
                on_artwork: false,
            },
        }
    }

    pub(crate) fn on_artwork(mut self, on_artwork: bool) -> Self {
        self.appearance.on_artwork = on_artwork;
        self
    }
}

impl RenderOnce for AnimatedWaveform {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state =
            window.use_keyed_state((ElementId::from(self.id), "waveform-view"), cx, |_, cx| {
                // Observing the view as keyed state would forward its frame notifications to the root.
                let appearance = Rc::new(Cell::new(self.appearance));
                let view = cx.new(|_| WaveformView {
                    epoch: Instant::now(),
                    appearance: appearance.clone(),
                });
                (appearance, view)
            });
        let (appearance, view) = state.read(cx).clone();
        if appearance.replace(self.appearance) != self.appearance {
            view.update(cx, |_, cx| cx.notify());
        }
        view.cached(
            StyleRefinement::default()
                .w(WAVEFORM_WIDTH)
                .h(WAVEFORM_HEIGHT),
        )
    }
}

const WAVEFORM_WIDTH: Pixels = px(19.);
const WAVEFORM_HEIGHT: Pixels = px(17.);

struct WaveformView {
    epoch: Instant,
    appearance: Rc<Cell<WaveformAppearance>>,
}

impl Render for WaveformView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let appearance = self.appearance.get();
        let elapsed = self.epoch.elapsed().as_secs_f32();
        let active = spring(
            "wave-active",
            f32::from(appearance.playing),
            Spring::new(Duration::from_millis(240))
                .with_damping(0.76)
                .with_travel(!appearance.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let animate = appearance.playing && !appearance.reduce_motion && !cx.reduce_motion();
        // The bars change in paint so GPUI can reuse the surrounding view's layout.
        canvas(
            move |bounds, window, _| {
                if animate && !bounds.intersect(&window.content_mask().bounds).is_empty() {
                    window.request_animation_frame();
                }
            },
            move |bounds, (), window, _| {
                const BAR_WIDTH: Pixels = px(1.75);
                const GAP: Pixels = px(1.6);
                const DOT_HEIGHT: f32 = 2.5;
                const SPECS: [(f32, f32, f32, f32, f32); 6] = [
                    // (phase, f1, f2, peak_extra_h, static_h)
                    (0.4, 5.1, 8.7, 10.5, 8.5),
                    (2.1, 6.4, 10.9, 13.5, 12.0),
                    (4.3, 5.7, 9.4, 14.0, 9.5),
                    (1.1, 7.1, 11.8, 13.0, 6.5),
                    (3.7, 5.9, 10.1, 14.0, 14.5),
                    (5.4, 4.7, 8.3, 10.0, 7.0),
                ];
                // Match GPUI's device-pixel snapping of the authored flex dimensions.
                let bar_width = window.pixel_snap(BAR_WIDTH);
                let gap = window.pixel_snap(GAP);
                let left = bounds.center().x - (bar_width * 6. + gap * 5.) / 2.;
                for (index, ((phase, f1, f2, peak, static_height), (top, bottom))) in
                    SPECS.into_iter().zip(appearance.bar_gradients).enumerate()
                {
                    let amplitude = if animate {
                        let wave = 0.5
                            + 0.34 * (elapsed * f1 + phase).sin()
                            + 0.16 * (elapsed * f2 + phase * 1.73).cos();
                        wave.clamp(0., 1.) * peak
                    } else {
                        static_height - DOT_HEIGHT
                    };
                    let height = window.pixel_snap(px(DOT_HEIGHT + amplitude * active));
                    let bar = window.pixel_snap_bounds(Bounds::new(
                        point(
                            left + (bar_width + gap) * index as f32,
                            bounds.center().y - height / 2.,
                        ),
                        size(bar_width, height),
                    ));
                    let corners = Corners::all(RADIUS_FULL).clamp_radii_for_quad_size(bar.size);
                    if appearance.on_artwork {
                        window.paint_drop_shadows(
                            bar,
                            corners,
                            &[
                                BoxShadow::new(
                                    Pixels::ZERO,
                                    px(0.35),
                                    SONG_ARTWORK_WAVEFORM_SHADOW,
                                )
                                .blur_radius(px(1.6)),
                            ],
                        );
                    }
                    window.paint_quad(
                        fill(
                            bar,
                            linear_gradient(
                                180.,
                                linear_color_stop(top, 0.),
                                linear_color_stop(bottom, 1.),
                            ),
                        )
                        .corner_radii(corners),
                    );
                }
            },
        )
        .w(WAVEFORM_WIDTH)
        .h(WAVEFORM_HEIGHT)
    }
}

pub fn cover_image(
    image: impl Into<ImageSource>,
    size: Pixels,
    radius: Pixels,
    theme: &CortlandTheme,
    elevated: bool,
) -> Div {
    cover_frame(size, radius, theme, elevated)
        .child(img(image).size(size).object_fit(ObjectFit::Cover))
}

#[derive(Clone, Copy)]
pub(crate) enum ArtworkShape {
    Cover(Pixels),
    Artist,
}

impl ArtworkShape {
    pub(crate) fn radius(self, side: Pixels) -> Pixels {
        match self {
            Self::Cover(radius) => radius,
            Self::Artist => side / 2.,
        }
    }

    pub(crate) fn image(self, image: impl Into<ImageSource>, side: Pixels) -> Img {
        // GPUI overflow clips are rectangular. Round the sprite itself.
        img(image)
            .size(side)
            .object_fit(ObjectFit::Cover)
            .when(matches!(self, Self::Artist), |image| {
                image.rounded(self.radius(side))
            })
    }
}

pub(crate) fn artist_portrait(
    image: impl Into<ImageSource>,
    side: Pixels,
    theme: &CortlandTheme,
) -> Div {
    let shape = ArtworkShape::Artist;
    cover_frame(side, shape.radius(side), theme, true).child(shape.image(image, side))
}

fn cover_frame(size: Pixels, radius: Pixels, theme: &CortlandTheme, elevated: bool) -> Div {
    let shadow = if elevated {
        vec![
            BoxShadow::new(Pixels::ZERO, px(2.), hsla(0., 0., 0., 0.28)).blur_radius(px(6.)),
            BoxShadow::new(Pixels::ZERO, px(12.), theme.cover_shadow)
                .blur_radius(px(22.))
                .spread_radius(px(-3.)),
        ]
    } else {
        vec![]
    };

    div().size(size).flex_none().rounded(radius).shadow(shadow)
}

#[derive(IntoElement)]
pub(crate) struct ArtworkReveal {
    id: SharedString,
    image: CoverImage,
    placeholder: CoverImage,
    content: Option<AnyElement>,
    size: Pixels,
    shape: ArtworkShape,
    theme: CortlandTheme,
    elevated: bool,
    release_evicted: bool,
}

#[derive(Clone)]
struct ArtworkLayers {
    visible: CoverImage,
    previous: Option<CoverImage>,
    epoch: u64,
}

impl ArtworkLayers {
    fn show(&mut self, image: &CoverImage) {
        if *image != self.visible {
            self.previous = Some(std::mem::replace(&mut self.visible, image.clone()));
            self.epoch += 1;
        }
    }
}

impl ArtworkReveal {
    pub(crate) fn new(
        id: impl Into<SharedString>,
        image: CoverImage,
        placeholder: CoverImage,
        size: Pixels,
        radius: Pixels,
        theme: CortlandTheme,
    ) -> Self {
        Self::with_shape(
            id,
            image,
            placeholder,
            size,
            ArtworkShape::Cover(radius),
            theme,
        )
    }

    pub(crate) fn with_shape(
        id: impl Into<SharedString>,
        image: CoverImage,
        placeholder: CoverImage,
        size: Pixels,
        shape: ArtworkShape,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            id: id.into(),
            image,
            placeholder,
            content: None,
            size,
            shape,
            theme,
            elevated: false,
            release_evicted: false,
        }
    }

    pub(crate) fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub(crate) fn release_evicted(mut self) -> Self {
        self.release_evicted = true;
        self
    }

    pub(crate) fn elevated(mut self) -> Self {
        self.elevated = true;
        self
    }
}

impl RenderOnce for ArtworkReveal {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let artwork = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "artwork-layers"),
            cx,
            |_, _| ArtworkLayers {
                visible: self.placeholder.clone(),
                previous: None,
                epoch: 0,
            },
        );
        if self.image != self.placeholder && self.image != artwork.read(cx).visible {
            artwork.update(cx, |layers, _| layers.show(&self.image));
        }
        if self.release_evicted
            && self.image == self.placeholder
            && artwork.read(cx).visible.is_evicted()
        {
            artwork.update(cx, |layers, _| layers.visible = self.placeholder.clone());
        }
        let ArtworkLayers {
            visible,
            previous,
            epoch,
        } = artwork.read(cx).clone();
        let progress = spring(
            (self.id, "artwork-reveal"),
            epoch as f32,
            Spring::new(Duration::from_millis(175)).with_travel(!self.theme.reduce_motion),
            window,
            cx,
        );
        let progress = if epoch == 0 {
            1.
        } else {
            (progress - (epoch - 1) as f32).clamp(0., 1.)
        };
        if previous.is_some() && progress == 1. {
            artwork.update(cx, |layers, _| layers.previous = None);
        }
        let radius = self.shape.radius(self.size);
        let cover = |image| self.shape.image(image, self.size);
        let content = if visible == self.image {
            self.content
        } else {
            None
        };
        let content = content.unwrap_or_else(|| cover(visible).into_any_element());
        cover_frame(self.size, radius, &self.theme, self.elevated).child(
            div()
                .relative()
                .size_full()
                .rounded(radius)
                .overflow_hidden()
                .children(previous.filter(|_| progress < 1.).map(cover))
                .child(div().absolute().inset_0().opacity(progress).child(content)),
        )
    }
}

#[cfg(test)]
mod artwork_reveal_tests {
    use super::ArtworkLayers;
    use crate::artwork::CoverImage;
    use image::RgbaImage;

    #[test]
    fn artwork_replacement_retains_the_outgoing_thumbnail_for_the_fade() {
        let thumbnail = CoverImage::from_rgba(RgbaImage::new(1, 1));
        let upgrade = CoverImage::from_rgba(RgbaImage::new(2, 2));
        let mut layers = ArtworkLayers {
            visible: thumbnail.clone(),
            previous: None,
            epoch: 0,
        };
        layers.show(&upgrade);
        layers.show(&upgrade);
        assert!(layers.visible == upgrade);
        assert!(layers.previous.as_ref() == Some(&thumbnail));
        assert_eq!(layers.epoch, 1);
    }
}

/// True continuous draggable Alcove-style hairline slider backed by `gpui_base::Slider`
/// with spring hover thickening and smooth thumb bloom.
#[derive(IntoElement)]
pub struct HairlineSlider {
    id: SharedString,
    accessibility_label: Option<SharedString>,
    state: Entity<SliderState>,
    fill_color: Hsla,
    track_color: Hsla,
    thumb_color: Hsla,
    base_track_height: f32,
    hit_height: Pixels,
    scroll_epoch: Option<Rc<Cell<u64>>>,
    on_scroll_change: Option<Box<SliderScrollChange>>,
    linear_progress: Option<f32>,
    on_moving: Option<Box<SliderMoving>>,
}

type SliderMoving = dyn Fn(Pixels, &mut Window, &mut App);
type SliderScrollChange = dyn Fn(&f32, &mut Window, &mut App);

impl HairlineSlider {
    pub fn new(
        id: impl Into<SharedString>,
        state: &Entity<SliderState>,
        fill_color: Hsla,
        track_color: Hsla,
        thumb_color: Hsla,
        base_track_height: f32,
        hit_height: Pixels,
    ) -> Self {
        Self {
            id: id.into(),
            accessibility_label: None,
            state: state.clone(),
            fill_color,
            track_color,
            thumb_color,
            base_track_height,
            hit_height,
            scroll_epoch: None,
            on_scroll_change: None,
            linear_progress: None,
            on_moving: None,
        }
    }

    pub(crate) fn accessibility_label(mut self, label: impl Into<SharedString>) -> Self {
        self.accessibility_label = Some(label.into());
        self
    }

    pub(crate) fn scroll_epoch(mut self, epoch: Rc<Cell<u64>>) -> Self {
        self.scroll_epoch = Some(epoch);
        self
    }

    /// Follow this position exactly instead of springing to the slider's value.
    pub(crate) fn linear_progress(mut self, progress: Option<f32>) -> Self {
        self.linear_progress = progress;
        self
    }

    /// Called with the track width each time a visible slider draws, so that
    /// the caller can schedule its next position.
    pub(crate) fn on_moving(
        mut self,
        handler: impl Fn(Pixels, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_moving = Some(Box::new(handler));
        self
    }

    pub(crate) fn on_scroll_change(
        mut self,
        handler: impl Fn(&f32, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_scroll_change = Some(Box::new(handler));
        self
    }
}

#[derive(Default)]
struct SliderScroll {
    epoch: u64,
    last_tick: Option<Instant>,
    active: bool,
    released: bool,
}

impl SliderScroll {
    fn gain(&mut self, phase: TouchPhase, epoch: u64, now: Instant, source: ScrollSource) -> f32 {
        let recent = self
            .last_tick
            .is_some_and(|last| now.saturating_duration_since(last) < SLIDER_MOMENTUM_GAP);
        let awaiting_start = self.epoch != epoch && self.released;
        if phase == TouchPhase::Started || !(self.active || awaiting_start || recent) {
            *self = Self {
                epoch,
                ..Self::default()
            };
        }
        self.last_tick = Some(now);
        match phase {
            TouchPhase::Started => self.active = true,
            TouchPhase::Ended => {
                self.active = false;
                self.released = true;
            }
            TouchPhase::Cancelled => {
                *self = Self::default();
                return 0.0;
            }
            TouchPhase::Moved => {}
        }

        // Subsequent packets still belong to the old track until a new gesture starts.
        if self.epoch != epoch {
            0.0
        } else if self.released && phase == TouchPhase::Moved && source == ScrollSource::Pointer {
            SLIDER_MOMENTUM_GAIN
        } else {
            1.0
        }
    }
}

impl RenderOnce for HairlineSlider {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let hover_state = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("slider-hover-{}", self.id))),
            cx,
            |_, _| false,
        );
        let hovered = *hover_state.read(cx);
        let hover_t = spring(
            ("sl-hover", self.id.clone()),
            if hovered { 1.0_f32 } else { 0.0 },
            SLIDER_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let slider = self.state.read(cx);
        let min = slider.min_value();
        let max = slider.max_value();
        let current = match slider.value() {
            SliderValue::Single(v) => v,
            SliderValue::Range(_, end) => end,
        };
        let target_ratio = if max > min {
            ((current - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };
        // Fast critically-damped spring so clicking a new position, clicking a
        // lyric to seek, or skipping tracks glides crisply without overshoot.
        let ratio = spring(
            ("sl-val", self.id.clone()),
            self.linear_progress.unwrap_or(target_ratio),
            SLIDER_VALUE_SPRING.with_travel(self.linear_progress.is_none()),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let hit_h = f32::from(self.hit_height);
        // Keep track height and playhead diameter constant on hover (no pixel-stepping
        // resize jitter); communicate hover purely through smooth opacity & fill lift.
        let track_h = self.base_track_height;
        const THUMB_D: f32 = 10.0;
        let track_color = self
            .track_color
            .alpha((self.track_color.a + hover_t * 0.08).min(0.99));
        // Keep alpha strictly < 1.0 so gpui-fast never routes slider fills/thumbs
        // into the opaque depth-prepass before the Liquid Glass dock snapshot
        // (which caused inner square/rect punch-outs on hover).
        let fill_color = self
            .fill_color
            .alpha((self.fill_color.a + hover_t * 0.12).min(0.99));
        let thumb_color = self
            .thumb_color
            .alpha((self.thumb_color.a * hover_t).min(0.99));

        let bar_canvas = canvas(
            move |bounds, window, cx| {
                if let Some(on_moving) = &self.on_moving
                    && !bounds.intersect(&window.content_mask().bounds).is_empty()
                {
                    on_moving(bounds.size.width, window, cx);
                }
            },
            move |bounds, _, window, _| {
                let cy = (f32::from(bounds.origin.y) + f32::from(bounds.size.height) * 0.5).round();
                let left = f32::from(bounds.origin.x);
                let w = f32::from(bounds.size.width).max(0.0);
                let track_y = cy - track_h * 0.5;
                let track_r = track_h * 0.5;

                // Track background
                window.paint_quad(
                    fill(
                        Bounds::new(point(px(left), px(track_y)), size(px(w), px(track_h))),
                        track_color,
                    )
                    .corner_radii(px(track_r)),
                );

                let fill_w = w * ratio;
                if fill_w > 0. {
                    paint_slider_capsule(
                        window,
                        Bounds::new(point(px(left), px(track_y)), size(px(fill_w), px(track_h))),
                        fill_color,
                    );
                }

                if hover_t > 0.01 {
                    let cx = left + w * ratio;
                    paint_slider_capsule(
                        window,
                        Bounds::new(
                            point(px(cx - THUMB_D * 0.5), px(cy - THUMB_D * 0.5)),
                            size(px(THUMB_D), px(THUMB_D)),
                        ),
                        thumb_color,
                    );
                }
            },
        )
        .size_full();

        let scroll_state = self.state.clone();
        let scroll_gesture = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "scroll-momentum"),
            cx,
            |_, _| SliderScroll::default(),
        );
        let scroll_epoch = self.scroll_epoch;
        let rendered_epoch = scroll_epoch.as_ref().map_or(0, |epoch| epoch.get());

        div()
            .id(self.id)
            .w_full()
            .h(self.hit_height)
            .flex()
            .items_center()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |h, cx| {
                    if *h != entered {
                        *h = entered;
                        cx.notify();
                    }
                });
            })
            .on_scroll(move |event: &ScrollEvent, window, cx| {
                let precise = event.delta.precise();
                let travel = if precise {
                    SLIDER_PRECISE_TRAVEL
                } else {
                    SLIDER_WHEEL_TRAVEL
                };
                let epoch = scroll_epoch.as_ref().map_or(0, |epoch| epoch.get());
                let gain = if precise {
                    scroll_gesture.update(cx, |gesture, cx| {
                        gesture.gain(
                            event.touch_phase,
                            epoch,
                            cx.background_executor().now(),
                            event.source,
                        )
                    })
                } else {
                    1.0
                };
                let delta = event.delta.pixel_delta(window.line_height());
                let dx = f32::from(delta.x);
                let dy = f32::from(delta.y);
                let dominant = if dx.abs() > dy.abs() { dx } else { -dy };
                if dominant.abs() < 0.01 {
                    return;
                }
                cx.stop_propagation();
                if gain == 0.0 || epoch != rendered_epoch {
                    return;
                }
                let change = scroll_state.update(cx, |s, cx| {
                    let min_v = s.min_value();
                    let max_v = s.max_value();
                    let span = (max_v - min_v).max(0.0);
                    if span <= 0.0 {
                        return None;
                    }
                    let cur_v = match s.value() {
                        SliderValue::Single(v) => v,
                        SliderValue::Range(_, end) => end,
                    };
                    let next_v = (cur_v + (dominant * gain / travel) * span).clamp(min_v, max_v);
                    if (next_v - cur_v).abs() > 1e-4 {
                        s.set_value(next_v, window, cx);
                        if self.on_scroll_change.is_none() {
                            cx.emit(SliderEvent::Change(SliderValue::Single(next_v)));
                        }
                        Some(next_v)
                    } else {
                        None
                    }
                });
                if let (Some(handler), Some(value)) = (&self.on_scroll_change, change) {
                    handler(&value, window, cx);
                }
            })
            .child(
                BaseSlider::new(&self.state)
                    .map(|slider| match self.accessibility_label {
                        Some(label) => slider.accessibility_label(label),
                        None => slider,
                    })
                    .axis(Axis::Horizontal)
                    .w_full()
                    .h(self.hit_height)
                    .flex()
                    .items_center()
                    .cursor_pointer()
                    .child(
                        SliderTrack::new(&self.state)
                            .axis(Axis::Horizontal)
                            .relative()
                            .w_full()
                            .h(self.hit_height)
                            .child(
                                SliderIndicator::new(&self.state)
                                    .relative()
                                    .size_full()
                                    .child(bar_canvas),
                            )
                            .child(
                                // Static invisible drag hit target centered on the playhead
                                SliderThumb::new(&self.state)
                                    .axis(Axis::Horizontal)
                                    .start(false)
                                    .absolute()
                                    .top(px((hit_h - 12.0).max(0.0) * 0.5))
                                    .left(relative(ratio))
                                    .ml(px(-6.))
                                    .size(px(12.)),
                            ),
                    ),
            )
    }
}

fn paint_slider_capsule(window: &mut Window, bounds: Bounds<Pixels>, color: Hsla) {
    // Paths preserve the fractional position of the moving edge through paint.
    let radius_y = bounds.size.height / 2.;
    let radius_x = radius_y.min(bounds.size.width / 2.);
    let radii = point(radius_x, radius_y);
    let left = bounds.left() + radius_x;
    let right = bounds.right() - radius_x;
    let mut path = PathBuilder::fill();
    path.move_to(point(left, bounds.top()));
    path.line_to(point(right, bounds.top()));
    path.arc_to(radii, px(0.), false, true, point(right, bounds.bottom()));
    path.line_to(point(left, bounds.bottom()));
    path.arc_to(radii, px(0.), false, true, point(left, bounds.top()));
    path.close();
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

#[cfg(test)]
mod slider_scroll_tests {
    use super::{SLIDER_MOMENTUM_GAIN, SliderScroll};
    use gpui_kit::{ScrollSource, TouchPhase};
    use std::time::{Duration, Instant};

    #[test]
    fn scrub_scroll_cannot_seek_the_next_track_until_a_new_gesture() {
        let mut gesture = SliderScroll::default();
        let start = Instant::now();
        let mut gain = |phase, epoch, ms| {
            gesture.gain(
                phase,
                epoch,
                start + Duration::from_millis(ms),
                ScrollSource::Pointer,
            )
        };
        assert_eq!(gain(TouchPhase::Started, 0, 0), 1.0);
        assert_eq!(gain(TouchPhase::Moved, 1, 20), 0.0);
        assert_eq!(gain(TouchPhase::Ended, 1, 30), 0.0);
        assert_eq!(gain(TouchPhase::Moved, 1, 40), 0.0);
        assert_eq!(gain(TouchPhase::Moved, 2, 300), 0.0);
        assert_eq!(gain(TouchPhase::Started, 2, 320), 1.0);
        assert_eq!(gain(TouchPhase::Ended, 2, 330), 1.0);
        assert_eq!(gain(TouchPhase::Moved, 2, 340), SLIDER_MOMENTUM_GAIN);
    }

    #[test]
    fn unphased_scroll_can_resume_after_a_pause() {
        let mut gesture = SliderScroll::default();
        let start = Instant::now();
        let mut gain = |epoch, ms| {
            gesture.gain(
                TouchPhase::Moved,
                epoch,
                start + Duration::from_millis(ms),
                ScrollSource::Pointer,
            )
        };
        assert_eq!(gain(0, 0), 1.0);
        assert_eq!(gain(1, 30), 0.0);
        assert_eq!(gain(1, 60), 0.0);
        assert_eq!(gain(1, 250), 1.0);
    }
}
