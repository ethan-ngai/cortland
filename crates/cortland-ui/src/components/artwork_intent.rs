use crate::app::CortlandApp;
use gpui_kit::*;
use std::sync::Arc;

#[derive(Clone)]
pub(crate) struct ArtworkIntentTarget {
    app: WeakEntity<CortlandApp>,
    id: Arc<str>,
}

impl ArtworkIntentTarget {
    pub(crate) fn new(app: WeakEntity<CortlandApp>, id: &str) -> Self {
        Self { app, id: id.into() }
    }

    pub(crate) fn track_pointer<T: InteractiveElement>(&self, element: T) -> T {
        let target = self.clone();
        // A layout or scroll update can move an item under a stationary pointer.
        element.on_mouse_move(move |event, _, cx| {
            if event.pressed_button.is_none() && !cx.has_active_drag() {
                target.update(true, cx);
            }
        })
    }

    pub(crate) fn hover_changed(&self, entered: bool, cx: &mut App) {
        if !entered {
            self.update(false, cx);
        }
    }

    fn update(&self, entered: bool, cx: &mut App) {
        let _ = self.app.update(cx, |app, cx| {
            app.collection_artwork_intent(&self.id, entered, cx);
        });
    }
}
