use crate::{
    app::{CortlandApp, StageView},
    components::{
        section_viewport::{SectionKey, SectionViewport},
        shelf::{Shelf, ShelfHeading, ShelfLayout},
    },
    views::search::{ArtworkCaption, SearchHit, artwork_grid, artwork_tile},
};
use cortland_core::{Artist, CollectionKind};
use gpui_kit::*;

#[derive(Clone, Copy)]
pub(super) enum ArtworkSection {
    SimilarArtists,
    FeaturedPlaylists,
}

impl ArtworkSection {
    fn key(self) -> &'static str {
        match self {
            Self::SimilarArtists => "similar-artists",
            Self::FeaturedPlaylists => "featured-playlists",
        }
    }

    pub(super) fn title(self) -> &'static str {
        match self {
            Self::SimilarArtists => "Similar Artists",
            Self::FeaturedPlaylists => "Featured Playlists",
        }
    }

    fn stage(self) -> StageView {
        match self {
            Self::SimilarArtists => StageView::SimilarArtists,
            Self::FeaturedPlaylists => StageView::FeaturedPlaylists,
        }
    }

    fn hits<'a>(self, app: &'a CortlandApp, artist: &'a Artist) -> Vec<SearchHit<'a>> {
        match self {
            Self::SimilarArtists => artist
                .related
                .similar_artists
                .iter()
                .map(SearchHit::related_artist)
                .collect(),
            Self::FeaturedPlaylists => artist
                .related
                .featured_playlists
                .iter()
                .filter_map(|id| app.library().collection(id))
                .filter(|collection| collection.kind == CollectionKind::Playlist)
                .map(SearchHit::Collection)
                .collect(),
        }
    }

    pub(super) fn render_shelf(
        self,
        app: &CortlandApp,
        artist: &Artist,
        layout: ShelfLayout,
        viewport: &SectionViewport,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Option<Div> {
        let hits = self.hits(app, artist);
        let theme = app.theme();
        let visible = !hits.is_empty();
        let id = SharedString::from(format!("artist-{}-{}", artist.id, self.key()));
        let opacity = super::shelf_opacity(&id, visible, theme, window, cx);
        let key = SectionKey::cards(&layout, window);
        visible.then(|| {
            viewport
                .shelf(&id, key, window, cx, |window, cx| {
                    let width = px(layout.column_width);
                    Shelf::render_lazy_optional(
                        id.clone(),
                        self.heading(app, artist, window, cx),
                        layout,
                        hits.len(),
                        |index, window, cx| {
                            artwork_tile(
                                app,
                                self.key(),
                                hits[index],
                                width,
                                ArtworkCaption::Creator,
                                window,
                                cx,
                            )
                            .into_any_element()
                        },
                        theme,
                        app.displayed_ambient_stops(),
                        Some(cx.listener(move |app, _, _, cx| app.open_section(self.stage(), cx))),
                        window,
                        cx,
                    )
                })
                .opacity(opacity)
        })
    }

    pub(super) fn heading(
        self,
        app: &CortlandApp,
        artist: &Artist,
        window: &Window,
        cx: &Context<CortlandApp>,
    ) -> ShelfHeading {
        match self {
            Self::SimilarArtists => {
                ShelfHeading::recommendation(&artist.into(), None, app, window, cx)
            }
            Self::FeaturedPlaylists => self.title().into(),
        }
    }

    pub(super) fn render_grid(
        self,
        app: &CortlandApp,
        artist: &Artist,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Div {
        artwork_grid(app, self.key(), self.hits(app, artist), false, window, cx)
    }
}
