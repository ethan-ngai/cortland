use crate::theme::{
    CortlandTheme, SONG_ROW_EXPLICIT_RADIUS, SONG_ROW_EXPLICIT_SIZE, SONG_ROW_EXPLICIT_TEXT_SIZE,
    SONG_ROW_SUBTITLE_SIZE, SONG_ROW_TEXT_LINE_HEIGHT, SONG_ROW_TEXT_TOP_PADDING,
    SONG_ROW_TITLE_SIZE,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

pub(crate) struct SongRowText {
    pub title: SharedString,
    pub title_weight: FontWeight,
    pub title_color: Hsla,
    pub explicit: bool,
    pub title_accessory: Option<Div>,
    pub subtitle: Option<AnyElement>,
}

impl SongRowText {
    pub fn into_div(self, theme: &CortlandTheme) -> Div {
        let has_subtitle = self.subtitle.is_some();
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .items_start()
            // In a centered row, top padding shifts the text by half its value.
            .when(has_subtitle, |text| text.pt(rems(SONG_ROW_TEXT_TOP_PADDING)))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_1p5()
                    .min_w_0()
                    .max_w_full()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(rems(SONG_ROW_TITLE_SIZE))
                            .when(has_subtitle, |title| {
                                title.line_height(relative(SONG_ROW_TEXT_LINE_HEIGHT))
                            })
                            .font_weight(self.title_weight)
                            .text_color(self.title_color)
                            .child(self.title),
                    )
                    .when(self.explicit, |title| {
                        title.child(
                            div()
                                .flex_none()
                                .size(rems(SONG_ROW_EXPLICIT_SIZE))
                                .rounded(rems(SONG_ROW_EXPLICIT_RADIUS))
                                .bg(theme.explicit_badge_bg)
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_size(rems(SONG_ROW_EXPLICIT_TEXT_SIZE))
                                .line_height(rems(SONG_ROW_EXPLICIT_TEXT_SIZE))
                                .font_weight(FontWeight::BOLD)
                                .text_color(theme.explicit_badge_fg)
                                .child("E"),
                        )
                    })
                    .when_some(self.title_accessory, |title, accessory| title.child(accessory)),
            )
            .when_some(self.subtitle, |text, subtitle| text.child(subtitle))
    }
}

pub(crate) fn song_row_subtitle(text: impl Into<SharedString>, theme: &CortlandTheme) -> Div {
    div()
        .min_w_0()
        .max_w_full()
        .truncate()
        .text_size(rems(SONG_ROW_SUBTITLE_SIZE))
        .line_height(relative(SONG_ROW_TEXT_LINE_HEIGHT))
        .text_color(theme.text_secondary)
        .child(text.into())
}
