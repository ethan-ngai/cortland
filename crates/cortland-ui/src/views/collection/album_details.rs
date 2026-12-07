use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        destination_link::{DestinationLinkAction, destination_link},
        glass::icon,
        shelf::{Shelf, ShelfLayout},
        staggered_reveal::StaggeredReveal,
    },
    theme::{ALBUM_METADATA_SIZE, CortlandTheme, MUSIC_VIDEO_CARD_WIDTH, phonogram_font_family},
    views::{
        release_date::release_date_label,
        search::{ArtworkCaption, SearchHit, artwork_tile},
    },
};
use cortland_core::{AlbumDetails, AlbumListing, Collection, DiscoveryLink};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::rc::Rc;

enum AlbumShelf<'a> {
    OtherVersions(&'a [AlbumListing]),
    RelatedAlbums(&'a [AlbumListing]),
    AppearsOn(&'a [Collection]),
    MusicVideos(&'a [DiscoveryLink]),
}

impl AlbumShelf<'_> {
    fn metadata(&self) -> (&'static str, &'static str, usize) {
        match self {
            Self::OtherVersions(albums) => ("other-versions", "Other Versions", albums.len()),
            Self::RelatedAlbums(albums) => ("related-albums", "Related Albums", albums.len()),
            Self::AppearsOn(playlists) => ("appears-on", "Appears On", playlists.len()),
            Self::MusicVideos(videos) => ("related-videos", "Music Videos", videos.len()),
        }
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

pub(super) fn render(
    app: &CortlandApp,
    album: &Collection,
    ready: bool,
    width: f32,
    compact: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = app.theme();
    let discovery = app.album_discovery(&album.id).filter(|_| ready);

    window.with_id(format!("album-extras-{}", album.id), |window| {
        let footer_reveal = StaggeredReveal::sample(
            "footer".into(),
            usize::from(ready),
            theme.reduce_motion,
            window,
            cx,
        );
        let mut extras = div().min_w_0().flex_none().flex().flex_col();
        if ready {
            let opacity = footer_reveal.read(cx).opacity(0);
            extras = extras.child(footer(album, &theme, window, cx).opacity(opacity));
        }

        let shelves = [
            AlbumShelf::OtherVersions(discovery.map_or(&[], |data| &data.other_versions)),
            AlbumShelf::MusicVideos(discovery.map_or(&[], |data| &data.music_videos)),
            AlbumShelf::RelatedAlbums(discovery.map_or(&[], |data| &data.related_albums)),
            AlbumShelf::AppearsOn(discovery.map_or(&[], |data| &data.playlists)),
        ];
        for section in shelves {
            let (key, title, count) = section.metadata();
            let reveal = StaggeredReveal::sample(
                key.into(),
                usize::from(count > 0),
                theme.reduce_motion,
                window,
                cx,
            );
            if count == 0 {
                continue;
            }
            let layout = if matches!(section, AlbumShelf::MusicVideos(_)) {
                let width_limit = f32::from(MUSIC_VIDEO_CARD_WIDTH.to_pixels(window.rem_size()));
                ShelfLayout::editorial(width, 0., width_limit)
            } else {
                ShelfLayout::cards(width, 0., compact)
            };
            let (columns, collection_targets) = match section {
                AlbumShelf::AppearsOn(playlists) => playlists
                    .iter()
                    .map(|playlist| {
                        (
                            artwork_tile(
                                app,
                                key,
                                SearchHit::Collection(playlist),
                                px(layout.column_width),
                                ArtworkCaption::Creator,
                                window,
                                cx,
                            )
                            .into_any_element(),
                            Some(playlist.id.clone()),
                        )
                    })
                    .unzip(),
                AlbumShelf::MusicVideos(videos) => videos
                    .iter()
                    .map(|video| {
                        (
                            app.render_music_video_card(
                                format!("album-{}-video-{}", album.id, video.id),
                                video,
                                layout.column_width,
                                window,
                                cx,
                            ),
                            None,
                        )
                    })
                    .unzip(),
                AlbumShelf::OtherVersions(albums) | AlbumShelf::RelatedAlbums(albums) => {
                    let versions = matches!(section, AlbumShelf::OtherVersions(_));
                    albums
                        .iter()
                        .map(|item| {
                            let subtitle = if versions {
                                release_date_label(
                                    item.album.release_date.as_deref(),
                                    item.album.release_year,
                                )
                            } else {
                                Some(item.album.subtitle.clone()).filter(|name| !name.is_empty())
                            };
                            (
                                artwork_tile(
                                    app,
                                    key,
                                    SearchHit::Collection(&item.album),
                                    px(layout.column_width),
                                    ArtworkCaption::Custom {
                                        subtitle,
                                        explicit: item.explicit,
                                    },
                                    window,
                                    cx,
                                )
                                .into_any_element(),
                                Some(item.album.id.clone()),
                            )
                        })
                        .unzip()
                }
            };
            let shelf = Shelf {
                id: format!("album-{}-{key}", album.id).into(),
                title: title.into(),
                layout,
                columns,
                collection_targets,
            }
            .render_optional(
                theme,
                app.displayed_ambient_stops(),
                None::<ClickHandler>,
                window,
                cx,
            )
            .mt_6()
            .flex_none()
            .opacity(reveal.read(cx).opacity(0));
            extras = extras.child(shelf);
        }
        extras
    })
}

fn footer(album: &Collection, theme: &CortlandTheme, window: &Window, cx: &App) -> Div {
    let details = album.album_details.as_deref();
    div()
        .pt_4()
        .flex()
        .flex_col()
        .min_w_0()
        .text_size(ALBUM_METADATA_SIZE)
        .line_height(relative(1.23))
        .text_color(theme.text_muted)
        .when(
            details.is_some_and(|details| details.digital_master),
            |footer| {
                footer.child(
                    div()
                        .mb_3()
                        .flex()
                        .items_center()
                        .gap_1()
                        .child(icon(
                            CortlandIcon::AppleDigitalMaster,
                            ALBUM_METADATA_SIZE.to_pixels(window.rem_size()),
                            theme.text_muted,
                        ))
                        .child("Apple Digital Master"),
                )
            },
        )
        .children(release_date_label(
            album.release_date.as_deref(),
            album.release_year,
        ))
        .child(super::collection_summary(&album.tracks))
        .children(details.and_then(|details| copyright(details, cx)))
}

fn copyright(details: &AlbumDetails, cx: &App) -> Option<Div> {
    let notice = details.copyright.as_ref()?;
    if !notice.contains('℗') {
        return Some(div().child(notice.clone()));
    }
    let symbols = notice
        .match_indices('℗')
        .map(|(start, symbol)| start..start + symbol.len());
    let family = phonogram_font_family(cx.text_system());
    // Split these glyphs into their own runs so they inherit the line's size and color.
    let text = StyledText::new(notice.clone())
        .with_highlights(
            symbols
                .clone()
                .map(|range| (range, HighlightStyle::default())),
        )
        .with_font_family_overrides(symbols.map(|range| (range, family.into())));
    Some(div().child(text))
}

pub(super) fn catalog_metadata(
    details: &AlbumDetails,
    interactive: bool,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let label = details.record_label.as_ref().map(|name| {
        let target = details
            .record_label_url
            .as_deref()
            .filter(|_| interactive)
            .map(|url| external_link(url, format!("Open {name} in Apple Music")));
        destination_link(
            "record-label",
            div().child(name.clone()),
            target,
            theme,
            window,
            cx,
        )
    });
    let share = details.url.as_deref().map(|url| {
        destination_link(
            "album-apple-music",
            div().child("Open in Apple Music"),
            interactive.then(|| external_link(url, "Open in Apple Music".into())),
            theme,
            window,
            cx,
        )
    });
    div()
        .flex()
        .flex_col()
        .items_start()
        .text_size(rems(0.71875))
        .text_color(theme.text_secondary)
        .children(copyright(details, cx))
        .children(label)
        .when(details.complete == Some(false), |metadata| {
            metadata.child("Incomplete album")
        })
        .when_some(details.upc.as_ref(), |metadata, upc| {
            metadata.child(format!("UPC {upc}"))
        })
        .children(share)
}

fn external_link(url: &str, label: String) -> (DestinationLinkAction, String) {
    let url = url.to_owned();
    (Rc::new(move |_, _, cx| cx.open_url(&url)), label)
}
