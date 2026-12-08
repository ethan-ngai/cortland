use crate::app::CortlandApp;
use gpui_kit::*;
use std::sync::Arc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ArtworkDestination {
    Collection,
    Artist,
}

#[derive(Clone)]
pub(crate) struct ArtworkIntentTarget {
    app: WeakEntity<CortlandApp>,
    id: Arc<str>,
    destination: ArtworkDestination,
}

impl ArtworkIntentTarget {
    pub(crate) fn new(app: WeakEntity<CortlandApp>, id: &str) -> Self {
        Self {
            app,
            id: id.into(),
            destination: ArtworkDestination::Collection,
        }
    }

    pub(crate) fn artist(app: WeakEntity<CortlandApp>, id: &str) -> Self {
        Self {
            app,
            id: id.into(),
            destination: ArtworkDestination::Artist,
        }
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
            app.artwork_intent(self.destination, &self.id, entered, cx);
        });
    }
}
