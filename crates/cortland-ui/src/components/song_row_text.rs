use crate::{
    components::explicit_badge::explicit_badge,
    theme::{
        CortlandTheme, EXPLICIT_BADGE_GAP, SONG_ROW_SUBTITLE_SIZE, SONG_ROW_TEXT_LINE_HEIGHT,
        SONG_ROW_TEXT_TOP_PADDING, SONG_ROW_TITLE_SIZE,
    },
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
    pub(crate) fn two_line_height(window: &Window) -> Pixels {
        let rem = window.rem_size();
        let line_height =
            |size| window.pixel_snap(rems(size * SONG_ROW_TEXT_LINE_HEIGHT).to_pixels(rem));
        rems(SONG_ROW_TEXT_TOP_PADDING).to_pixels(rem)
            + line_height(SONG_ROW_TITLE_SIZE)
            + line_height(SONG_ROW_SUBTITLE_SIZE)
    }

    pub fn into_div(self, theme: &CortlandTheme) -> Div {
        self.into_div_scaled(theme, 1.)
    }

    pub(crate) fn into_div_scaled(self, theme: &CortlandTheme, text_scale: f32) -> Div {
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
                    .gap(EXPLICIT_BADGE_GAP)
                    .min_w_0()
                    .max_w_full()
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .text_size(rems(SONG_ROW_TITLE_SIZE * text_scale))
                            .when(has_subtitle, |title| {
                                title.line_height(relative(SONG_ROW_TEXT_LINE_HEIGHT))
                            })
                            .font_weight(self.title_weight)
                            .text_color(self.title_color)
                            .child(self.title),
                    )
                    .when(self.explicit, |title| title.child(explicit_badge(*theme)))
                    .when_some(self.title_accessory, |title, accessory| title.child(accessory)),
            )
            .when_some(self.subtitle, |text, subtitle| text.child(subtitle))
    }
}

pub(crate) fn song_row_subtitle(text: impl Into<SharedString>, theme: &CortlandTheme) -> Div {
    style_song_row_subtitle(div().truncate().child(text.into()), theme)
}

pub(crate) fn style_song_row_subtitle(content: Div, theme: &CortlandTheme) -> Div {
    content
        .min_w_0()
        .max_w_full()
        .text_size(rems(SONG_ROW_SUBTITLE_SIZE))
        .line_height(relative(SONG_ROW_TEXT_LINE_HEIGHT))
        .text_color(theme.text_secondary)
}
