use crate::artwork::{
    FULLSCREEN_EDGE_WIDTH, FULLSCREEN_FIELD_EXTENT, FullscreenCover, FullscreenFieldLayer,
};
use gpui_kit::*;

fn spill_bounds(artwork: Bounds<Pixels>) -> Bounds<Pixels> {
    let [width, height] = FULLSCREEN_FIELD_EXTENT;
    Bounds::new(
        artwork.origin,
        size(artwork.size.width * width, artwork.size.height * height),
    )
}

fn ambient_tones(field: &FullscreenFieldLayer, background: Hsla) -> [Hsla; 2] {
    field.tones.map(|tone| background.blend(tone.alpha(0.72)))
}

pub(crate) fn backdrop_field(
    field: &FullscreenFieldLayer,
    artwork: Bounds<Pixels>,
    background: Hsla,
) -> Div {
    let spill = spill_bounds(artwork);
    let [top, bottom] = ambient_tones(field, background);
    div()
        .relative()
        .size_full()
        .bg(linear_gradient(
            180.,
            linear_color_stop(top, 0.),
            linear_color_stop(bottom, 1.),
        ))
        .child(
            img(field.spill.clone())
                .absolute()
                .left(spill.left())
                .top(spill.top())
                .w(spill.size.width)
                .h(spill.size.height)
                .object_fit(ObjectFit::Fill),
        )
}

pub(crate) fn fullscreen_cover(cover: &FullscreenCover, side: Pixels) -> Div {
    div()
        .relative()
        .size(side)
        .child(
            img(cover.image.clone())
                .size(side)
                .object_fit(ObjectFit::Fill),
        )
        .child(
            img(cover.edge.clone())
                .absolute()
                .top_0()
                .left(side)
                .w(side * FULLSCREEN_EDGE_WIDTH)
                .h(side)
                .object_fit(ObjectFit::Fill),
        )
}

#[cfg(not(target_os = "macos"))]
#[derive(Clone)]
pub(crate) struct FullscreenEdgeColors {
    pub(crate) still: Option<FullscreenFieldLayer>,
    pub(crate) motion: Option<FullscreenFieldLayer>,
    pub(crate) artwork: Bounds<Pixels>,
    pub(crate) motion_opacity: f32,
    pub(crate) fallback: Hsla,
}

#[cfg(not(target_os = "macos"))]
impl FullscreenEdgeColors {
    pub(crate) fn at(&self, viewport: Size<Pixels>, point: Point<Pixels>) -> Hsla {
        let spill = spill_bounds(self.artwork);
        let y = (point.y / viewport.height.max(px(1.))).clamp(0., 1.);
        let sample = |field: &FullscreenFieldLayer| {
            let [top, bottom] = ambient_tones(field, self.fallback);
            let base = top.blend(bottom.alpha(y));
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
            base.blend(Hsla::from(Rgba { r, g, b, a }))
        };
        let still = self.still.as_ref().map_or(self.fallback, sample);
        self.motion.as_ref().map_or(still, |motion| {
            still.blend(sample(motion).alpha(self.motion_opacity))
        })
    }
}
