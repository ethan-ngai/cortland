use crate::theme::{AppearanceMode, CortlandTheme};
use cortland_core::ArtworkPalette;
use gpui_kit::*;

pub struct CortlandApp {
    theme: CortlandTheme,
}

impl CortlandApp {
    pub fn new() -> Self {
        Self {
            theme: CortlandTheme::from_palette(AppearanceMode::Dark, ArtworkPalette::default()),
        }
    }
}

impl Default for CortlandApp {
    fn default() -> Self {
        Self::new()
    }
}

impl Render for CortlandApp {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let theme = self.theme;

        div()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .bg(theme.background)
            .text_color(theme.text_primary)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_6()
                    .py_4()
                    .rounded_2xl()
                    .bg(theme.glass_surface)
                    .border_1()
                    .border_color(theme.glass_border)
                    .child(
                        div()
                            .text_xl()
                            .font_weight(FontWeight::BOLD)
                            .child("Cortland"),
                    )
                    .child(
                        div()
                            .text_sm()
                            .text_color(theme.text_secondary)
                            .child("Atmospheric Liquid Glass workspace initialized."),
                    ),
            )
    }
}
