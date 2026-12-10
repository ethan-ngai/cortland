#![allow(unsafe_code)]

use objc2::MainThreadMarker;
use objc2_app_kit::NSView;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

pub fn enable_mouse_move_events(window: &impl HasWindowHandle) {
    let (Some(_), Ok(handle)) = (MainThreadMarker::new(), window.window_handle()) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: The borrowed AppKit handle keeps the NSView valid on the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    if let Some(window) = view.window() {
        window.setAcceptsMouseMovedEvents(true);
    }
}
