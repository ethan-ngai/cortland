use crate::{
    app::{CortlandApp, StageView},
    components::shelf::{Shelf, ShelfLayout},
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
    width: f32,
    inset: f32,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Option<Div> {
    let (key, videos) = music_video_section(artist, stage)?;
    let visible = !videos.is_empty();
    let theme = app.theme();
    let id = format!("artist-{}-{key}", artist.id);
    let opacity = super::shelf_opacity(&id, visible, theme, window, cx);
    visible.then(|| {
        let mut layout = ShelfLayout::cards(width, inset, false);
        let max_card_width = f32::from(MUSIC_VIDEO_CARD_WIDTH.to_pixels(window.rem_size()));
        layout.column_width = max_card_width.min((width - 2. * inset).max(1.));
        let columns = videos
            .iter()
            .enumerate()
            .map(|(index, video)| {
                app.render_music_video_card(
                    format!("{id}:{index}"),
                    video,
                    layout.column_width,
                    window,
                    cx,
                )
            })
            .collect();
        Shelf {
            id: id.into(),
            title: music_video_title(stage).into(),
            layout,
            columns,
            collection_targets: Vec::new(),
        }
        .render(
            theme,
            app.displayed_ambient_stops(),
            cx.listener(move |this, _, _, cx| this.open_section(stage, cx)),
            window,
            cx,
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
    div()
        .flex()
        .flex_wrap()
        .gap_4()
        .children(videos.iter().enumerate().map(|(index, video)| {
            div().w(px(card_width)).child(app.render_music_video_card(
                format!("artist-{}-{key}-grid:{index}", artist.id),
                video,
                card_width,
                window,
                cx,
            ))
        }))
}
