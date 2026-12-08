use gpui_kit::*;

/// A fixed-size, noninteractive subtree built only near the current paint clip.
pub(crate) fn viewport_visual(
    side: Pixels,
    build: impl FnOnce() -> AnyElement + 'static,
) -> impl IntoElement {
    viewport_element(size(side.into(), side.into()), move |bounds, window, _| {
        // Keep one artwork height beyond the clip to warm incoming scroll content.
        let nearby = window.content_mask().bounds.dilate(side);
        nearby.intersects(&bounds).then(build)
    })
}

/// Reserves a layout slot before deciding whether to build its child at prepaint.
pub(crate) fn viewport_element(
    size: Size<Length>,
    build: impl FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<AnyElement> + 'static,
) -> impl IntoElement {
    ViewportElement {
        size,
        build: Some(build),
    }
}

struct ViewportElement<F> {
    size: Size<Length>,
    build: Option<F>,
}

impl<F> Element for ViewportElement<F>
where
    F: FnOnce(Bounds<Pixels>, &mut Window, &mut App) -> Option<AnyElement> + 'static,
{
    type RequestLayoutState = ();
    type PrepaintState = Option<AnyElement>;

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
            size: self.size,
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
    ) -> Option<AnyElement> {
        let build = self.build.take()?;
        let mut child = build(bounds, window, cx)?;
        child.prepaint_as_root(
            bounds.origin,
            bounds.size.map(AvailableSpace::Definite),
            window,
            cx,
        );
        Some(child)
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        child: &mut Option<AnyElement>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(child) = child {
            child.paint(window, cx);
        }
    }
}
