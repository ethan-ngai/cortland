use super::*;
use crate::{
    components::scroll_edge_blur::vertical_scroll_viewport,
    theme::{BROWSE_PAGE_TITLE_SIZE, STAGE_SCROLL_EDGE_LENGTHS, browse_page_inset, display_font},
};

impl CortlandApp {
    pub(super) fn browse_page(
        &self,
        title: impl Into<SharedString>,
        content: AnyElement,
        window: &mut Window,
    ) -> AnyElement {
        let inset = browse_page_inset(self.viewport_metrics(window).stage_w);
        self.browse_page_full_width(
            title,
            div().px(inset).child(content).into_any_element(),
            window,
        )
    }

    pub(super) fn browse_page_full_width(
        &self,
        title: impl Into<SharedString>,
        content: AnyElement,
        window: &mut Window,
    ) -> AnyElement {
        let inset = browse_page_inset(self.viewport_metrics(window).stage_w);
        let page = div()
            .id("browse-stage")
            .size_full()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .pt_16()
            .pb_24()
            .flex()
            .flex_col()
            .gap_6()
            .child(
                div()
                    .flex_none()
                    .px(inset)
                    .font(display_font())
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(BROWSE_PAGE_TITLE_SIZE)
                    .child(title.into()),
            )
            .child(content);

        vertical_scroll_viewport(
            page,
            self.stage_scroll(),
            self.displayed_ambient_stops(),
            STAGE_SCROLL_EDGE_LENGTHS,
        )
        .size_full()
        .into_any_element()
    }
}
