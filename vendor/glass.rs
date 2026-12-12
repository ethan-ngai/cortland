//! Shared draw ordering and snapshot bounds for Cortland's desktop renderers.
use gpui::{Quad, ScaledPixels};
use std::ops::Range;

#[path = "glass_angle.rs"]
mod glass_angle;
pub(crate) use glass_angle::angle;

// Ordinary geometry must land before the snapshot, and overlapping lenses
// must see earlier lenses. Adjacent bands of one edge share a snapshot.
pub(crate) fn runs(
    quads: &[Quad],
    mut range: Range<usize>,
) -> impl Iterator<Item = (Range<usize>, bool)> {
    std::iter::from_fn(move || {
        let start = range.next()?;
        let first = &quads[start];
        let glass = angle(first).is_some();
        while !range.is_empty() {
            let next = &quads[range.start];
            if angle(next).is_some() != glass || (glass && next.order != first.order) {
                break;
            }
            range.start += 1;
        }
        Some((start..range.start, glass))
    })
}

pub(crate) fn region(quads: &[Quad], width: u32, height: u32) -> Option<[u32; 4]> {
    let bounds = quads
        .iter()
        .filter_map(|quad| {
            let clipped = quad.bounds.intersect(&quad.content_mask.bounds);
            // The bevel is at most 50px deep, with at most 2.04x displacement.
            // Include the blur taps. Scroll edges also sample the outer gutter.
            let edge = (-7338.0..=-7335.0).contains(&angle(quad)?);
            (!clipped.is_empty()).then(|| {
                if edge {
                    quad.bounds.dilate(ScaledPixels(12.))
                } else {
                    clipped.dilate(ScaledPixels(128.))
                }
            })
        })
        .reduce(|a, b| a.union(&b))?;
    let x = bounds.left().0.floor() as u32;
    let y = bounds.top().0.floor() as u32;
    let right = (bounds.right().0.ceil() as u32).min(width);
    let bottom = (bounds.bottom().0.ceil() as u32).min(height);
    (x < right && y < bottom).then_some([x, y, right, bottom])
}
