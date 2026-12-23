use gpui_kit::*;

/// A fixed-size, noninteractive subtree built only near the current paint clip.
pub(crate) fn viewport_visual(
    side: Pixels,
    build: impl FnOnce() -> AnyElement + 'static,
) -> impl IntoElement {
    viewport_elements(size(side.into(), side.into()), move |bounds, window, _| {
        // Keep one artwork height beyond the clip to warm incoming scroll content.
        let nearby = window.content_mask().bounds.dilate(side);
        [nearby.intersects(&bounds).then(build)]
    })
}

/// Reserves a layout slot before deciding which children to build at prepaint.
pub(crate) fn viewport_elements<const N: usize>(
    size: Size<Length>,
    build: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> [Option<AnyElement>; N] + 'static,
) -> impl IntoElement {
    viewport_element_with_style(
        move || Style {
            size,
            flex_shrink: 0.,
            ..Default::default()
        },
        build,
    )
}

pub(crate) fn viewport_element_with_style<const N: usize>(
    style: impl Fn() -> Style + 'static,
    build: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> [Option<AnyElement>; N] + 'static,
) -> impl IntoElement {
    ViewportElement {
        style,
        build: Some(build),
    }
}

struct ViewportElement<S, F> {
    style: S,
    build: Option<F>,
}

impl<S, F, const N: usize> Element for ViewportElement<S, F>
where
    S: Fn() -> Style + 'static,
    F: FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> [Option<AnyElement>; N] + 'static,
{
    type RequestLayoutState = ();
    type PrepaintState = [Option<AnyElement>; N];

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
        (window.request_layout((self.style)(), [], cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let mut children = self.build.take().map_or_else(
            || std::array::from_fn(|_| None),
            |build| build(bounds, window, cx),
        );
        for child in children.iter_mut().flatten() {
            child.prepaint_as_root(
                bounds.origin,
                bounds.size.map(AvailableSpace::Definite),
                window,
                cx,
            );
        }
        children
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        children: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        for child in children.iter_mut().flatten() {
            child.paint(window, cx);
        }
    }
}

#[derive(Default)]
pub(crate) struct OffscreenGap {
    first: Option<usize>,
    end: usize,
}

impl OffscreenGap {
    pub(crate) fn visit(&mut self, clipped: std::ops::Range<usize>) {
        if !clipped.is_empty() {
            self.first.get_or_insert(clipped.start);
            self.end = clipped.end;
        }
    }

    pub(crate) fn close(&mut self) -> Option<std::ops::Range<usize>> {
        let gap = std::mem::take(self);
        Some(gap.first?..gap.end)
    }
}
