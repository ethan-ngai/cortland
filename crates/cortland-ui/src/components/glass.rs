use crate::{
    assets::CortlandIcon,
    theme::{CortlandTheme, RADIUS_FULL},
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
    sync::Arc,
    time::{Duration, Instant},
};

const BUTTON_SPRING: Spring = Spring::new(Duration::from_millis(190)).with_damping(0.58);
const POP_SPRING: Spring = Spring::new(Duration::from_millis(260)).with_damping(0.46);
const PLAY_PAUSE_MORPH_SPRING: Spring = Spring::new(Duration::from_millis(250)).with_damping(0.56);
const SLIDER_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.95);
const SLIDER_VALUE_SPRING: Spring = Spring::new(Duration::from_millis(135)).with_damping(0.96);

pub fn icon(glyph: CortlandIcon, size: Pixels, color: Hsla) -> Svg {
    svg().path(glyph.path()).size(size).text_color(color)
}

pub fn icon_wh(glyph: CortlandIcon, width: Pixels, height: Pixels, color: Hsla) -> Svg {
    svg()
        .path(glyph.path())
        .w(width)
        .h(height)
        .text_color(color)
}

pub fn format_duration(secs: u64) -> String {
    let mins = secs / 60;
    let rem = secs % 60;
    format!("{mins}:{rem:02}")
}

#[derive(Default, Clone, Copy)]
struct PressState {
    hovered: bool,
    pressed: bool,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// Spring-animated icon button with tactile press compress + bouncy overshoot release.
#[derive(IntoElement)]
pub struct SpringIconButton {
    id: SharedString,
    glyph: CortlandIcon,
    size: f32,
    icon_size: f32,
    active: bool,
    fg: Hsla,
    active_bg: Hsla,
    hover_bg: Hsla,
    pop_key: bool,
    on_click: ClickHandler,
}

impl SpringIconButton {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        id: impl Into<SharedString>,
        glyph: CortlandIcon,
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
            glyph,
            size,
            icon_size,
            active,
            fg,
            active_bg,
            hover_bg,
            pop_key: active,
            on_click: Box::new(on_click),
        }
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

        let press_t = spring(
            ("sb-press", self.id.clone()),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            BUTTON_SPRING,
            window,
            cx,
        );
        let hover_t = spring(
            ("sb-hover", self.id.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            Spring::new(Duration::from_millis(160)).with_damping(0.88),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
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
            self.active_bg
        } else {
            self.hover_bg.alpha(self.hover_bg.a * hover_t)
        };

        let hover_state = press_state.clone();
        let down_state = press_state.clone();
        let up_state = press_state.clone();
        let up_out_state = press_state;

        div()
            .id(self.id)
            .size(px(self.size))
            .flex_none()
            .rounded(RADIUS_FULL)
            .bg(bg)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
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
            .child(icon(self.glyph, px(animated_icon), self.fg))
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
        let playing_t = spring(
            ("pp-morph", self.id.clone()),
            if self.is_playing { 1.0_f32 } else { 0.0 },
            PLAY_PAUSE_MORPH_SPRING,
            window,
            cx,
        );

        let interaction_scale = (1.0 + hover_t * 0.06 - press_t * 0.16).clamp(0.76, 1.12);
        let play_alpha = (1.0 - playing_t).clamp(0.0, 1.0);
        let pause_alpha = playing_t.clamp(0.0, 1.0);
        let play_size =
            (self.icon_size * interaction_scale * (0.58 + (1.0 - playing_t).max(0.0) * 0.42))
                .clamp(6.0, self.icon_size * 1.24);
        let pause_size = (self.icon_size * interaction_scale * (0.58 + playing_t.max(0.0) * 0.42))
            .clamp(6.0, self.icon_size * 1.24);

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
            .when(play_alpha > 0.01, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .pl(px(1.2))
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(play_alpha)
                        .child(icon(CortlandIcon::Play, px(play_size), self.fg)),
                )
            })
            .when(pause_alpha > 0.01, |el| {
                el.child(
                    div()
                        .absolute()
                        .inset_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .opacity(pause_alpha)
                        .child(icon(CortlandIcon::Pause, px(pause_size), self.fg)),
                )
            })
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

/// Alcove-style 6-bar center-aligned symmetric audio waveform masked over the
/// real 2D blurred album-cover color field (exact 2pt bar / 2pt gap geometry,
/// 3pt dot minimum to 15pt center peak, top-to-bottom vertical gradient per bar).
#[derive(IntoElement)]
pub struct AnimatedWaveform {
    id: SharedString,
    playing: bool,
    reduce_motion: bool,
    bar_gradients: [(Hsla, Hsla); 6],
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
            playing,
            reduce_motion,
            bar_gradients,
        }
    }
}

impl RenderOnce for AnimatedWaveform {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let epoch = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("wave-epoch-{}", self.id))),
            cx,
            |_, _| Instant::now(),
        );
        let t = epoch.read(cx).elapsed().as_secs_f32();
        let active_t = spring(
            ("wave-active", self.id),
            if self.playing { 1.0_f32 } else { 0.0 },
            Spring::new(Duration::from_millis(240)).with_damping(0.76),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        if self.playing && !self.reduce_motion {
            window.request_animation_frame();
        }

        // Alcove-proportioned 6-bar waveform scaled cleanly for the 22px track-number slot:
        // 1.75pt bars with 1.6pt gaps (18.5pt total width), 2.5pt dot floor up to 16.5pt peaks.
        // Every bar swings independently (no rigid pyramid cap) so outer and inner bars alike
        // jump tall and drop to dots like Alcove's live spectrum.
        const BAR_W: f32 = 1.75;
        const DOT_H: f32 = 2.5;
        const SPECS: [(f32, f32, f32, f32, f32); 6] = [
            // (phase, f1, f2, peak_extra_h, static_h)
            (0.4, 5.1, 8.7, 10.5, 8.5),
            (2.1, 6.4, 10.9, 13.5, 12.0),
            (4.3, 5.7, 9.4, 14.0, 9.5),
            (1.1, 7.1, 11.8, 13.0, 6.5),
            (3.7, 5.9, 10.1, 14.0, 14.5),
            (5.4, 4.7, 8.3, 10.0, 7.0),
        ];

        let mut container = div()
            .w(px(19.))
            .h(px(17.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(1.6));

        for (i, &(phase, f1, f2, peak_extra, static_h)) in SPECS.iter().enumerate() {
            let h = if self.reduce_motion || !self.playing {
                DOT_H + (static_h - DOT_H) * active_t
            } else {
                let wave =
                    0.5 + 0.34 * (t * f1 + phase).sin() + 0.16 * (t * f2 + phase * 1.73).cos();
                let shaped = wave.clamp(0.0, 1.0);
                let live_h = DOT_H + shaped * peak_extra;
                DOT_H + (live_h - DOT_H) * active_t
            };

            let (top_col, bot_col) = self.bar_gradients[i];
            container = container.child(div().w(px(BAR_W)).h(px(h)).rounded(RADIUS_FULL).bg(
                linear_gradient(
                    180.,
                    linear_color_stop(top_col, 0.),
                    linear_color_stop(bot_col, 1.),
                ),
            ));
        }

        container
    }
}

pub fn cover_image(
    image: Arc<Image>,
    size: Pixels,
    radius: Pixels,
    theme: &CortlandTheme,
    elevated: bool,
) -> Div {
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

    div()
        .size(size)
        .flex_none()
        .rounded(radius)
        .shadow(shadow)
        .child(img(image).size(size).object_fit(ObjectFit::Cover))
}

/// True continuous draggable Alcove-style hairline slider backed by `gpui_base::Slider`
/// with spring hover thickening and smooth thumb bloom.
#[derive(IntoElement)]
pub struct HairlineSlider {
    id: SharedString,
    state: Entity<SliderState>,
    fill_color: Hsla,
    track_color: Hsla,
    thumb_color: Hsla,
    base_track_height: f32,
    hit_height: Pixels,
}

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
            state: state.clone(),
            fill_color,
            track_color,
            thumb_color,
            base_track_height,
            hit_height,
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
            target_ratio,
            SLIDER_VALUE_SPRING,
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
            |bounds, _, _| bounds,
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

                // Active fill
                let fill_w = (w * ratio).max(0.0);
                if fill_w > 0.5 {
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(left), px(track_y)),
                                size(px(fill_w), px(track_h)),
                            ),
                            fill_color,
                        )
                        .corner_radii(px(track_r)),
                    );
                }

                // Fixed-size playhead thumb fading in cleanly on hover (zero resize jitter)
                if hover_t > 0.01 {
                    let cx = left + w * ratio;
                    window.paint_quad(
                        fill(
                            Bounds::new(
                                point(px(cx - THUMB_D * 0.5), px(cy - THUMB_D * 0.5)),
                                size(px(THUMB_D), px(THUMB_D)),
                            ),
                            thumb_color,
                        )
                        .corner_radii(px(THUMB_D * 0.5)),
                    );
                }
            },
        )
        .size_full();

        let scroll_state = self.state.clone();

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
                let delta = event.delta.pixel_delta(window.line_height());
                let dx = f32::from(delta.x);
                let dy = f32::from(delta.y);
                let dominant = if dx.abs() > dy.abs() { dx } else { dy };
                if dominant.abs() < 0.01 {
                    return;
                }
                cx.stop_propagation();
                scroll_state.update(cx, |s, cx| {
                    let min_v = s.min_value();
                    let max_v = s.max_value();
                    let span = (max_v - min_v).max(0.0);
                    if span <= 0.0 {
                        return;
                    }
                    let cur_v = match s.value() {
                        SliderValue::Single(v) => v,
                        SliderValue::Range(_, end) => end,
                    };
                    // Up / Right (positive delta) -> move right; Down / Left (negative) -> move left.
                    let next_v = (cur_v + (dominant / 240.0) * span).clamp(min_v, max_v);
                    if (next_v - cur_v).abs() > 1e-4 {
                        s.set_value(next_v, window, cx);
                        cx.emit(SliderEvent::Change(SliderValue::Single(next_v)));
                    }
                });
            })
            .child(
                BaseSlider::new(&self.state)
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
