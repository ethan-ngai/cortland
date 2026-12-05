use cortland_ui::{CortlandApp, CortlandAssets, register_fonts};
use gpui_kit::*;

fn main() {
    application().with_assets(CortlandAssets).run(|cx| {
        init(cx);
        register_fonts(cx);
        gpui_kit::component::Theme::global_mut(cx).font_family = "Cal Sans Text Geo".into();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1360.), px(860.)), cx)),
            titlebar: Some(TitlebarOptions {
                title: Some("Cortland".into()),
                appears_transparent: true,
                traffic_light_position: Some(point(px(16.), px(16.))),
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            window_min_size: Some(size(px(960.), px(620.))),
            ..WindowOptions::default()
        };

        open_window(options, cx, |_, cx| cx.new(CortlandApp::new))
            .expect("failed to open Cortland window");
        cx.activate(true);
    });
}
