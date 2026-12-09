use crate::artwork::{CoverImage, FULLSCREEN_SPILL_HEIGHT, FULLSCREEN_SPILL_WIDTH};
use gpui_kit::*;

const SURFACE_TOP: f32 = 0.09;
const SURFACE_BOTTOM: f32 = 0.84;

#[derive(Clone, Copy)]
pub(crate) struct FullscreenBackdrop(pub(crate) [Hsla; 2]);

impl FullscreenBackdrop {
    pub(crate) fn paint(self, bounds: Bounds<Pixels>, window: &mut Window) {
        let [top, bottom] = self.0;
        let background = if top == bottom {
            solid_background(top)
        } else {
            linear_gradient(
                180.,
                linear_color_stop(top, SURFACE_TOP),
                linear_color_stop(bottom, SURFACE_BOTTOM),
            )
        };
        window.paint_quad(fill(bounds, background));
    }

    #[cfg(not(target_os = "macos"))]
    pub(crate) fn color_at(self, y: f32) -> Hsla {
        let [top, bottom] = self.0;
        let t = ((y - SURFACE_TOP) / (SURFACE_BOTTOM - SURFACE_TOP)).clamp(0., 1.);
        top.blend(bottom.alpha(t))
    }
}

pub(crate) fn artwork_spill(image: CoverImage, artwork_size: Pixels) -> Img {
    img(image)
        .absolute()
        .top_0()
        .left_0()
        .w(artwork_size * FULLSCREEN_SPILL_WIDTH)
        .h(artwork_size * FULLSCREEN_SPILL_HEIGHT)
        .object_fit(ObjectFit::Fill)
}
