use gpui_kit::*;

/// A fixed-size, noninteractive subtree built only near the current paint clip.
pub(crate) fn viewport_visual(
    size: Pixels,
    build: impl FnOnce() -> AnyElement + 'static,
) -> impl IntoElement {
    ViewportVisual {
        size,
        build: Some(build),
    }
}

struct ViewportVisual<F> {
    size: Pixels,
    build: Option<F>,
}

impl<F: FnOnce() -> AnyElement + 'static> Element for ViewportVisual<F> {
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
            size: size(self.size.into(), self.size.into()),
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
        // Keep one artwork height beyond the clip to warm incoming scroll content.
        let nearby = window.content_mask().bounds.dilate(self.size);
        if !nearby.intersects(&bounds) {
            return None;
        }
        let build = self.build.take()?;
        let mut child = build();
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
