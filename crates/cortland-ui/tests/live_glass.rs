use gpui_kit::{
    Bounds, ContentMask, DevicePixels, Hsla, PlatformHeadlessRenderer as _, Quad, ScaledPixels,
    Scene, linear_color_stop, linear_gradient, point, rgba, size,
};
use gpui_wgpu::WgpuHeadlessRenderer;

const RED: u32 = 0xff0000ff;
const BLUE: u32 = 0x0000ffff;

fn color(value: u32) -> Hsla {
    rgba(value).into()
}

fn rectangle_quad(value: u32) -> Quad {
    let bounds = Bounds {
        origin: point(ScaledPixels(0.), ScaledPixels(0.)),
        size: size(ScaledPixels(64.), ScaledPixels(64.)),
    };
    Quad {
        bounds,
        content_mask: ContentMask { bounds },
        background: color(value).into(),
        ..Default::default()
    }
}

#[test]
fn live_glass_samples_each_frame_and_fades_toward_each_edge() {
    let mut renderer = WgpuHeadlessRenderer::new().expect("glass regression requires a GPU");
    let target = size(DevicePixels(64), DevicePixels(64));
    for mode in 7331..=7340 {
        let edge = (7335..=7338).contains(&mode);
        for backdrop in [RED, BLUE] {
            let mut scene = Scene::default();
            scene.insert_primitive(rectangle_quad(backdrop));
            let mut lens = rectangle_quad(RED);
            let tint = color(if edge { 0x00ff00ff } else { 0x202020ff });
            lens.background = linear_gradient(
                -(mode as f32),
                linear_color_stop(tint, if edge { -1. } else { 0.1 }),
                linear_color_stop(
                    tint,
                    if mode == 7333 || mode == 7334 {
                        12.
                    } else {
                        1.
                    },
                ),
            );
            scene.insert_primitive(lens);
            scene.finish();
            let image = renderer.render_scene_to_image(&scene, target).unwrap();
            let [r, g, b, _] = image.get_pixel(32, 32).0;
            if edge {
                let (x, y) = match mode {
                    7335 => (32, 0),
                    7336 => (32, 63),
                    7337 => (0, 32),
                    _ => (63, 32),
                };
                assert!(image.get_pixel(x, y).0[1] > 245, "edge {mode}");
                assert!(image.get_pixel(63 - x, 63 - y).0[1] < 5, "inside {mode}");
            } else if mode == 7333 || mode == 7334 {
                assert!(r.abs_diff(g) < 2 && b.abs_diff(g) < 2, "frost {mode}");
            } else {
                assert!(
                    if backdrop == RED { r > b } else { b > r },
                    "mode {mode} pixel {r} {g} {b}"
                );
                assert!(g > 0, "lens missing {mode}");
            }
        }
    }
}

#[test]
fn glass_blurs_a_live_boundary_and_preserves_clipped_pixels() {
    let mut renderer = WgpuHeadlessRenderer::new().expect("glass regression requires a GPU");
    let mut scene = Scene::default();
    scene.insert_primitive(rectangle_quad(RED));
    let mut right = rectangle_quad(BLUE);
    right.bounds.origin.x = ScaledPixels(32.);
    right.bounds.size.width = ScaledPixels(32.);
    scene.insert_primitive(right);

    let mut lens = rectangle_quad(RED);
    lens.content_mask.bounds.size.height = ScaledPixels(48.);
    lens.background = linear_gradient(
        -7331.,
        linear_color_stop(color(0x202020ff), 0.055),
        linear_color_stop(gpui_kit::hsla(0., 0., 0.5, 1.), 0.),
    );
    scene.insert_primitive(lens);
    scene.finish();
    let image = renderer
        .render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64)))
        .unwrap();
    assert_eq!(image.get_pixel(0, 0).0, [255, 0, 0, 255]);
    assert_eq!(image.get_pixel(32, 52).0, [0, 0, 255, 255]);
    let [red, _, blue, _] = image.get_pixel(31, 32).0;
    assert!(red > blue && blue > 25, "boundary {red} {blue}");
}

#[test]
fn scroll_fade_softens_strokes_without_a_bright_blurred_band() {
    let mut renderer = WgpuHeadlessRenderer::new().expect("glass regression requires a GPU");
    let mut scene = Scene::default();
    let surface = 0x202020ff;
    scene.insert_primitive(rectangle_quad(surface));
    // Repeated stems keep source brightness constant along the fade. A wide,
    // high-contrast blur would fill the spaces before the text disappears.
    for x in (0..64).step_by(8) {
        let mut stem = rectangle_quad(0xf0f0f0ff);
        stem.bounds.origin.x = ScaledPixels(x as f32);
        stem.bounds.size.width = ScaledPixels(4.);
        stem.bounds.origin.y = ScaledPixels(20.);
        stem.bounds.size.height = ScaledPixels(24.);
        scene.insert_primitive(stem);
    }
    let mut edge = rectangle_quad(surface);
    edge.background = linear_gradient(
        -7338.,
        linear_color_stop(color(surface), 0.5),
        linear_color_stop(color(surface), 0.5),
    );
    scene.insert_primitive(edge);
    scene.finish();
    let image = renderer
        .render_scene_to_image(&scene, size(DevicePixels(64), DevicePixels(64)))
        .unwrap();
    let brightness = |x| image.get_pixel(x, 32).0[0];
    let means = (0..8)
        .map(|i| {
            (0..8)
                .map(|j| u32::from(brightness(i * 8 + j)))
                .sum::<u32>()
                / 8
        })
        .collect::<Vec<_>>();
    assert!(
        means.windows(2).all(|pair| pair[1] <= pair[0] + 2),
        "{means:?}"
    );
    assert!(means[4] < 100 && means[4] > 60, "{means:?}");
    assert!(brightness(29) > brightness(5));
    assert!(brightness(34) > brightness(37));
}
