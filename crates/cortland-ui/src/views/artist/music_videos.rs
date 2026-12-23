use super::single_line;
use crate::{
    app::{CortlandApp, StageView},
    components::{
        artwork_tile::{ARTWORK_TILE_GAP, TileCaptionStyle},
        section_viewport::{GridRow, SectionKey, SectionViewport},
        shelf::{Shelf, ShelfLayout},
    },
    theme::MUSIC_VIDEO_CARD_WIDTH,
};
use cortland_core::{Artist, DiscoveryLink};
use gpui_kit::*;

fn music_video_section(
    artist: &Artist,
    stage: StageView,
) -> Option<(&'static str, &[DiscoveryLink])> {
    match stage {
        StageView::TopMusicVideos => Some(("top-music-videos", &artist.related.top_music_videos)),
        StageView::FeaturedMusicVideos => Some((
            "featured-music-videos",
            &artist.related.featured_music_videos,
        )),
        _ => None,
    }
}

pub(super) fn render_music_video_shelf(
    app: &CortlandApp,
    artist: &Artist,
    stage: StageView,
    (width, inset): (f32, f32),
    viewport: &SectionViewport,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Option<Div> {
    let (key, videos) = music_video_section(artist, stage)?;
    let visible = !videos.is_empty();
    let theme = app.theme();
    let id = SharedString::from(format!("artist-{}-{key}", artist.id));
    let opacity = super::shelf_opacity(&id, visible, theme, window, cx);
    visible.then(|| {
        let mut layout = ShelfLayout::cards(width, inset, false);
        let max_card_width = f32::from(MUSIC_VIDEO_CARD_WIDTH.to_pixels(window.rem_size()));
        layout.column_width = max_card_width.min((width - 2. * inset).max(1.));
        let card_width = layout.column_width;
        viewport
            .shelf(
                &id,
                SectionKey::cards(&layout, window),
                window,
                cx,
                |window, cx| {
                    Shelf::render_lazy_optional(
                        id.clone(),
                        music_video_title(stage).into(),
                        layout,
                        videos.len(),
                        |index, window, cx| {
                            app.render_music_video_card(
                                format!("{id}:{index}"),
                                &videos[index],
                                card_width,
                                window,
                                cx,
                            )
                        },
                        theme,
                        app.displayed_ambient_stops(),
                        Some(cx.listener(move |this, _, _, cx| this.open_section(stage, cx))),
                        window,
                        cx,
                    )
                },
            )
            .opacity(opacity)
    })
}

pub(super) fn music_video_title(stage: StageView) -> &'static str {
    match stage {
        StageView::TopMusicVideos => "Top Music Videos",
        StageView::FeaturedMusicVideos => "Featured Music Videos",
        _ => unreachable!("music video title requires a music video stage"),
    }
}

pub(super) fn render_music_video_grid(
    app: &CortlandApp,
    artist: &Artist,
    stage: StageView,
    viewport: &SectionViewport,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let Some((key, videos)) = music_video_section(artist, stage) else {
        return div();
    };
    let rem = window.rem_size();
    let inset = rems(1.25).to_pixels(rem);
    let available_width = app.viewport_metrics(window).stage_w - 2. * f32::from(inset);
    let card_width = f32::from(MUSIC_VIDEO_CARD_WIDTH.to_pixels(rem)).min(available_width.max(1.));
    let artwork =
        px(CortlandApp::music_video_artwork_height(card_width)) + ARTWORK_TILE_GAP.to_pixels(rem);
    let captions = [false, true].map(|subtitle| TileCaptionStyle::Browse.height(subtitle, window));
    viewport.grid(
        key,
        videos.len(),
        (px(available_width), px(card_width), rems(1.).to_pixels(rem)),
        (super::SECTION_CONTENT_TOP.to_pixels(rem), |row| {
            let row = &videos[row];
            let one_line = row.iter().all(|video| {
                single_line(&video.title) && video.subtitle.as_deref().is_none_or(single_line)
            });
            let has_subtitle = row.iter().any(|video| {
                video
                    .subtitle
                    .as_deref()
                    .is_some_and(|text| !text.is_empty())
            });
            GridRow {
                height: one_line.then(|| artwork + captions[usize::from(has_subtitle)]),
                tab_stops: true,
            }
        }),
        window,
        cx,
        |index, window, cx| {
            div()
                .w(px(card_width))
                .child(app.render_music_video_card(
                    format!("artist-{}-{key}-grid:{index}", artist.id),
                    &videos[index],
                    card_width,
                    window,
                    cx,
                ))
                .into_any_element()
        },
    )
}
