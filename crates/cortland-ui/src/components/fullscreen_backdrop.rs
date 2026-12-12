use crate::{
    artwork::{FULLSCREEN_SPILL_HEIGHT, FULLSCREEN_SPILL_WIDTH, FullscreenCover, FullscreenField},
    theme::CortlandTheme,
};
use gpui_kit::*;

const SURFACE_TOP: f32 = 0.09;
const SURFACE_BOTTOM: f32 = 0.84;

fn spill_bounds(artwork: Bounds<Pixels>) -> Bounds<Pixels> {
    Bounds::new(
        artwork.origin,
        size(
            artwork.size.width * FULLSCREEN_SPILL_WIDTH,
            artwork.size.height * FULLSCREEN_SPILL_HEIGHT,
        ),
    )
}

pub(crate) fn backdrop_field(
    field: &FullscreenField,
    artwork: Bounds<Pixels>,
    theme: CortlandTheme,
) -> Div {
    let spill = spill_bounds(artwork);
    let [top, bottom] = theme.fullscreen_ambient(field.tones);
    div()
        .relative()
        .size_full()
        .bg(linear_gradient(
            180.,
            linear_color_stop(top, SURFACE_TOP),
            linear_color_stop(bottom, SURFACE_BOTTOM),
        ))
        .child(
            img(field.spill.clone())
                .absolute()
                .left(spill.left())
                .top(spill.top())
                .w(spill.size.width)
                .h(spill.size.height)
                .object_fit(ObjectFit::Fill)
                .opacity(theme.fullscreen_spill_opacity()),
        )
}

pub(crate) fn fullscreen_cover(cover: &FullscreenCover, side: Pixels, portrait: bool) -> Img {
    let image = if portrait {
        &cover.portrait
    } else {
        &cover.image
    };
    img(image.clone()).size(side).object_fit(ObjectFit::Contain)
}

pub(crate) struct FullscreenEdgeColors {
    pub(crate) still: Option<FullscreenField>,
    pub(crate) motion: Option<FullscreenField>,
    pub(crate) artwork: Bounds<Pixels>,
    pub(crate) motion_opacity: f32,
    pub(crate) theme: CortlandTheme,
}

impl FullscreenEdgeColors {
    #[cfg(not(feature = "baked-glass"))]
    pub(crate) fn spill_right(&self) -> Pixels {
        spill_bounds(self.artwork).right()
    }

    pub(crate) fn at(&self, viewport: Size<Pixels>, point: Point<Pixels>) -> Hsla {
        let spill = spill_bounds(self.artwork);
        let y = point.y / viewport.height.max(px(1.));
        let t = ((y - SURFACE_TOP) / (SURFACE_BOTTOM - SURFACE_TOP)).clamp(0., 1.);
        let sample = |field: &FullscreenField| {
            let [top, bottom] = self.theme.fullscreen_ambient(field.tones);
            let base = top.blend(bottom.alpha(t));
            if spill.is_empty() || !spill.contains(&point) {
                return base;
            }
            let size = field.spill.size();
            let u = ((point.x - spill.left()) / spill.size.width).clamp(0., 1.);
            let v = ((point.y - spill.top()) / spill.size.height).clamp(0., 1.);
            let x = (u * (size.width.0 - 1) as f32).round() as usize;
            let y = (v * (size.height.0 - 1) as f32).round() as usize;
            let offset = (y * size.width.0 as usize + x) * 4;
            let bytes = field.spill.render_image().as_bytes(0).unwrap();
            let [b, g, r, a] = [0, 1, 2, 3].map(|i| f32::from(bytes[offset + i]) / 255.);
            base.blend(Hsla::from(Rgba {
                r,
                g,
                b,
                a: a * self.theme.fullscreen_spill_opacity(),
            }))
        };
        let still = self.still.as_ref().map_or(self.theme.background, sample);
        self.motion.as_ref().map_or(still, |motion| {
            still.blend(sample(motion).alpha(self.motion_opacity))
        })
    }
}
