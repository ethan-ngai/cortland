use super::glass::{AnimatedWaveform, icon};
use crate::assets::CortlandIcon;
use cortland_core::QueuePlacement;
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

const GLYPH_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_damping(0.82);

#[derive(Clone, Copy)]
pub(crate) enum PlaybackGlyph {
    Hidden,
    Play,
    Pause,
    Waveform,
}

impl PlaybackGlyph {
    pub(crate) fn for_song(current: bool, playing: bool, hovered: bool) -> Self {
        match (current, playing, hovered) {
            (true, true, true) => Self::Pause,
            (true, true, false) => Self::Waveform,
            (false, _, false) => Self::Hidden,
            _ => Self::Play,
        }
    }
}

#[derive(IntoElement)]
pub(crate) struct PlaybackIndicator {
    pub(crate) id: SharedString,
    pub(crate) glyph: PlaybackGlyph,
    pub(crate) size: Pixels,
    pub(crate) color: Hsla,
    pub(crate) reduce_motion: bool,
    pub(crate) waveform_gradient: Option<[(Hsla, Hsla); 6]>,
    pub(crate) waveform_on_artwork: bool,
}

impl RenderOnce for PlaybackIndicator {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let motion = GLYPH_SPRING.with_travel(!self.reduce_motion);
        let layers = [
            (
                "play",
                CortlandIcon::Play,
                matches!(self.glyph, PlaybackGlyph::Play),
            ),
            (
                "pause",
                CortlandIcon::Pause,
                matches!(self.glyph, PlaybackGlyph::Pause),
            ),
        ];
        let mut root = div().absolute().inset_0();
        for (key, glyph, visible) in layers {
            let progress = spring(
                (self.id.clone(), key),
                f32::from(visible),
                motion,
                window,
                cx,
            );
            let alpha = progress.clamp(0.0, 1.0);
            if alpha > 0.01 {
                root = root.child(
                    glyph_layer(alpha)
                        .when(matches!(glyph, CortlandIcon::Play), |layer| {
                            layer.pl(px(1.))
                        })
                        .child(icon(
                            glyph,
                            self.size * (0.62 + 0.38 * progress),
                            self.color,
                        )),
                );
            }
        }
        if let Some(gradient) = self.waveform_gradient {
            let visible = matches!(self.glyph, PlaybackGlyph::Waveform);
            let alpha = spring(
                (self.id.clone(), "waveform"),
                f32::from(visible),
                motion,
                window,
                cx,
            )
            .clamp(0., 1.);
            if alpha > 0.01 {
                // Keep the outgoing waveform alive until its crossfade completes.
                root = root.child(
                    glyph_layer(alpha).child(
                        AnimatedWaveform::new(
                            self.id,
                            true,
                            self.reduce_motion || cx.reduce_motion(),
                            gradient,
                        )
                        .on_artwork(self.waveform_on_artwork),
                    ),
                );
            }
        }
        root
    }
}

fn glyph_layer(opacity: f32) -> Div {
    div()
        .absolute()
        .inset_0()
        .flex()
        .items_center()
        .justify_center()
        .opacity(opacity)
}

pub(crate) fn queue_action_emphasis(placement: QueuePlacement) -> f32 {
    f32::from(placement == QueuePlacement::Next)
}

/// The spring interpolates from the bottom insertion marker to the top one.
pub(crate) fn queue_action_glyph(side: Pixels, play_next: f32, color: Hsla) -> Div {
    let unit = side / 24.;
    let line = |center: f32, emphasis: f32| {
        let height = unit * (1.55 + 1.2 * emphasis);
        div()
            .absolute()
            .left(unit * 7.)
            .top(unit * center - height / 2.)
            .w(unit * 15.5)
            .h(height)
            .rounded((height / 2.).min(unit * 1.1))
            .bg(color)
    };
    div()
        .relative()
        .size(side)
        .flex_none()
        .child(line(6., play_next))
        .child(line(10.175, 0.))
        .child(line(14.325, 0.))
        .child(line(18., 1. - play_next))
        .child(
            div()
                .absolute()
                .left(unit * -0.6)
                .top(unit * (2.15 + 12. * (1. - play_next)))
                .child(icon(CortlandIcon::Play, unit * 8., color)),
        )
}
