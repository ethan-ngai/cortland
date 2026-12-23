use super::{
    destination_link::{DestinationLinkAction, destination_link},
    explicit_badge::title_with_explicit_badge,
};
use crate::{
    app::CortlandApp,
    theme::{
        BROWSE_COVER_CAPTION_GAP, BROWSE_COVER_SUBTITLE_SIZE, BROWSE_COVER_TITLE_SIZE,
        CortlandTheme, display_font,
    },
};
use cortland_core::{Collection, CollectionKind};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::rc::Rc;

pub(crate) const ARTWORK_TILE_PADDING: Rems = rems(0.5);
pub(crate) const ARTWORK_TILE_GAP: Rems = rems(0.5);
pub(crate) const CATALOG_TITLE_SIZE: Rems = rems(0.875);
pub(crate) const CATALOG_SUBTITLE_SIZE: Rems = rems(0.75);
pub(crate) const CATALOG_CAPTION_GAP: Rems = rems(0.125);

pub(crate) enum ArtworkTileLayout {
    Shelf,
    Catalog,
    Row,
}

impl ArtworkTileLayout {
    pub(crate) fn render(
        self,
        artwork: impl IntoElement,
        caption: impl IntoElement,
        theme: &CortlandTheme,
    ) -> Div {
        let tile = div().min_w_0().flex();
        match self {
            Self::Shelf => tile.w_full().flex_col().gap_2(),
            Self::Catalog => tile
                .flex_col()
                .p(ARTWORK_TILE_PADDING)
                .gap(ARTWORK_TILE_GAP),
            Self::Row => tile
                .w_full()
                .items_center()
                .gap_3()
                .pb_2()
                .border_b_1()
                .border_color(theme.row_divider),
        }
        .child(artwork)
        .child(caption)
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TileCaptionStyle {
    Catalog,
    Compact,
    Browse,
    Feature,
    ArtistRelease,
}

impl TileCaptionStyle {
    fn title_size(self) -> Option<Rems> {
        match self {
            Self::Catalog => Some(CATALOG_TITLE_SIZE),
            Self::Compact => Some(BROWSE_COVER_TITLE_SIZE),
            Self::Browse => None,
            Self::Feature => Some(rems(1.25)),
            Self::ArtistRelease => Some(rems(13. / 16.)),
        }
    }

    pub(crate) fn subtitle_size(self) -> Rems {
        match self {
            Self::Catalog | Self::ArtistRelease => CATALOG_SUBTITLE_SIZE,
            Self::Compact => BROWSE_COVER_SUBTITLE_SIZE,
            Self::Browse | Self::Feature => rems(0.875),
        }
    }

    fn gap(self) -> Rems {
        match self {
            Self::Catalog | Self::ArtistRelease => CATALOG_CAPTION_GAP,
            Self::Compact => BROWSE_COVER_CAPTION_GAP,
            Self::Browse | Self::Feature => rems(0.125),
        }
    }

    /// Height of a caption with a single-line title and an optional single-line subtitle.
    pub(crate) fn height(self, subtitle: bool, window: &Window) -> Pixels {
        let rem = window.rem_size();
        let mut style = window.text_style();
        if let Some(size) = self.title_size() {
            style.font_size = size.into();
        }
        let title = style.line_height_in_pixels(rem);
        if !subtitle {
            return title;
        }
        style.font_size = self.subtitle_size().into();
        title + self.gap().to_pixels(rem) + style.line_height_in_pixels(rem)
    }
}

pub(crate) struct TileCaption<'a> {
    pub title: &'a str,
    pub explicit: bool,
    pub style: TileCaptionStyle,
    pub heading: Option<&'a str>,
    pub subtitle: Option<Div>,
    pub description: Option<&'a str>,
}

impl TileCaption<'_> {
    pub(crate) fn render(self, theme: &CortlandTheme) -> Div {
        self.render_with_accessory(theme, None)
    }

    pub(crate) fn render_with_accessory(
        self,
        theme: &CortlandTheme,
        accessory: Option<Div>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .min_w_0()
            .w_full()
            .gap(self.style.gap())
            .children(self.heading.map(|heading| {
                div()
                    .text_xs()
                    .text_color(theme.accent_text)
                    .truncate()
                    .child(heading.to_owned())
            }))
            .child(
                title_with_explicit_badge(
                    div()
                        .font_weight(FontWeight::MEDIUM)
                        .truncate()
                        .child(self.title.to_owned())
                        .when_some(self.style.title_size(), |title, size| title.text_size(size))
                        .when(matches!(self.style, TileCaptionStyle::Feature), |title| {
                            title.font(display_font())
                        }),
                    self.explicit,
                    *theme,
                )
                .children(accessory),
            )
            .children(self.subtitle)
            .children(self.description.map(|description| {
                Self::plain_subtitle(description.to_owned(), rems(0.875), theme)
            }))
    }

    pub(crate) fn plain_subtitle(text: String, size: Rems, theme: &CortlandTheme) -> Div {
        div()
            .truncate()
            .text_size(size)
            .text_color(theme.text_secondary)
            .child(text)
    }
}

pub(crate) fn artwork_subtitle_id(key: &str) -> ElementId {
    format!("{key}:subtitle").into()
}

pub(crate) fn has_album_artist_subtitle(album: &Collection) -> bool {
    album.kind == CollectionKind::Album && !album.subtitle.trim().is_empty()
}

pub(crate) fn album_subtitle_destination(
    app: &CortlandApp,
    album: &Collection,
) -> Option<Option<String>> {
    if !has_album_artist_subtitle(album) {
        return None;
    }
    app.artist_id_for(album)
        .filter(|id| !id.is_empty())
        .map(Some)
        .or_else(|| app.is_live().then_some(None))
}

pub(crate) fn album_subtitle_action(
    album: &Collection,
    id: Option<String>,
    cx: &Context<CortlandApp>,
) -> (DestinationLinkAction, String) {
    let name = album.subtitle.clone();
    let label = format!("Open artist {name}");
    let action = cx.listener(move |app, _, _, cx| app.open_artist_credit(id.as_deref(), &name, cx));
    (Rc::new(action), label)
}

pub(crate) fn artwork_subtitle(
    key: &str,
    text: String,
    prefix: Option<&str>,
    text_size: Rems,
    target: (DestinationLinkAction, String),
    theme: &CortlandTheme,
    (window, cx): (&mut Window, &mut App),
) -> Div {
    let content = div().truncate().child(text);
    div()
        .flex()
        .min_w_0()
        .text_size(text_size)
        .text_color(theme.text_secondary)
        .children(prefix.map(|prefix| div().flex_none().child(format!("{prefix} ·\u{a0}"))))
        .child(destination_link(
            artwork_subtitle_id(key),
            content,
            Some(target),
            theme,
            window,
            cx,
        ))
}
