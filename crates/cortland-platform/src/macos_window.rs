#![allow(unsafe_code)]

use objc2::MainThreadMarker;
use objc2_app_kit::{NSFloatingWindowLevel, NSView, NSWindow};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn with_window(window: &impl HasWindowHandle, apply: impl FnOnce(&NSWindow)) {
    let (Some(_), Ok(handle)) = (MainThreadMarker::new(), window.window_handle()) else {
        return;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: The borrowed AppKit handle keeps the NSView valid on the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    if let Some(window) = view.window() {
        apply(&window);
    }
}

pub fn enable_mouse_move_events(window: &impl HasWindowHandle) {
    with_window(window, |window| window.setAcceptsMouseMovedEvents(true));
}

/// GPUI's floating NSPanel hides on app deactivation and is excluded from its
/// active-window lookup. Keep a normal key window at the floating level instead.
pub fn float_window(window: &impl HasWindowHandle) {
    with_window(window, |window| window.setLevel(NSFloatingWindowLevel));
}
