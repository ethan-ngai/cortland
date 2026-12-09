#![allow(unsafe_code)]

use objc2::{AnyThread, MainThreadMarker, rc::Retained, runtime::AnyObject};
use objc2_app_kit::{NSSharingServicePicker, NSView};
use objc2_foundation::{NSArray, NSPoint, NSRect, NSRectEdge, NSSize, NSString, NSURL};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[derive(Default)]
pub struct ShareSheet {
    picker: Option<Retained<NSSharingServicePicker>>,
}

impl ShareSheet {
    pub fn show(
        &mut self,
        link: &str,
        _title: &str,
        (x, y): (f64, f64),
        window: &impl HasWindowHandle,
    ) {
        let (Some(_), Ok(handle)) = (MainThreadMarker::new(), window.window_handle()) else {
            return;
        };
        let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
            return;
        };
        let Some(url) = NSURL::URLWithString(&NSString::from_str(link)) else {
            return;
        };
        // SAFETY: The borrowed AppKit handle keeps this NSView valid, and we are on the main thread.
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        let bounds = view.bounds();
        let (y, edge) = if view.isFlipped() {
            (y, NSRectEdge::MaxY)
        } else {
            (bounds.size.height - y, NSRectEdge::MinY)
        };
        let anchor = NSRect::new(
            NSPoint::new(bounds.origin.x + x, bounds.origin.y + y),
            NSSize::new(1., 1.),
        );
        let item: &AnyObject = &url;
        let items = NSArray::from_slice(&[item]);
        // SAFETY: NSURL conforms to NSPasteboardWriting.
        let picker = unsafe {
            NSSharingServicePicker::initWithItems(NSSharingServicePicker::alloc(), &items)
        };
        if let Some(previous) = self.picker.replace(picker.clone()) {
            previous.close();
        }
        picker.showRelativeToRect_ofView_preferredEdge(anchor, view, edge);
    }
}
