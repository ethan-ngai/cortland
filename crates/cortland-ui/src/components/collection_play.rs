use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::icon,
        liquid_glass::{GlassKind, LiquidGlass},
    },
    theme::CortlandTheme,
};
use gpui_kit::*;

#[derive(IntoElement)]
pub(crate) struct CollectionPlay {
    key: ElementId,
    collection: String,
    title: String,
    app: WeakEntity<CortlandApp>,
    hovered: bool,
    theme: CortlandTheme,
    bottom: Rems,
}

impl CollectionPlay {
    pub(crate) fn new(
        key: impl Into<ElementId>,
        collection: &str,
        title: &str,
        app: WeakEntity<CortlandApp>,
        hovered: bool,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            key: key.into(),
            collection: collection.to_owned(),
            title: title.to_owned(),
            app,
            hovered,
            theme,
            bottom: rems(0.625),
        }
    }

    pub(crate) fn with_bottom(mut self, bottom: Rems) -> Self {
        self.bottom = bottom;
        self
    }
}

impl RenderOnce for CollectionPlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = (self.key, "collection-play");
        let focus = window
            .use_keyed_state(key.clone(), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone();
        #[cfg(not(target_os = "macos"))]
        let artwork_visible = self.hovered || focus.is_focused(window);
        let rem = window.rem_size();
        let glass = LiquidGlass::new("surface", GlassKind::Pill, self.theme)
            .embedded_button(focus, format!("Play {}", self.title), self.hovered)
            .glass_circle(f32::from(rems(2.25).to_pixels(rem)))
            .flex()
            .items_center()
            .justify_center()
            .child(icon(
                CortlandIcon::Play,
                rems(1.).to_pixels(rem),
                self.theme.text_primary,
            ))
            .on_click({
                let app = self.app.clone();
                move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = app.update(cx, |app, cx| {
                        app.play_collection_from_card(&self.collection, cx);
                    });
                }
            });
        #[cfg(not(target_os = "macos"))]
        let glass = if artwork_visible && let Some(app) = self.app.upgrade() {
            let (backdrop, id) = app.read(cx).active_backdrop();
            glass.backdrop(backdrop, id)
        } else {
            glass
        };

        div()
            .id(key)
            .absolute()
            .right(rems(0.625))
            .bottom(self.bottom)
            .child(glass)
    }
}
