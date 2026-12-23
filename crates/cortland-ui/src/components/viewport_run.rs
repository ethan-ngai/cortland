use gpui_kit::*;
use std::ops::Range;

/// Elements for a run, each with the slot that contains it, in paint order.
pub(crate) type RunContent = Vec<(usize, AnyElement)>;

/// Bounds of one slot in a run of equal-height rows.
pub(crate) fn slot_bounds(run: Bounds<Pixels>, slot: usize, pitch: Pixels) -> Bounds<Pixels> {
    Bounds::new(
        point(run.left(), run.top() + pitch * slot as f32),
        size(run.size.width, pitch),
    )
}

/// Reserves one layout slot for many equal-height rows. `build` receives the
/// rows near the clip, so clipped rows add extent and no other work.
///
/// Layout rounds each separate row and gap to device pixels. Pass a pitch rounded
/// the same way, including the gap, to keep the extent those rows would have had.
pub(crate) fn viewport_run(
    len: usize,
    pitch: Pixels,
    gap: Pixels,
    overscan: Pixels,
    build: impl FnOnce(Range<usize>, &mut Window, &mut App) -> RunContent + 'static,
) -> impl IntoElement {
    ViewportRun {
        len,
        pitch,
        gap,
        overscan,
        build: Some(build),
    }
}

struct ViewportRun<F> {
    len: usize,
    pitch: Pixels,
    gap: Pixels,
    overscan: Pixels,
    build: Option<F>,
}

/// Slots that intersect the open interval `top..bottom`, relative to the run.
fn nearby_slots(len: usize, pitch: Pixels, top: Pixels, bottom: Pixels) -> Range<usize> {
    if pitch <= Pixels::ZERO || bottom <= Pixels::ZERO {
        return 0..0;
    }
    let end = ((bottom / pitch).ceil() as usize).min(len);
    ((top / pitch).max(0.) as usize).min(end)..end
}

impl<F> Element for ViewportRun<F>
where
    F: FnOnce(Range<usize>, &mut Window, &mut App) -> RunContent + 'static,
{
    type RequestLayoutState = ();
    type PrepaintState = RunContent;

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        let style = Style {
            size: size(
                relative(1.).into(),
                (self.pitch * self.len as f32 - self.gap)
                    .max(Pixels::ZERO)
                    .into(),
            ),
            flex_shrink: 0.,
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> RunContent {
        let clip = window.content_mask().bounds.dilate(self.overscan);
        let nearby = if clip.intersects(&bounds) {
            nearby_slots(
                self.len,
                self.pitch,
                clip.top() - bounds.top(),
                clip.bottom() - bounds.top(),
            )
        } else {
            0..0
        };
        let mut content = self
            .build
            .take()
            .map_or_else(Vec::new, |build| build(nearby, window, cx));
        for (slot, element) in &mut content {
            let slot = slot_bounds(bounds, *slot, self.pitch);
            element.prepaint_as_root(
                slot.origin,
                slot.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
        }
        content
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        content: &mut RunContent,
        window: &mut Window,
        cx: &mut App,
    ) {
        for (_, element) in content {
            element.paint(window, cx);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::nearby_slots;
    use gpui_kit::px;

    #[test]
    fn a_run_builds_only_the_slots_near_the_clip() {
        let slots = |top, bottom| nearby_slots(10_000, px(56.), px(top), px(bottom));
        assert_eq!(slots(-300., 600.), 0..11);
        // Edges that only touch the clip stay out.
        assert_eq!(slots(56., 112.), 1..2);
        assert_eq!(slots(280_000., 280_861.), 5_000..5_016);
        assert_eq!(slots(559_900., 561_000.), 9_998..10_000);
        assert!(slots(-900., 0.).is_empty());
        assert!(slots(600_000., 601_000.).is_empty());
        assert!(nearby_slots(0, px(56.), px(0.), px(500.)).is_empty());
        assert!(nearby_slots(3, px(0.), px(0.), px(500.)).is_empty());
    }
}
