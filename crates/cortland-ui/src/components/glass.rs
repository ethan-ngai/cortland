use crate::{
    assets::CortlandIcon,
    theme::{CortlandTheme, RADIUS_FULL},
};
use gpui_kit::{
    base::{
        Slider as BaseSlider, SliderIndicator, SliderThumb, SliderTrack, Spring,
        slider::{SliderState, SliderValue},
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
const SLIDER_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.80);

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

/// Alcove-style 6-bar center-aligned symmetric audio waveform in a single cohesive
/// album-artwork-derived tone. Bars animate with wide dot-to-pill dynamic range and
/// height-linked luminance (short dots dim softly, tall peaks glow brighter).
#[derive(IntoElement)]
pub struct AnimatedWaveform {
    id: SharedString,
    playing: bool,
    reduce_motion: bool,
    color: Hsla,
}

impl AnimatedWaveform {
    pub fn new(
        id: impl Into<SharedString>,
        playing: bool,
        reduce_motion: bool,
        color: Hsla,
    ) -> Self {
        Self {
            id: id.into(),
            playing,
            reduce_motion,
            color,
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

        // Alcove 6-bar symmetric silhouette: crisp 2.3px capsules with 2.0px breathing gaps,
        // wide dynamic range from circular 2.3px dots up to 15.5px center peaks.
        const BAR_W: f32 = 2.3;
        const SPECS: [(f32, f32, f32, f32, f32); 6] = [
            // (phase, f1, f2, peak_extra_h, static_h)
            (0.6, 4.8, 7.9, 6.2, 5.8),
            (2.3, 6.1, 10.3, 9.4, 8.6),
            (4.1, 6.9, 11.7, 13.2, 13.6),
            (1.2, 6.4, 9.8, 12.4, 11.2),
            (3.5, 5.5, 8.9, 8.8, 8.0),
            (5.1, 4.4, 7.3, 5.8, 5.2),
        ];

        let mut container = div()
            .w(px(24.))
            .h(px(16.))
            .flex()
            .items_center()
            .justify_center()
            .gap(px(2.0));

        for &(phase, f1, f2, peak_extra, static_h) in &SPECS {
            let (h, norm) = if self.reduce_motion || !self.playing {
                let h = BAR_W + (static_h - BAR_W) * active_t;
                (h, ((h - BAR_W) / peak_extra.max(1.0)).clamp(0.0, 1.0))
            } else {
                // Shaped harmonic pulse so individual bars naturally drop all the way
                // down to circular dots while neighbors peak tall (Alcove rhythm).
                let raw =
                    0.5 + 0.36 * (t * f1 + phase).sin() + 0.14 * (t * f2 + phase * 1.57).cos();
                let shaped = raw.clamp(0.0, 1.0).powf(1.55);
                let live_h = BAR_W + shaped * peak_extra;
                let h = BAR_W + (live_h - BAR_W) * active_t;
                (h, shaped * active_t)
            };

            let bar_alpha = (0.48 + norm * 0.52).clamp(0.42, 1.0);
            container = container.child(
                div()
                    .w(px(BAR_W))
                    .h(px(h))
                    .rounded(RADIUS_FULL)
                    .bg(self.color.alpha(self.color.a * bar_alpha)),
            );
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
        .child(
            div()
                .relative()
                .size_full()
                .rounded(radius)
                .overflow_hidden()
                .child(
                    img(image)
                        .size(size)
                        .object_fit(ObjectFit::Cover)
                        .rounded(radius),
                )
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(radius)
                        .border_1()
                        .border_color(theme.artwork_rim()),
                ),
        )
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
        .clamp(0.0, 1.15);

        let slider = self.state.read(cx);
        let min = slider.min_value();
        let max = slider.max_value();
        let current = match slider.value() {
            SliderValue::Single(v) => v,
            SliderValue::Range(_, end) => end,
        };
        let ratio = if max > min {
            ((current - min) / (max - min)).clamp(0.0, 1.0)
        } else {
            0.0
        };

        let track_h = self.base_track_height + hover_t * 2.0;
        let thumb_d = (hover_t * 10.0).clamp(0.0, 11.0);
        let thumb_top = (track_h - thumb_d) * 0.5;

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
                            .w_full()
                            .h(self.hit_height)
                            .flex()
                            .items_center()
                            .child(
                                SliderIndicator::new(&self.state)
                                    .relative()
                                    .w_full()
                                    .h(px(track_h))
                                    .rounded(RADIUS_FULL)
                                    .bg(self.track_color)
                                    .child(
                                        div()
                                            .absolute()
                                            .top_0()
                                            .bottom_0()
                                            .left_0()
                                            .w(relative(ratio))
                                            .rounded(RADIUS_FULL)
                                            .bg(self.fill_color),
                                    )
                                    .child(
                                        SliderThumb::new(&self.state)
                                            .axis(Axis::Horizontal)
                                            .start(false)
                                            .absolute()
                                            .top(px(thumb_top))
                                            .left(relative(ratio))
                                            .ml(px(-thumb_d * 0.5))
                                            .size(px(thumb_d))
                                            .rounded(RADIUS_FULL)
                                            .bg(self.thumb_color)
                                            .opacity(hover_t.clamp(0.0, 1.0)),
                                    ),
                            ),
                    ),
            )
    }
}
