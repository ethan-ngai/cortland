use crate::artwork::CoverImage;
use gpui_kit::*;

pub(crate) fn backdrop_field(image: CoverImage, viewport: Size<Pixels>) -> Img {
    img(image)
        .w(viewport.width)
        .h(viewport.height)
        .object_fit(ObjectFit::Fill)
}

#[cfg(not(target_os = "macos"))]
#[derive(Clone)]
pub(crate) struct FullscreenEdgeColors {
    pub(crate) still: Option<CoverImage>,
    pub(crate) motion: Option<CoverImage>,
    pub(crate) motion_opacity: f32,
    pub(crate) fallback: Hsla,
}

#[cfg(not(target_os = "macos"))]
impl FullscreenEdgeColors {
    pub(crate) fn at(&self, viewport: Size<Pixels>, point: Point<Pixels>) -> Hsla {
        let sample = |image: &CoverImage| {
            let size = image.size();
            let u = (point.x / viewport.width.max(px(1.))).clamp(0., 1.);
            let v = (point.y / viewport.height.max(px(1.))).clamp(0., 1.);
            let x = (u * (size.width.0 - 1) as f32).round() as usize;
            let y = (v * (size.height.0 - 1) as f32).round() as usize;
            let offset = (y * size.width.0 as usize + x) * 4;
            let bytes = image.render_image().as_bytes(0).unwrap();
            let [b, g, r, _] = [0, 1, 2, 3].map(|i| f32::from(bytes[offset + i]) / 255.);
            Hsla::from(Rgba { r, g, b, a: 1. })
        };
        let still = self.still.as_ref().map_or(self.fallback, sample);
        self.motion.as_ref().map_or(still, |motion| {
            still.blend(sample(motion).alpha(self.motion_opacity))
        })
    }
}
