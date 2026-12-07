use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::icon,
        liquid_glass::{GlassClarity, GlassKind, LiquidGlass},
    },
    theme::CortlandTheme,
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

#[derive(IntoElement)]
pub(crate) struct AlbumPlay {
    key: ElementId,
    album: String,
    title: String,
    app: WeakEntity<CortlandApp>,
    hovered: bool,
    theme: CortlandTheme,
}

impl AlbumPlay {
    pub(crate) fn new(
        key: impl Into<ElementId>,
        album: &str,
        title: &str,
        app: WeakEntity<CortlandApp>,
        hovered: bool,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            key: key.into(),
            album: album.to_owned(),
            title: title.to_owned(),
            app,
            hovered,
            theme,
        }
    }
}

impl RenderOnce for AlbumPlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = (self.key, "album-play");
        let focus = window
            .use_keyed_state(key.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        let visible =
            self.hovered || (window.last_input_was_keyboard() && focus.is_focused(window));
        let opacity = spring(
            (ElementId::from(key.clone()), "reveal"),
            f32::from(visible),
            Spring::new(Duration::from_millis(160))
                .with_damping(1.)
                .with_travel(!self.theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0., 1.);
        let diameter = rems(2.25).to_pixels(window.rem_size());

        div()
            .id(key)
            .absolute()
            .right(rems(0.625))
            .bottom(rems(0.625))
            .size(diameter)
            .rounded_full()
            .track_focus(&focus.tab_stop(true))
            .role(Role::Button)
            .aria_label(format!("Play {}", self.title))
            .when(visible, |button| button.cursor_pointer())
            .focus_visible(|style| style.border_1().border_color(self.theme.text_primary))
            .on_click({
                let app = self.app.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = app.update(cx, |app, cx| app.play_album(&self.album, cx));
                }
            })
            .when(opacity > 0., |button| {
                let glass = LiquidGlass::new("surface", GlassKind::Pill, self.theme)
                    .embedded()
                    .clarity(GlassClarity::Tinted)
                    .glass_circle(f32::from(diameter))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(icon(
                        CortlandIcon::Play,
                        rems(1.).to_pixels(window.rem_size()),
                        self.theme.text_primary,
                    ));
                #[cfg(not(target_os = "macos"))]
                let glass = if let Some(app) = self.app.upgrade() {
                    let (backdrop, id) = app.read(cx).active_backdrop();
                    glass.backdrop(backdrop, id)
                } else {
                    glass
                };
                button.child(div().opacity(opacity).child(glass))
            })
    }
}
