use crate::{
    artwork::{FULLSCREEN_SPILL_HEIGHT, FullscreenCover, FullscreenField},
    theme::{AppearanceMode, CortlandTheme},
};
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use std::time::Duration;

const ARTWORK_HANDOFF_SPRING: Spring = Spring::new(Duration::from_millis(450)).with_damping(0.95);

pub(crate) fn artwork_handoff(
    id: &str,
    live: Option<&FullscreenCover>,
    travel: bool,
    window: &mut Window,
    cx: &mut App,
) -> (Option<FullscreenCover>, f32, f32) {
    let opacity = spring(
        ("artwork-reveal", id.to_owned()),
        f32::from(live.is_some()),
        ARTWORK_HANDOFF_SPRING.with_travel(travel),
        window,
        cx,
    )
    .clamp(0., 1.);
    let last = window.use_keyed_state(
        (
            ElementId::from("last-artwork-frame"),
            SharedString::from(id.to_owned()),
        ),
        cx,
        |_, _| None,
    );
    let frame = last.update(cx, |frame, _| {
        if live.is_some() || opacity <= 0. {
            *frame = live.cloned();
        }
        frame.clone()
    });
    (frame, opacity, 1. - opacity.powi(3))
}

const SURFACE_TOP: f32 = 0.09;
const SURFACE_BOTTOM: f32 = 0.84;

/// Scale the same crop from the top of the stage through the entire panel
/// transition. The feather blends into the ambient field below. Only a stale
/// crop during a window resize may overflow, in which case keep its fade.
pub(crate) fn artist_cover_bounds(
    viewport: Bounds<Pixels>,
    source: Size<DevicePixels>,
) -> Bounds<Pixels> {
    let width = viewport.size.width;
    let height = width * (source.height.0 as f32 / source.width.0 as f32);
    Bounds::new(
        point(
            viewport.left(),
            viewport.top().min(viewport.bottom() - height),
        ),
        size(width, height),
    )
}

fn spill_bounds(field: &FullscreenField, artwork: Bounds<Pixels>) -> Bounds<Pixels> {
    let artwork = field
        .artist_size
        .map_or(artwork, |size| artist_cover_bounds(artwork, size));
    Bounds::new(
        artwork.origin,
        size(
            artwork.size.width * field.spill_width,
            artwork.size.height * FULLSCREEN_SPILL_HEIGHT,
        ),
    )
}

pub(crate) fn backdrop_field(
    field: &FullscreenField,
    artwork: Bounds<Pixels>,
    theme: CortlandTheme,
) -> Div {
    let spill = spill_bounds(field, artwork);
    div()
        .relative()
        .size_full()
        .bg(field_gradient(theme.fullscreen_ambient(field.tones)))
        .child(
            img(field.spill.clone())
                .absolute()
                .object_fit(ObjectFit::Fill)
                .opacity(theme.fullscreen_spill_opacity())
                .left(spill.left())
                .top(spill.top())
                .w(spill.size.width)
                .h(spill.size.height),
        )
}

pub(crate) fn field_color([top, bottom]: [Hsla; 2], y: f32) -> Hsla {
    let t = ((y - SURFACE_TOP) / (SURFACE_BOTTOM - SURFACE_TOP)).clamp(0., 1.);
    top.blend(bottom.alpha(t))
}

pub(crate) fn field_bands(
    edge: Bounds<Pixels>,
    height: Pixels,
) -> impl Iterator<Item = Bounds<Pixels>> {
    let mut top = edge.top();
    [height * SURFACE_TOP, height * SURFACE_BOTTOM, edge.bottom()]
        .into_iter()
        .filter_map(move |end| {
            let bottom = end.min(edge.bottom());
            if bottom <= top {
                return None;
            }
            let band = Bounds::new(point(edge.left(), top), size(edge.size.width, bottom - top));
            top = bottom;
            Some(band)
        })
}

pub(crate) fn field_gradient([top, bottom]: [Hsla; 2]) -> Background {
    linear_gradient(
        180.,
        linear_color_stop(top, SURFACE_TOP),
        linear_color_stop(bottom, SURFACE_BOTTOM),
    )
}

pub(crate) fn fullscreen_cover(
    cover: &FullscreenCover,
    side: Pixels,
    portrait: bool,
    mode: AppearanceMode,
    overlap: f32,
) -> Div {
    let image = if portrait {
        &cover.portrait
    } else {
        &cover.image
    };
    div()
        .relative()
        .size(side)
        .child(
            img(image.clone())
                .size_full()
                .object_fit(ObjectFit::Contain),
        )
        .children(
            cover
                .exposure
                .as_ref()
                .filter(|_| !portrait && overlap > 0.)
                .map(|exposure| {
                    let layer = match mode {
                        AppearanceMode::Dark => &exposure.dark,
                        AppearanceMode::Light => &exposure.light,
                    };
                    img(layer.clone())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .opacity(overlap)
                }),
        )
}

pub(crate) struct FullscreenEdgeColors {
    pub(crate) still: Option<FullscreenField>,
    pub(crate) motion: Option<FullscreenField>,
    pub(crate) artwork: Bounds<Pixels>,
    pub(crate) motion_opacity: f32,
    pub(crate) window_edge: f32,
    pub(crate) theme: CortlandTheme,
}

impl FullscreenEdgeColors {
    #[cfg(not(feature = "baked-glass"))]
    pub(crate) fn spill_right(&self) -> Pixels {
        self.still
            .iter()
            .chain(&self.motion)
            .map(|field| spill_bounds(field, self.artwork).right())
            .fold(self.artwork.left(), Pixels::max)
    }

    pub(crate) fn at(&self, viewport: Size<Pixels>, point: Point<Pixels>) -> Hsla {
        let y = point.y / viewport.height.max(px(1.));
        let sample = |field: &FullscreenField| {
            let spill = spill_bounds(field, self.artwork);
            let base = field_color(self.theme.fullscreen_ambient(field.tones), y);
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
            let opacity = self.theme.fullscreen_spill_opacity();
            let extra = field.window_spill.as_ref().map_or(0., |image| {
                let bytes = image.render_image().as_bytes(0).unwrap();
                f32::from(bytes[offset + 3]) / 255. * opacity * self.window_edge
            });
            base.blend(Hsla::from(Rgba {
                r,
                g,
                b,
                a: extra + (1. - extra) * a * opacity,
            }))
        };
        let still = self.still.as_ref().map_or(self.theme.background, sample);
        self.motion.as_ref().map_or(still, |motion| {
            still.blend(sample(motion).alpha(self.motion_opacity))
        })
    }
}
