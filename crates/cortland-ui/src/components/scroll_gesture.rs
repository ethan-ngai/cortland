use gpui_kit::{Axis, Pixels, Point};
use std::time::Duration;

pub(super) const SCROLL_GESTURE_GAP: Duration = Duration::from_millis(150);

pub(super) fn dominant_axis(delta: Point<Pixels>) -> Option<Axis> {
    (delta != Point::default()).then(|| {
        if delta.x.abs() > delta.y.abs() {
            Axis::Horizontal
        } else {
            Axis::Vertical
        }
    })
}
