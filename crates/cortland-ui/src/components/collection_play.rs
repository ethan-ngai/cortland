use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::icon,
        liquid_glass::{GlassKind, LiquidGlass},
        viewport_visual::viewport_elements,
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

    pub(crate) fn focus_handle(key: ElementId, window: &mut Window, cx: &mut App) -> FocusHandle {
        window
            .use_keyed_state((key, "collection-play"), cx, |_, cx| cx.focus_handle())
            .read(cx)
            .clone()
    }

    pub(crate) fn with_bottom(mut self, bottom: Rems) -> Self {
        self.bottom = bottom;
        self
    }
}

impl RenderOnce for CollectionPlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        if let Some(app) = self.app.upgrade() {
            let app = app.read(cx);
            if !app.can_request_collection_playback(&self.collection) {
                return div().id((self.key, "collection-play")).absolute();
            }
        }
        let focus = Self::focus_handle(self.key.clone(), window, cx);
        let key = (self.key, "collection-play");
        let revealed = self.hovered || focus.is_focused(window);
        let rem = window.rem_size();
        let side = rems(2.25).to_pixels(rem);
        let build = move |focus: FocusHandle, _cx: &App| {
            #[cfg(feature = "baked-glass")]
            let backdrop = revealed
                .then(|| {
                    self.app
                        .upgrade()
                        .map(|app| app.read(_cx).active_backdrop())
                })
                .flatten();
            let glass = LiquidGlass::new("surface", GlassKind::Pill, self.theme)
                .embedded_button(
                    focus,
                    crate::labels::PLAY_TITLE.with(&self.title),
                    self.hovered,
                )
                .glass_circle(f32::from(side))
                .flex()
                .items_center()
                .justify_center()
                .child(icon(
                    CortlandIcon::Play,
                    rems(1.).to_pixels(rem),
                    self.theme.text_primary,
                ))
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let _ = self.app.update(cx, |app, cx| {
                        app.play_collection_from_card(&self.collection, cx);
                    });
                });
            #[cfg(feature = "baked-glass")]
            let glass = match backdrop {
                Some((image, id)) => glass.backdrop(image, id),
                None => glass,
            };
            glass
        };
        let slot = div()
            .id(key)
            .absolute()
            .right(rems(0.625))
            .bottom(self.bottom);
        if window.is_a11y_active() {
            return slot.child(build(focus, cx));
        }
        slot.child(viewport_elements(
            size(side.into(), side.into()),
            move |bounds, window, cx| {
                // Include the drop shadow and retain live hover and focus through scrolls.
                let nearby = window.content_mask().bounds.dilate(side * 2.);
                let button = if revealed || nearby.intersects(&bounds) {
                    build(focus, cx).into_any_element()
                } else {
                    // A focus change redraws the real button before the next key dispatch.
                    div()
                        .id("surface")
                        .size_full()
                        .track_focus(&focus.tab_stop(true))
                        .into_any_element()
                };
                [Some(button)]
            },
        ))
    }
}
