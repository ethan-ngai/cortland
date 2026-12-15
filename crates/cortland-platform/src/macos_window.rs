#![allow(unsafe_code)]

use objc2::MainThreadMarker;
use objc2_app_kit::{NSFloatingWindowLevel, NSNormalWindowLevel, NSView, NSWindow};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

fn with_view(window: &impl HasWindowHandle, apply: impl FnOnce(&NSView) -> bool) -> bool {
    let (Some(_), Ok(handle)) = (MainThreadMarker::new(), window.window_handle()) else {
        return false;
    };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return false;
    };
    // SAFETY: The borrowed AppKit handle keeps the NSView valid on the main thread.
    let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
    apply(view)
}

fn with_window(window: &impl HasWindowHandle, apply: impl FnOnce(&NSWindow)) -> bool {
    with_view(window, |view| {
        let Some(window) = view.window() else {
            return false;
        };
        apply(&window);
        true
    })
}

/// Keep the last drawable at its original scale while AppKit waits for the
/// next Metal frame during a resize. Only the bottom edge should move.
pub fn anchor_resize_to_top_left(window: &impl HasWindowHandle) {
    with_view(window, |view| {
        view.setLayerContentsPlacement(objc2_app_kit::NSViewLayerContentsPlacement::TopLeft);
        true
    });
}

pub fn enable_mouse_move_events(window: &impl HasWindowHandle) {
    with_window(window, |window| window.setAcceptsMouseMovedEvents(true));
}

/// GPUI's floating NSPanel hides on app deactivation and is excluded from its
/// active-window lookup. Keep a normal key window at the floating level instead.
pub fn set_pinned(window: &impl HasWindowHandle, pinned: bool) -> bool {
    with_window(window, |window| {
        window.setLevel(if pinned {
            NSFloatingWindowLevel
        } else {
            NSNormalWindowLevel
        })
    })
}

/// AppKit grows a window down from its top edge. Keep the expanded content
/// above the Dock, including on displays with a nonzero screen origin.
pub fn make_room_below(window: &impl HasWindowHandle, extra_height: f64) {
    with_window(window, |window| {
        let Some(screen) = window.screen() else {
            return;
        };
        let visible = screen.visibleFrame();
        let frame = window.frame();
        let mut origin = frame.origin;
        let minimum = visible.origin.y + extra_height.min(visible.size.height - frame.size.height);
        if origin.y < minimum {
            origin.y = minimum;
            window.setFrameOrigin(origin);
        }
    });
}

/// Track the original grab point in screen coordinates, even when a quick
/// drag takes the cursor outside the window between consecutive events.
pub fn move_under_pointer(window: &impl HasWindowHandle, x: f64, y: f64) {
    with_window(window, |window| {
        let pointer = objc2_app_kit::NSEvent::mouseLocation();
        let mut frame = window.frame();
        frame.origin.x = pointer.x - x;
        frame.origin.y = pointer.y + y - frame.size.height;
        window.setFrameOrigin(frame.origin);
    });
}

/// Apply the limits to the native drag itself, including during live resize.
pub fn set_content_limits(window: &impl HasWindowHandle, min: (f64, f64), max: (f64, f64)) {
    with_window(window, |window| {
        let mut lower = window.contentMinSize();
        let mut upper = window.contentMaxSize();
        (lower.width, lower.height) = min;
        (upper.width, upper.height) = max;
        // Widen the range first so disjoint compact and expanded bounds
        // remain valid even when Reduce Motion skips the transition.
        if lower.height > window.contentMaxSize().height {
            window.setContentMaxSize(upper);
            window.setContentMinSize(lower);
        } else {
            window.setContentMinSize(lower);
            window.setContentMaxSize(upper);
        }
    });
}

pub fn set_window_alpha(window: &impl HasWindowHandle, opacity: f32) {
    with_window(window, |window| {
        if window.alphaValue() != f64::from(opacity) {
            window.setAlphaValue(opacity.into());
        }
    });
}
