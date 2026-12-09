use gpui_kit::*;

const SURFACE_TOP: f32 = 0.09;
const SURFACE_BOTTOM: f32 = 0.84;
const SPILL_FADE_TOP: f32 = 0.28;
const SPILL_OPACITY: f32 = 0.74;

#[derive(Clone, Copy)]
pub(crate) struct FullscreenBackdrop {
    pub(crate) colors: [Hsla; 3],
    pub(crate) artwork_fraction: f32,
}

impl FullscreenBackdrop {
    pub(crate) fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let [top, bottom, spill] = self.colors;
        if top == bottom && top == spill {
            window.paint_quad(fill(bounds, top));
            return;
        }
        let [spill_start, spill_end] = self.spill_span();
        let gradient = |angle, start, end, from, to| {
            fill(
                bounds,
                linear_gradient(
                    angle,
                    linear_color_stop(from, start),
                    linear_color_stop(to, end),
                ),
            )
        };
        window.paint_quad(gradient(180., SURFACE_TOP, SURFACE_BOTTOM, top, bottom));
        window.paint_quad(gradient(
            90.,
            spill_start,
            spill_end,
            spill.alpha(SPILL_OPACITY),
            spill.alpha(0.),
        ));
        // Repaint the same vertical ramp over the lower portion to taper the
        // spill in both axes without dimming the artwork or shifting the base.
        window.paint_quad(gradient(
            180.,
            SPILL_FADE_TOP,
            SURFACE_BOTTOM,
            self.base_at(SPILL_FADE_TOP).alpha(0.),
            bottom,
        ));
    }

    fn base_at(self, y: f32) -> Hsla {
        let [top, bottom, _] = self.colors;
        top.blend(bottom.alpha(ramp(y, SURFACE_TOP, SURFACE_BOTTOM)))
    }

    fn spill_span(self) -> [f32; 2] {
        [
            self.artwork_fraction * 0.87,
            (self.artwork_fraction + 0.10).min(1.),
        ]
    }

    #[cfg(any(test, not(target_os = "macos")))]
    pub(crate) fn color_at(self, x: f32, y: f32) -> Hsla {
        let base = self.base_at(y);
        let [start, end] = self.spill_span();
        let across = 1. - ramp(x, start, end);
        let down = 1. - ramp(y, SPILL_FADE_TOP, SURFACE_BOTTOM);
        base.blend(self.colors[2].alpha(SPILL_OPACITY * across * down))
    }
}

fn ramp(value: f32, start: f32, end: f32) -> f32 {
    ((value - start) / (end - start)).clamp(0., 1.)
}

#[cfg(test)]
mod tests {
    use super::FullscreenBackdrop;
    use gpui_kit::hsla;

    #[test]
    fn spill_reaches_past_the_cover_and_settles_into_the_base() {
        let colors = [
            hsla(0.55, 0.4, 0.17, 1.),
            hsla(0.53, 0.4, 0.22, 1.),
            hsla(0.55, 0.4, 0.5, 1.),
        ];
        let backdrop = FullscreenBackdrop {
            colors,
            artwork_fraction: 0.5,
        };
        assert!(backdrop.color_at(0.52, 0.2).l > backdrop.base_at(0.2).l);
        assert_eq!(backdrop.color_at(0.66, 0.2), backdrop.base_at(0.2));
        assert_eq!(backdrop.color_at(0.2, 0.9), colors[1]);
    }
}
