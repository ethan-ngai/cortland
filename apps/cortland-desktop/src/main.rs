use cortland_ui::CortlandApp;
use gpui_kit::*;

fn main() {
    application().with_assets(assets::Assets).run(|cx| {
        init(cx);

        open_window(WindowOptions::default(), cx, |_, cx| {
            cx.new(|_| CortlandApp::new())
        })
        .expect("failed to open Cortland window");
        cx.activate(true);
    });
}
