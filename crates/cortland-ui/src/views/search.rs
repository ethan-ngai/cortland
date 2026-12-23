use crate::metadata::search_key;
use crate::{
    app::{
        CortlandApp, StageView,
        song_selection::{SongRow, SongRowLink},
    },
    assets::CortlandIcon,
    components::{
        artwork_intent::ArtworkIntentTarget,
        artwork_tile::{
            ARTWORK_TILE_GAP, ARTWORK_TILE_PADDING, ArtworkTileLayout, CATALOG_CAPTION_GAP,
            CATALOG_SUBTITLE_SIZE, CATALOG_TITLE_SIZE, TileCaption, TileCaptionStyle,
            album_subtitle_action, album_subtitle_destination, artwork_subtitle,
        },
        collection_play::CollectionPlay,
        favorite_glyph::favorite_glyph,
        glass::{ArtworkReveal, ArtworkShape, SpringIconButton, icon},
        item_menu::MenuTarget,
        liquid_glass::{GlassClarity, GlassKind, LiquidGlass},
        loading_indicator::{centered_loading_indicator, sized_loading_indicator},
        playback_glyph::PlaybackGlyph,
        scroll_edge_blur::{ScrollEdgeSurface, scroll_handle, vertical_scroll_viewport},
        shelf::{Shelf, ShelfLayout},
        sidebar::SIDEBAR_CONTENT_TOP,
        song_artwork::SongArtwork,
        song_queue_swipe::SongQueueSwipe,
        song_row_text::{SongRowText, song_row_subtitle},
        staggered_reveal::StaggeredReveal,
        viewport_intent::viewport_intent,
        viewport_visual::{viewport_elements, viewport_visual},
    },
    theme::{
        COMPACT_SCROLL_EDGE_LENGTHS, CortlandTheme, LOADING_INDICATOR_COMPACT,
        SEARCH_PREVIEW_RADIUS, SIDEBAR_RAIL_WIDTH, SONG_ROW_RADIUS, STAGE_SCROLL_EDGE_LENGTHS,
        TOP_RESULT_RADIUS, browse_page_inset, display_font,
    },
};
use cortland_core::{
    Artist, ArtistRelatedArtist, ArtistTopSong, CatalogCache, CatalogResults, Collection,
    CollectionKind, SearchResultId, SearchScope, Track,
};
use gpui_kit::{
    base::{Input, Link, Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{collections::HashMap, rc::Rc, sync::OnceLock, time::Duration};

mod library_viewport;
use library_viewport::{LibraryViewport, SongViewport};

const SONG_RESULT_ROW_PADDING: Rems = rems(0.375);
const SONG_RESULT_COVER: Pixels = px(38.);
const SEARCH_HEIGHT: Rems = rems(2.);
const SEARCH_INSET: Rems = rems(0.625);
const SEARCH_SPRING: Spring = Spring::new(Duration::from_millis(175));
const PREVIEW_CLOSE_SPRING: Spring = Spring::new(Duration::from_millis(110));
const PREVIEW_RESIZE_SPRING: Spring = Spring::new(Duration::from_millis(125))
    .with_damping(1.0)
    .with_epsilon(0.5);
const PREVIEW_LOADING_SPRING: Spring = Spring::new(Duration::from_millis(125)).with_damping(1.0);
const SEARCH_ICON_SIZE: Pixels = px(15.);
const SEARCH_BUTTON_SIZE: Pixels = px(22.);
const PREVIEW_PADDING: Rems = rems(1.);
const PREVIEW_SUGGESTION_HEIGHT: Rems = rems(2.125);
const PREVIEW_HIT_HEIGHT: Rems = rems(3.5);
const PREVIEW_HIT_LIMIT: usize = 5;
const TOP_RESULT_LIMIT: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchSection {
    TopResults,
    Artists,
    Albums,
    Playlists,
    Songs,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum PageStatus {
    More,
    Loading,
    Retry,
}

impl SearchSection {
    pub(crate) fn category(self) -> Option<cortland_core::model::SearchCategory> {
        use cortland_core::model::SearchCategory;
        Some(match self {
            Self::TopResults => return None,
            Self::Artists => SearchCategory::Artists,
            Self::Songs => SearchCategory::Songs,
            Self::Playlists => SearchCategory::Playlists,
            Self::Albums => SearchCategory::Albums,
        })
    }

    const ALL: [Self; 5] = [
        Self::TopResults,
        Self::Artists,
        Self::Albums,
        Self::Playlists,
        Self::Songs,
    ];

    fn title(self) -> &'static str {
        match self {
            Self::TopResults => crate::labels::TOP.text(),
            Self::Artists => crate::labels::ARTISTS.text(),
            Self::Albums => crate::labels::ALBUMS.text(),
            Self::Playlists => crate::labels::PLAYLISTS.text(),
            Self::Songs => crate::labels::SONGS.text(),
        }
    }

    fn hits<'a>(
        self,
        ranked: &[SearchHit<'a>],
        category_order: &[SearchHit<'a>],
    ) -> Vec<SearchHit<'a>> {
        let hits = if self == Self::TopResults {
            ranked
        } else {
            category_order
        };
        hits.iter().copied().filter(|hit| match self {
            Self::TopResults => true,
            Self::Artists => matches!(hit, SearchHit::Artist(_)),
            Self::Albums => matches!(hit, SearchHit::Collection(album) if album.kind == CollectionKind::Album),
            Self::Playlists => matches!(hit, SearchHit::Collection(playlist) if playlist.kind != CollectionKind::Album),
            Self::Songs => matches!(hit, SearchHit::Song(..) | SearchHit::ArtistSong(..)),
        }).take(if self == Self::TopResults { TOP_RESULT_LIMIT } else { hits.len() }).collect()
    }

    fn rows_per_column(self) -> usize {
        match self {
            Self::TopResults => 2,
            Self::Songs => 3,
            _ => 1,
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) struct ArtistHit<'a> {
    id: &'a str,
    name: &'a str,
    portrait_id: &'a str,
    artwork_url: Option<&'a str>,
}

#[derive(Clone, Copy)]
pub(crate) enum SearchHit<'a> {
    Artist(ArtistHit<'a>),
    Collection(&'a Collection),
    Song(&'a Track, &'a str),
    ArtistSong(&'a Artist, &'a ArtistTopSong),
}

impl<'a> SearchHit<'a> {
    fn artwork_shape(self, radius: Pixels) -> ArtworkShape {
        match self {
            Self::Artist(_) => ArtworkShape::Artist,
            _ => ArtworkShape::Cover(radius),
        }
    }

    pub(crate) fn artist(artist: &'a Artist) -> Self {
        Self::Artist(ArtistHit {
            id: &artist.id,
            name: &artist.name,
            portrait_id: &artist.portrait_id,
            artwork_url: artist.artwork_url.as_deref(),
        })
    }

    pub(crate) fn related_artist(artist: &'a ArtistRelatedArtist) -> Self {
        Self::Artist(ArtistHit {
            id: &artist.id,
            name: &artist.name,
            portrait_id: &artist.id,
            artwork_url: artist.artwork_url.as_deref(),
        })
    }

    pub(crate) fn title(self) -> &'a str {
        match self {
            Self::Artist(artist) => artist.name,
            Self::Collection(collection) => &collection.title,
            Self::Song(track, _) => &track.title,
            Self::ArtistSong(_, song) => &song.title,
        }
    }

    fn is_explicit(self) -> bool {
        match self {
            Self::Collection(collection) => collection.is_explicit(),
            Self::Song(track, _) => track.explicit,
            Self::ArtistSong(_, song) => song.explicit,
            Self::Artist(_) => false,
        }
    }

    pub(crate) fn creator(self) -> Option<&'a str> {
        match self {
            Self::Artist(_) => None,
            Self::Collection(collection) => {
                (!collection.subtitle.is_empty()).then_some(&collection.subtitle)
            }
            Self::Song(track, _) => Some(&track.artist),
            Self::ArtistSong(artist, _) => Some(&artist.name),
        }
    }

    fn shows_artwork_subtitle(self, app: &CortlandApp) -> bool {
        match self {
            Self::Collection(collection) => app.shows_collection_tile_subtitle(collection),
            _ => true,
        }
    }

    fn playback_unavailable(self, app: &CortlandApp) -> bool {
        match self {
            Self::Song(track, _) => !app.can_play_song(track),
            Self::ArtistSong(_, song) => !app.supports_song_id(song.playback_id()),
            _ => false,
        }
    }

    fn library_only(self) -> bool {
        matches!(self, Self::Song(track, _) if !track.is_playable())
    }

    fn kind(self) -> &'static str {
        match self {
            Self::Artist(_) => crate::labels::ARTIST.text(),
            Self::Collection(collection) if collection.kind == CollectionKind::Album => {
                crate::labels::ALBUM.text()
            }
            Self::Collection(_) => crate::labels::PLAYLIST.text(),
            Self::Song(..) | Self::ArtistSong(..) => crate::labels::SONG.text(),
        }
    }

    fn artwork_id(self) -> &'a str {
        match self {
            Self::Artist(artist) => artist.portrait_id,
            Self::Collection(collection) => &collection.id,
            Self::Song(_, artwork_id) => artwork_id,
            Self::ArtistSong(_, song) => &song.album_id,
        }
    }

    pub(crate) fn link_artists(app: &'a CortlandApp, hits: &mut Vec<Self>) {
        let mut seen = std::collections::HashSet::new();
        hits.retain_mut(|hit| {
            if !matches!(hit, Self::Artist(_)) {
                return true;
            }
            *hit = hit.linked(app);
            seen.insert(hit.id())
        });
    }

    /// The catalog profile found for a library-only artist.
    fn linked(self, app: &'a CortlandApp) -> Self {
        match self {
            Self::Artist(artist) if artist.id.starts_with("r.") => {
                app.linked_artist(artist.name).map_or(self, Self::artist)
            }
            _ => self,
        }
    }

    fn favorite_badge(
        self,
        app: &CortlandApp,
        key: &SharedString,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        let Self::Artist(artist) = self else {
            return None;
        };
        app.is_artist_favorited(artist.id).then(|| {
            favorite_glyph(
                (ElementId::from(key.clone()), "favorite"),
                true,
                false,
                rems(0.8125).to_pixels(window.rem_size()),
                app.theme(),
                window,
                cx,
            )
        })
    }

    fn demand_release_covers(
        self,
        app: &CortlandApp,
        cx: &Context<CortlandApp>,
    ) -> Option<AnyElement> {
        if let Self::Artist(artist) = self
            && artist.id.starts_with("r.")
        {
            return app.demand_artist_link(artist.name, cx);
        }
        if let Some(id) = self.playback_id() {
            app.demand_song_release_covers(id, self.artwork_id(), cx)
        } else {
            app.demand_registered_cover(self.artwork_id(), cx)
        }
    }

    fn artwork_url(self) -> Option<&'a str> {
        match self {
            Self::Artist(item) => item.artwork_url,
            Self::Collection(item) => item.artwork_url.as_deref(),
            Self::Song(item, _) => item.artwork_url.as_deref(),
            Self::ArtistSong(..) => None,
        }
    }

    fn id(self) -> &'a str {
        match self {
            Self::Artist(artist) => artist.id,
            Self::Collection(collection) => &collection.id,
            Self::Song(track, _) => &track.id,
            Self::ArtistSong(_, song) => &song.id,
        }
    }

    pub(crate) fn playback_id(self) -> Option<&'a str> {
        match self {
            // Imported library tracks can appear in the library without a catalog stream.
            Self::Song(track, _) if !track.is_playable() => None,
            Self::Song(track, _) => Some(&track.id),
            Self::ArtistSong(_, song) => Some(song.playback_id()),
            _ => None,
        }
    }

    pub(crate) fn matches(self, terms: &[&str], scratch: &mut String) -> bool {
        let album = match self {
            Self::Song(track, _) => track.album.as_str(),
            Self::ArtistSong(_, song) => song.album_title.as_str(),
            _ => "",
        };
        scratch.clear();
        scratch.push_str(self.title());
        scratch.push(' ');
        scratch.push_str(self.creator().unwrap_or_default());
        scratch.push(' ');
        scratch.push_str(album);
        // Reuse the ASCII buffer for large libraries. Unicode keys use the same fold as the query.
        let folded;
        let searchable = if scratch.is_ascii() {
            scratch.make_ascii_lowercase();
            scratch.as_str()
        } else {
            folded = search_key(scratch);
            &folded
        };
        terms.iter().all(|term| searchable.contains(term))
    }
}

fn search<'a>(library: &'a CatalogCache, query: &str) -> Vec<SearchHit<'a>> {
    let normalized = search_key(query.trim());
    let terms: Vec<_> = normalized.split_whitespace().collect();
    if terms.is_empty() {
        return Vec::new();
    }

    let mut scratch = String::new();
    let mut hits: Vec<_> = library
        .artists()
        .iter()
        .map(SearchHit::artist)
        .chain(library.collections().iter().map(SearchHit::Collection))
        .chain(library.artists().iter().flat_map(|artist| {
            artist
                .top_songs
                .iter()
                .filter(|song| song.track_id.is_none())
                .map(|song| SearchHit::ArtistSong(artist, song))
        }))
        .chain(library.collections().iter().flat_map(|collection| {
            collection
                .tracks
                .iter()
                .map(|track| SearchHit::Song(track, &collection.id))
        }))
        .filter(|hit| hit.matches(&terms, &mut scratch))
        .collect();

    hits.sort_by_cached_key(|hit| {
        let title = search_key(hit.title());
        (
            title != normalized,
            !title.starts_with(&normalized),
            !title.contains(&normalized),
        )
    });
    hits
}

fn suggestion_positions<'a>(titles: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let query_lower = search_key(query);
    let mut positions = Vec::with_capacity(2);
    let mut previous = None;
    for (position, title) in titles.enumerate() {
        let key = search_key(title);
        if previous.as_ref() != Some(&key) && key != query_lower && key.starts_with(&query_lower) {
            positions.push(position);
            if positions.len() == 2 {
                break;
            }
            previous = Some(key);
        }
    }
    positions
}

fn preview_hits<'a>(app: &'a CortlandApp, query: &str) -> (Vec<SearchHit<'a>>, Vec<&'a str>) {
    match app.live_search(query) {
        Some(Ok(results)) if !app.skips_explicit() => results.preview(query),
        Some(Err(_)) => (Vec::new(), Vec::new()),
        source => {
            let mut hits = match source {
                Some(Ok(results)) => results.hits(),
                _ => search(app.library(), query),
            };
            if app.skips_explicit() {
                hits.retain(|hit| !hit.is_explicit());
            }
            let suggestions = suggestion_positions(hits.iter().map(|hit| hit.title()), query)
                .into_iter()
                .map(|position| hits[position].title())
                .collect();
            if source.is_some() {
                hits.truncate(PREVIEW_HIT_LIMIT);
            }
            (hits, suggestions)
        }
    }
}

pub(crate) struct RankedCatalogResults {
    pub(crate) results: CatalogResults,
    order: Vec<usize>,
    suggestions: OnceLock<Vec<usize>>,
    scope: SearchScope,
}

impl RankedCatalogResults {
    pub(crate) fn with_scope(results: CatalogResults, query: &str, scope: SearchScope) -> Self {
        let order = catalog_rank(&results, query, scope);
        Self {
            results,
            order,
            suggestions: OnceLock::new(),
            scope,
        }
    }

    fn hits(&self) -> Vec<SearchHit<'_>> {
        self.project(&self.order)
    }

    fn preview(&self, query: &str) -> (Vec<SearchHit<'_>>, Vec<&str>) {
        // Each ranked snapshot belongs to one trimmed query. A library merge
        // replaces the snapshot, including suggestions outside the first five.
        let positions = self.suggestions.get_or_init(|| {
            suggestion_positions(
                self.order.iter().map(|&index| self.hit(index).title()),
                query,
            )
        });
        let suggestions = positions
            .iter()
            .map(|&position| self.hit(self.order[position]).title())
            .collect();
        (
            self.project(&self.order[..self.order.len().min(PREVIEW_HIT_LIMIT)]),
            suggestions,
        )
    }

    fn top_hits(&self, query: &str) -> Vec<SearchHit<'_>> {
        // A restored search can retain padding even though its live cache key is trimmed.
        let restored;
        let order = if query.trim() == query {
            &self.order
        } else {
            restored = catalog_rank(&self.results, query, self.scope);
            &restored
        };
        self.project(&order[..order.len().min(TOP_RESULT_LIMIT)])
    }

    fn project(&self, order: &[usize]) -> Vec<SearchHit<'_>> {
        order.iter().map(|&index| self.hit(index)).collect()
    }

    fn hit(&self, index: usize) -> SearchHit<'_> {
        // Interpret offsets in the same category order as catalog_hits.
        let artists = self.results.artists.len();
        let collections = self.results.collections.len();
        if index < artists {
            SearchHit::artist(&self.results.artists[index])
        } else if index < artists + collections {
            SearchHit::Collection(&self.results.collections[index - artists])
        } else {
            let track = &self.results.tracks[index - artists - collections];
            SearchHit::Song(track, &track.id)
        }
    }
}

fn catalog_hits(results: &CatalogResults) -> impl Iterator<Item = SearchHit<'_>> {
    results
        .artists
        .iter()
        .map(SearchHit::artist)
        .chain(results.collections.iter().map(SearchHit::Collection))
        .chain(
            results
                .tracks
                .iter()
                .map(|track| SearchHit::Song(track, &track.id)),
        )
}

fn catalog_rank(results: &CatalogResults, query: &str, scope: SearchScope) -> Vec<usize> {
    let mut hits = catalog_hits(results).enumerate().collect::<Vec<_>>();
    let query = search_key(query);
    let terms: Vec<_> = query.split_whitespace().collect();
    let top_order: HashMap<_, _> = results
        .top_results
        .iter()
        .enumerate()
        .map(|(index, id)| (id, index))
        .collect();
    let mut scratch = String::new();
    hits.sort_by_cached_key(|(_, hit)| {
        let id = match hit {
            SearchHit::Artist(item) => SearchResultId::Artist(item.id.to_owned()),
            SearchHit::Collection(item) => SearchResultId::collection(item),
            SearchHit::Song(item, _) => SearchResultId::Song(item.id.clone()),
            SearchHit::ArtistSong(_, song) => SearchResultId::Song(song.id.clone()),
        };
        let rank = top_order.get(&id).copied().unwrap_or(usize::MAX);
        let exact = search_key(hit.title()) == query;
        let saved = results.library_matches.contains(&id);
        let preferred = saved && hit.matches(&terms, &mut scratch);
        (
            scope == SearchScope::Library && !saved,
            rank,
            !exact,
            !preferred,
        )
    });
    hits.into_iter().map(|(index, _)| index).collect()
}

pub(crate) fn search_artwork(
    results: &RankedCatalogResults,
    submitted: bool,
) -> Vec<(&str, &str, bool)> {
    let hits = results.hits();
    let priority: std::collections::HashSet<_> = if submitted {
        let category_order = catalog_hits(&results.results).collect::<Vec<_>>();
        SearchSection::ALL
            .into_iter()
            .flat_map(|section| section.hits(&hits, &category_order).into_iter().take(6))
            .map(SearchHit::artwork_id)
            .collect()
    } else {
        hits.iter()
            .take(PREVIEW_HIT_LIMIT)
            .map(|hit| hit.artwork_id())
            .collect()
    };
    hits.into_iter()
        .filter_map(|hit| {
            let id = hit.artwork_id();
            let ready_first = priority.contains(id);
            if !submitted && !ready_first {
                return None;
            }
            let url = hit.artwork_url()?;
            Some((id, url, ready_first))
        })
        .collect()
}

pub(crate) fn render_search_box(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let (backdrop, backdrop_id) = app.active_backdrop();
    let input = app.search_input();
    let expanded = app.sidebar_expansion();
    let rem = window.rem_size();
    let inset = SEARCH_INSET.to_pixels(rem);
    let expanded_padding = rems(0.5).to_pixels(rem);
    let rail_padding = (px(SIDEBAR_RAIL_WIDTH) - inset * 2. - SEARCH_ICON_SIZE) / 2.;
    let left_padding = rail_padding + (expanded_padding - rail_padding) * expanded;
    let button_inset = (SEARCH_BUTTON_SIZE - SEARCH_ICON_SIZE) / 2.;
    let width = px(app.viewport_metrics(window).sidebar_w) - inset * 2.;
    let focused = input.read(cx).focus_handle(cx).is_focused(window);
    let query = input.read(cx).value();
    let has_query = !query.is_empty();
    let can_submit = app.sidebar_expanded() && !query.trim().is_empty();
    let focus_t = spring(
        "sidebar-search-focus",
        if focused { 1.0_f32 } else { 0.0 },
        SEARCH_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    LiquidGlass::new("sidebar-search", GlassKind::Pill, theme)
        .glass_size(f32::from(width), f32::from(SEARCH_HEIGHT.to_pixels(rem)))
        .backdrop(backdrop, backdrop_id)
        .flex()
        .items_center()
        .gap((rems(0.5).to_pixels(rem) - button_inset) * expanded)
        .pl(left_padding - button_inset)
        .pr_2()
        .cursor_text()
        .on_click(cx.listener(|this, _, window, cx| this.focus_search(window, cx)))
        .child(
            SpringIconButton::new(
                "submit-search",
                CortlandIcon::Search,
                f32::from(SEARCH_BUTTON_SIZE),
                f32::from(SEARCH_ICON_SIZE),
                false,
                theme.text_secondary.blend(theme.accent_text.alpha(focus_t)),
                theme.accent_soft,
                theme.row_hover,
                cx.listener(|this, _, window, cx| {
                    cx.stop_propagation();
                    let query = this.search_input().read(cx).value();
                    if this.sidebar_expanded() && !query.trim().is_empty() {
                        this.submit_search(&query, window, cx);
                    } else {
                        this.focus_search(window, cx);
                    }
                }),
            )
            .accessibility_label(if can_submit {
                crate::labels::SHOW_RESULTS.text()
            } else {
                crate::labels::SEARCH_MUSIC.text()
            }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .opacity(expanded)
                .text_sm()
                .child(Input::new(input)),
        )
        .when(expanded > 0.5 && has_query, |row| {
            row.child(
                SpringIconButton::new(
                    "clear-search",
                    CortlandIcon::Close,
                    19.,
                    10.,
                    false,
                    theme.text_muted,
                    theme.accent_soft,
                    theme.row_hover,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear_search(window, cx);
                    }),
                )
                .accessibility_label(crate::labels::CLEAR_SEARCH.text()),
            )
        })
}

pub(crate) fn render_search_preview(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let theme = app.theme();
    let query = app.search_input().read(cx).value();
    let query = query.trim();
    let open =
        app.search_preview_open() && (!query.is_empty() || !app.recent_searches().is_empty());
    let fetching = open && app.search_fetching(query);
    let loading_opacity = spring(
        "search-preview-loading",
        f32::from(fetching),
        PREVIEW_LOADING_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let motion = if open {
        SEARCH_SPRING
    } else {
        PREVIEW_CLOSE_SPRING
    };
    let progress = spring(
        "search-preview-open",
        if open { 1.0_f32 } else { 0.0 },
        motion.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let last_query =
        window.use_keyed_state("search-preview-query", cx, |_, _| SharedString::default());
    if open && last_query.read(cx).as_ref() != query {
        last_query.update(cx, |last, _| *last = query.into());
    }
    if progress < 0.01 {
        return div().into_any_element();
    }
    let query = last_query.read(cx).clone();
    let query = query.as_ref();

    let (mut hits, mut suggestions) = preview_hits(app, query);
    SearchHit::link_artists(app, &mut hits);
    let recents = query.is_empty();
    if recents {
        suggestions.extend(app.recent_searches().iter().map(String::as_str));
    } else {
        suggestions.push(query);
    }
    if suggestions.is_empty() {
        return div().into_any_element();
    }

    let rem = window.rem_size();
    let inset = SEARCH_INSET.to_pixels(rem);
    let height = SEARCH_HEIGHT.to_pixels(rem);
    let menu_inset = app.app_menu_inset(window);
    let input_bounds = Bounds::new(
        point(inset, menu_inset + SIDEBAR_CONTENT_TOP),
        size(
            px(app.viewport_metrics(window).sidebar_w) - inset * 2.,
            height,
        ),
    );

    let hit_count = hits.len().min(PREVIEW_HIT_LIMIT);
    let has_hits = hit_count > 0;
    let suggestion_rows = suggestions.len() + usize::from(recents);
    let row_count = suggestion_rows + hit_count + usize::from(has_hits);
    let separator_height = if has_hits {
        px(1.) + rems(0.5).to_pixels(rem)
    } else {
        Pixels::ZERO
    };
    let content_height = (PREVIEW_PADDING * 2. + rems((row_count - 1) as f32 * 0.25))
        .to_pixels(rem)
        + PREVIEW_SUGGESTION_HEIGHT.to_pixels(rem) * suggestion_rows as f32
        + PREVIEW_HIT_HEIGHT.to_pixels(rem) * hit_count as f32
        + separator_height;
    let top = menu_inset + SIDEBAR_CONTENT_TOP + height + px(6. + (1.0 - progress) * 6.);
    let available_height = (window.viewport_size().height - top - px(8.)).max(px(1.));
    let panel_height = content_height.min(available_height);
    let (backdrop, backdrop_id) = app.active_backdrop();
    let scroll = scroll_handle("search-preview-scroll-handle", window, cx);
    let content = div()
        .id("search-preview")
        .size_full()
        .rounded(SEARCH_PREVIEW_RADIUS - PREVIEW_PADDING)
        .when(open, |preview| {
            preview.on_mouse_down_out(cx.listener(move |this, event: &MouseDownEvent, _, cx| {
                if !input_bounds.contains(&event.position) {
                    this.dismiss_search_preview(cx);
                }
            }))
        })
        .flex()
        .flex_col()
        .gap_1()
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .when(recents, |preview| {
            preview.child(
                div()
                    .h(PREVIEW_SUGGESTION_HEIGHT)
                    .flex_none()
                    .px_2()
                    .flex()
                    .items_center()
                    .justify_between()
                    .text_sm()
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(crate::labels::RECENT_SEARCHES.text()),
                    )
                    .child(
                        Link::new("clear-recent-searches")
                            .accessibility_label(crate::labels::CLEAR_RECENT.text())
                            .text_color(theme.accent_text)
                            .child(crate::labels::CLEAR_ALL.text())
                            .on_activate(
                                cx.listener(|app, _, _, cx| app.remove_recent_search(None, cx)),
                            ),
                    ),
            )
        })
        .children(
            suggestions
                .into_iter()
                .enumerate()
                .map(|(index, suggestion)| {
                    let submit = suggestion.to_owned();
                    let is_query = suggestion == query;
                    let link = result_link(
                        format!("search-suggestion-{index}").into(),
                        theme,
                        false,
                        None,
                        window,
                        move |this, _, window, cx| this.submit_search(&submit, window, cx),
                        cx,
                    )
                    .0
                    .accessibility_label(suggestion.to_owned())
                    .h(PREVIEW_SUGGESTION_HEIGHT)
                    .flex_none()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .h_full()
                            .gap_2()
                            .px_2()
                            .text_sm()
                            .child(
                                icon(
                                    if recents {
                                        CortlandIcon::Clock
                                    } else {
                                        CortlandIcon::Search
                                    },
                                    px(14.),
                                    theme.text_secondary,
                                )
                                .flex_none(),
                            )
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .child(suggestion.to_owned()),
                            )
                            .when(is_query, |row| {
                                row.child(
                                    div()
                                        .id("search-preview-loading-status")
                                        .size(rems(LOADING_INDICATOR_COMPACT))
                                        .flex_none()
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .opacity(loading_opacity)
                                        .when(fetching, |indicator| {
                                            indicator
                                                .role(Role::Status)
                                                .aria_label(crate::labels::LOADING_SEARCH.text())
                                        })
                                        .when(loading_opacity > 0.01, |indicator| {
                                            indicator.child(sized_loading_indicator(
                                                &theme,
                                                theme.text_muted,
                                                LOADING_INDICATOR_COMPACT,
                                            ))
                                        }),
                                )
                            }),
                    );
                    if !recents {
                        return link.into_any_element();
                    }
                    let remove = suggestion.to_owned();
                    div()
                        .flex()
                        .items_center()
                        .flex_none()
                        .gap_1()
                        .child(div().min_w_0().flex_1().child(link))
                        .child(
                            SpringIconButton::new(
                                format!("remove-recent-{index}"),
                                CortlandIcon::Close,
                                24.,
                                11.,
                                false,
                                theme.text_secondary,
                                theme.accent_soft,
                                theme.row_hover,
                                cx.listener(move |app, _, _, cx| {
                                    cx.stop_propagation();
                                    app.remove_recent_search(Some(&remove), cx);
                                }),
                            )
                            .tooltip(crate::labels::REMOVE_RECENT.with(suggestion), theme),
                        )
                        .into_any_element()
                })
                .collect::<Vec<_>>(),
        )
        .when(has_hits, |preview| {
            preview.child(div().flex_none().h(px(1.)).my_1().bg(theme.row_divider))
        })
        .children(
            hits.into_iter()
                .take(PREVIEW_HIT_LIMIT)
                .map(|hit| {
                    let (link, hovered, id, _) =
                        hit_link(None, "preview", hit, false, app, window, cx);
                    link.h(PREVIEW_HIT_HEIGHT)
                        .flex_none()
                        .child(search_song_swipe(
                            app,
                            hit,
                            id.clone(),
                            hit_row(app, hit, px(34.), 0., (hovered, id), true, (window, cx))
                                .h(PREVIEW_HIT_HEIGHT)
                                .py_0()
                                .children(hit.demand_release_covers(app, cx)),
                            window,
                            cx,
                        ))
                })
                .collect::<Vec<_>>(),
        );
    div()
        .absolute()
        .left(inset)
        .top(top)
        .opacity(progress)
        .child(
            LiquidGlass::new("search-preview-glass", GlassKind::Dock, theme)
                .clarity(GlassClarity::Frosted)
                .glass_size(f32::from(rems(19.).to_pixels(rem)), f32::from(panel_height))
                .animate_height(PREVIEW_RESIZE_SPRING, available_height)
                .radius(SEARCH_PREVIEW_RADIUS.to_pixels(rem))
                .backdrop(backdrop, backdrop_id)
                .child(
                    div().size_full().p(PREVIEW_PADDING).child(
                        vertical_scroll_viewport(
                            content,
                            &scroll,
                            ScrollEdgeSurface::Glass {
                                fallback: theme.glass_frosted,
                            },
                            COMPACT_SCROLL_EDGE_LENGTHS,
                        )
                        .size_full(),
                    ),
                ),
        )
        .into_any_element()
}

pub fn render_search_results(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = app.theme();
    let query = app.search_query();
    let live = app.live_search(query);
    let results_ready = !matches!(live, Some(Err(None)));
    let transition = window.use_keyed_state("search-query-transition", cx, |_, _| {
        (query.to_owned(), results_ready, 0_u64)
    });
    let revision = transition.update(cx, |(previous, ready, revision), _| {
        if previous != query || *ready != results_ready {
            *previous = query.to_owned();
            *ready = results_ready;
            *revision += 1;
        }
        *revision as f32
    });
    let progress = spring(
        "search-results-opacity",
        revision,
        SEARCH_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    );
    let section = match app.stage_view() {
        StageView::SearchSection(section) => Some(section),
        _ => None,
    };
    let width = app.viewport_metrics(window).stage_w;
    let inset = if width < 600. { 18. } else { 32. };
    let viewport = |page| {
        vertical_scroll_viewport(
            page,
            app.stage_scroll(),
            app.displayed_ambient_stops(),
            STAGE_SCROLL_EDGE_LENGTHS,
        )
        .size_full()
        .opacity(0.62 + 0.38 * (progress - revision + 1.0).clamp(0.0, 1.0))
        .when(!results_ready, |stage| {
            stage.child(centered_loading_indicator(
                &theme,
                crate::labels::LOADING_SEARCH.text(),
                1.,
            ))
        })
        .into_any_element()
    };
    let mut page = div()
        .id("search-results")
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
                .px(px(inset))
                .font(display_font())
                .text_2xl()
                .flex_none()
                .truncate()
                .child(match section {
                    Some(section) => section.title().to_owned(),
                    None => crate::labels::RESULTS_FOR.with(query),
                }),
        );
    let mut category_hits;
    let mut hits;
    let category_order = match live {
        Some(Err(error)) => {
            return viewport(page.when_some(error, |page, error| {
                page.child(app.catalog_error_status(error, cx))
            }));
        }
        Some(Ok(results)) => {
            hits = if app.skips_explicit() {
                results
                    .hits()
                    .into_iter()
                    .filter(|hit| !hit.is_explicit())
                    .take(TOP_RESULT_LIMIT)
                    .collect()
            } else {
                results.top_hits(query)
            };
            category_hits = catalog_hits(&results.results)
                .filter(|hit| !app.skips_explicit() || !hit.is_explicit())
                .collect::<Vec<_>>();
            SearchHit::link_artists(app, &mut category_hits);
            SearchHit::link_artists(app, &mut hits);
            &category_hits
        }
        None => {
            hits = search(app.library(), query)
                .into_iter()
                .filter(|hit| !app.skips_explicit() || !hit.is_explicit())
                .collect::<Vec<_>>();
            &hits
        }
    };
    if hits.is_empty() {
        page = page.child(
            div()
                .px(px(inset))
                .text_color(theme.text_secondary)
                .child(crate::labels::NO_MATCH.text()),
        );
    }

    let groups = if section.is_some() {
        section.as_slice()
    } else {
        &SearchSection::ALL
    };
    for &group in groups {
        let matching = group.hits(&hits, category_order);
        if matching.is_empty() {
            continue;
        }
        let rows_per_column = group.rows_per_column();
        let layout = if rows_per_column == 1 {
            ShelfLayout::cards(width, inset, width < 560.)
        } else {
            ShelfLayout::rows(width, inset, width < 560.)
        };
        let column_width = px(layout.column_width);
        if section.is_some() {
            page = page
                .child(
                    div()
                        .px(px(inset))
                        .text_color(theme.text_secondary)
                        .child(crate::labels::RESULTS_FOR.with(query)),
                )
                .child(
                    div()
                        .px(px(inset))
                        .flex_none()
                        .flex()
                        .flex_wrap()
                        .gap(px(layout.gap))
                        .children(section_items(
                            app,
                            group,
                            &matching,
                            column_width,
                            window,
                            cx,
                        )),
                );
        } else {
            let columns = matching
                .chunks(rows_per_column)
                .map(|hits| {
                    div()
                        .flex()
                        .flex_col()
                        .when(group != SearchSection::Songs, |column| column.gap_2())
                        .children(hits.iter().copied().enumerate().map(|(index, hit)| {
                            search_result_item(
                                app,
                                hit,
                                group,
                                column_width,
                                index + 1 < hits.len(),
                                hit_neighbors(app, hits, index),
                                window,
                                cx,
                            )
                        }))
                        .into_any_element()
                })
                .collect();
            page = page.child(
                Shelf {
                    id: format!("search-{group:?}-{query}").into(),
                    heading: group.title().into(),
                    layout,
                    columns,
                }
                .render(
                    theme,
                    app.displayed_ambient_stops(),
                    cx.listener(move |app, _, _, cx| {
                        app.open_section(StageView::SearchSection(group), cx)
                    }),
                    window,
                    cx,
                )
                .flex_none(),
            );
        }
    }
    if let Some(category) = section.and_then(SearchSection::category)
        && let Some((cursor, status)) = app.search_page_status(category)
    {
        let busy = matches!(status, PageStatus::Loading);
        let label = match status {
            PageStatus::More => crate::labels::MORE_RESULTS.text(),
            PageStatus::Loading => crate::labels::LOADING_SEARCH.text(),
            PageStatus::Retry => crate::labels::RETRY_SEARCH_PAGE.text(),
        };
        let pending = spring(
            "search-page-loading",
            if busy { 1.0f32 } else { 0. },
            SEARCH_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let entity = cx.weak_entity();
        let term = query.to_owned();
        page = page.child(
            div()
                .relative()
                .flex_none()
                .flex()
                .justify_center()
                .py_3()
                .when(status == PageStatus::More, |footer| {
                    footer.child(viewport_intent(rems(12.), move |cx| {
                        let _ = entity.update(cx, |app, cx| {
                            if app.search_query() == term
                                && app.search_page_status(category)
                                    == Some((cursor, PageStatus::More))
                            {
                                app.load_more_search(category, cx);
                            }
                        });
                    }))
                })
                .child(
                    Link::new("more-search-results")
                        .accessibility_label(label)
                        .disabled(busy)
                        .text_color(theme.accent_text)
                        .flex()
                        .items_center()
                        .gap_2()
                        .opacity(1. - 0.25 * pending)
                        .when(busy, |link| {
                            link.child(sized_loading_indicator(
                                &theme,
                                theme.text_secondary,
                                LOADING_INDICATOR_COMPACT,
                            ))
                        })
                        .child(label)
                        .on_activate(
                            cx.listener(move |app, _, _, cx| app.load_more_search(category, cx)),
                        ),
                ),
        );
    }
    viewport(page)
}

/// Paginated sections keep every slot in layout and mount only nearby results.
fn section_items(
    app: &CortlandApp,
    group: SearchSection,
    hits: &[SearchHit<'_>],
    width: Pixels,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Vec<AnyElement> {
    let rem = window.rem_size();
    let songs = group == SearchSection::Songs;
    let side = if songs {
        SONG_RESULT_COVER
    } else {
        (width - px(16.)).max(px(1.))
    };
    let nearby = if songs { rems(4.).to_pixels(rem) } else { side };
    // Text snaps each line to device pixels, unlike the whole-pixel text style height.
    let line_height = |font_size: Rems| {
        let height = window.text_style().line_height;
        window.pixel_snap(height.to_pixels(font_size.into(), rem))
    };
    let title_height = line_height(CATALOG_TITLE_SIZE);
    let two_lines =
        title_height + line_height(CATALOG_SUBTITLE_SIZE) + CATALOG_CAPTION_GAP.to_pixels(rem);
    let song_text_fits = SongRowText::two_line_height(window) <= side;
    let slot_height = |hit: SearchHit<'_>| {
        let one_line = is_single_line(hit.title()) && hit.creator().is_none_or(is_single_line);
        if !one_line {
            None
        } else if songs {
            // The artwork is taller than both lines, so padding fixes the row height.
            song_text_fits.then(|| side + SONG_RESULT_ROW_PADDING.to_pixels(rem) * 2.)
        } else {
            let subtitle = hit.creator().is_some() && hit.shows_artwork_subtitle(app);
            let caption = if subtitle { two_lines } else { title_height };
            Some(side + caption + artwork_tile_chrome(rem))
        }
    };
    let most_columns = (app.viewport_metrics(window).stage_w / f32::from(width))
        .floor()
        .max(1.);
    let fewest_rows = (hits.len() as f32 / most_columns).ceil();
    let grid = if app.is_live() {
        let defer = !window.is_a11y_active()
            && fewest_rows * f32::from(side)
                > f32::from(window.viewport_size().height + nearby * 2.);
        LibraryViewport::prepare(group.title(), hits, defer, window, cx).map(Rc::new)
    } else {
        None
    };
    hits.iter()
        .copied()
        .enumerate()
        .map(|(index, hit)| {
            let show_divider = index + 1 < hits.len();
            let build = move |app: &CortlandApp,
                              hit: SearchHit<'_>,
                              window: &mut Window,
                              cx: &mut Context<CortlandApp>| {
                search_result_item(
                    app,
                    hit,
                    group,
                    width,
                    show_divider,
                    // This grid spaces its rows apart.
                    [None, None],
                    window,
                    cx,
                )
                .into_any_element()
            };
            let item = match (&grid, slot_height(hit)) {
                (Some(grid), Some(height)) if grid.has_item(index) => {
                    return grid.clone().reserve(
                        index,
                        size(width.into(), height.into()),
                        nearby,
                        displayed_hit,
                        build,
                    );
                }
                (Some(grid), _) => grid.clone().retain(index, build(app, hit, window, cx)),
                (None, _) => build(app, hit, window, cx),
            };
            div().w(width).flex_none().child(item).into_any_element()
        })
        .collect()
}

/// Resolve the submitted row, not an older copy of the same item in the library.
fn displayed_hit<'a>(app: &'a CortlandApp, id: &SearchResultId) -> Option<SearchHit<'a>> {
    let results = &app.live_search(app.search_query())?.ok()?.results;
    match id {
        SearchResultId::Song(id) => results
            .tracks
            .iter()
            .find(|track| track.id == *id)
            .map(|track| SearchHit::Song(track, &track.id)),
        SearchResultId::Album(key) | SearchResultId::Playlist(key) => {
            let album = matches!(id, SearchResultId::Album(_));
            results
                .collections
                .iter()
                .find(|item| item.id == *key && (item.kind == CollectionKind::Album) == album)
                .map(SearchHit::Collection)
        }
        SearchResultId::Artist(id) => results.artists.iter().find_map(|artist| {
            let hit = SearchHit::artist(artist).linked(app);
            (hit.id() == id).then_some(hit)
        }),
        SearchResultId::MusicVideo(_) => None,
    }
}

#[allow(clippy::too_many_arguments)]
fn search_result_item(
    app: &CortlandApp,
    hit: SearchHit<'_>,
    group: SearchSection,
    width: Pixels,
    show_divider: bool,
    neighbors: HitNeighbors,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Link {
    let (link, hovered, id, divider) = hit_link(
        (group == SearchSection::Songs).then_some((crate::app::SongOrigin::Search, neighbors)),
        group.title(),
        hit,
        group == SearchSection::TopResults,
        app,
        window,
        cx,
    );
    let link = link.w_full();
    let row = match group {
        SearchSection::TopResults => hit_row(
            app,
            hit,
            px(45.),
            0.,
            (hovered, id.clone()),
            true,
            (window, cx),
        )
        .py_3(),
        SearchSection::Songs => hit_row(
            app,
            hit,
            SONG_RESULT_COVER,
            f32::from(show_divider) * divider,
            (hovered, id.clone()),
            false,
            (window, cx),
        ),
        _ => {
            let play = collection_play(hit, &id, hovered, app, cx);
            return link.child(
                artwork_card(
                    app,
                    hit,
                    id,
                    ArtworkTileSlot::eager(width),
                    ArtworkCaption::Creator,
                    (play, hovered),
                    (window, cx),
                )
                .relative()
                .children(hit.demand_release_covers(app, cx)),
            );
        }
    };
    let row = row.children(hit.demand_release_covers(app, cx));
    if matches!(app.stage_view(), StageView::SearchSection(_)) {
        link.child(search_song_swipe(app, hit, id, row, window, cx))
    } else {
        link.child(row)
    }
}

pub(crate) enum ArtworkCaption {
    Creator,
    CompactCreator,
    KindAndCreator,
    Custom(Option<String>),
}

struct ArtworkTileSlot {
    width: Pixels,
    clipped_caption_height: Option<Pixels>,
}

impl ArtworkTileSlot {
    fn eager(width: Pixels) -> Self {
        Self {
            width,
            clipped_caption_height: None,
        }
    }
}

fn artwork_card(
    app: &CortlandApp,
    hit: SearchHit<'_>,
    id: SharedString,
    layout: ArtworkTileSlot,
    caption: ArtworkCaption,
    (play, hovered): (Option<CollectionPlay>, bool),
    (window, cx): (&mut Window, &mut Context<CortlandApp>),
) -> Div {
    let theme = app.theme();
    let size = (layout.width - px(16.)).max(px(1.));
    let placeholder = app.placeholder_cover();
    let artwork = if let Some(playback_id) = hit.playback_id() {
        SongArtwork {
            id: id.clone(),
            cover: app.song_cover_art(playback_id, hit.artwork_id()).clone(),
            size,
            theme,
            glyph: PlaybackGlyph::for_song(
                app.is_current_track(playback_id),
                app.playback_state().is_playing,
                hovered,
            ),
        }
        .revealed(placeholder)
        .into_any_element()
    } else {
        ArtworkReveal::with_shape(
            id.clone(),
            app.cover_for(hit.artwork_id()),
            placeholder,
            size,
            hit.artwork_shape(px(9.)),
            theme,
        )
        .release_evicted()
        .into_any_element()
    };
    let style = if matches!(caption, ArtworkCaption::CompactCreator) {
        TileCaptionStyle::Compact
    } else {
        TileCaptionStyle::Catalog
    };
    let linked_subtitle = match (hit, &caption) {
        (
            SearchHit::Collection(album),
            ArtworkCaption::Creator
            | ArtworkCaption::CompactCreator
            | ArtworkCaption::KindAndCreator,
        ) => album_subtitle_destination(app, album).map(|artist| {
            artwork_subtitle(
                &id,
                album.subtitle.clone(),
                matches!(caption, ArtworkCaption::KindAndCreator).then(|| hit.kind()),
                style.subtitle_size(),
                album_subtitle_action(album, artist, cx),
                &theme,
                (window, cx),
            )
        }),
        _ => None,
    };
    let use_song_row_text = matches!(
        caption,
        ArtworkCaption::Creator | ArtworkCaption::KindAndCreator
    ) && matches!(hit, SearchHit::Song(..) | SearchHit::ArtistSong(..));
    let subtitle = if hit.shows_artwork_subtitle(app) {
        match caption {
            ArtworkCaption::Creator | ArtworkCaption::CompactCreator => hit_subtitle(hit, false),
            ArtworkCaption::KindAndCreator => hit_subtitle(hit, true),
            ArtworkCaption::Custom(subtitle) => subtitle,
        }
    } else {
        None
    };
    let favorite = hit.favorite_badge(app, &id, window, cx);
    let plain = move |text| TileCaption::plain_subtitle(text, style.subtitle_size(), &theme);
    // Prepaint-only captions cannot register a tab stop during layout.
    let (artwork, caption) = if let Some(height) = layout
        .clipped_caption_height
        .filter(|_| linked_subtitle.is_none())
    {
        let title = hit.title().to_owned();
        let explicit = hit.is_explicit();
        let artwork = viewport_visual(size, || artwork).into_any_element();
        let caption = viewport_elements(
            gpui_kit::size(relative(1.).into(), height.into()),
            move |bounds, window, _| {
                let nearby = window.content_mask().bounds.dilate(size);
                [nearby.intersects(&bounds).then(|| {
                    catalog_item_text(
                        &title,
                        subtitle.map(plain),
                        explicit,
                        &theme,
                        style,
                        favorite,
                    )
                    .into_any_element()
                })]
            },
        )
        .into_any_element();
        (artwork, caption)
    } else {
        let caption = if use_song_row_text {
            song_hit_text(hit, subtitle, &theme)
        } else {
            catalog_item_text(
                hit.title(),
                linked_subtitle.or_else(|| subtitle.map(plain)),
                hit.is_explicit(),
                &theme,
                style,
                favorite,
            )
        };
        (artwork, caption.into_any_element())
    };
    ArtworkTileLayout::Catalog.render(
        div().relative().child(artwork).children(play),
        caption,
        &theme,
    )
}

fn collection_play(
    hit: SearchHit<'_>,
    key: &SharedString,
    hovered: bool,
    app: &CortlandApp,
    cx: &mut Context<CortlandApp>,
) -> Option<CollectionPlay> {
    match hit {
        SearchHit::Collection(collection) => Some(CollectionPlay::new(
            key.clone(),
            &collection.id,
            &collection.title,
            cx.weak_entity(),
            hovered,
            app.theme(),
        )),
        _ => None,
    }
}

pub(crate) fn artwork_tile(
    app: &CortlandApp,
    group: &'static str,
    hit: SearchHit<'_>,
    width: Pixels,
    caption: ArtworkCaption,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Link {
    artwork_tile_with_layout(
        app,
        group,
        hit,
        ArtworkTileSlot::eager(width),
        caption,
        window,
        cx,
    )
}

fn artwork_tile_with_layout(
    app: &CortlandApp,
    group: &'static str,
    hit: SearchHit<'_>,
    layout: ArtworkTileSlot,
    caption: ArtworkCaption,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Link {
    let (link, hovered, key, _) = hit_link(None, group, hit, false, app, window, cx);
    let play = collection_play(hit, &key, hovered, app, cx);
    let width = layout.width;
    link.w_full().child(
        artwork_card(
            app,
            hit,
            key,
            layout,
            caption,
            (play, hovered),
            (window, cx),
        )
        .relative()
        .children(app.demand_cover(hit.artwork_id(), hit.artwork_url(), width - px(16.), cx))
        .children(hit.demand_release_covers(app, cx)),
    )
}

fn artwork_tile_chrome(rem: Pixels) -> Pixels {
    (ARTWORK_TILE_PADDING * 2. + ARTWORK_TILE_GAP).to_pixels(rem)
}

pub(crate) fn artwork_grid<'a>(
    app: &CortlandApp,
    id: &'static str,
    hits: impl IntoIterator<Item = SearchHit<'a>>,
    show_kind: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let hits: Vec<_> = hits.into_iter().collect();
    // Tiles on these pages can be found again by ID when they scroll into view.
    let live_library = app.is_live()
        && matches!(
            app.stage_view(),
            StageView::Library(_) | StageView::AllPlaylists | StageView::PlaylistFolder
        );
    let rem = window.rem_size();
    // Fixed caption slots must match the eager caption so wrapped rows keep their
    // scroll positions. Text snaps each line to device pixels.
    let line_height = |font_size: Rems| {
        let height = window.text_style().line_height;
        window.pixel_snap(height.to_pixels(font_size.into(), rem))
    };
    let title_height = line_height(CATALOG_TITLE_SIZE);
    let two_lines =
        title_height + line_height(CATALOG_SUBTITLE_SIZE) + CATALOG_CAPTION_GAP.to_pixels(rem);
    let viewport = window.viewport_size();
    let (width, gap) = artwork_grid_geometry(app, window);
    let side = (width - px(16.)).max(px(1.));
    let min_columns = (f32::from(viewport.width) / f32::from(width))
        .floor()
        .max(1.);
    let min_rows = (hits.len() as f32 / min_columns).ceil();
    let defer = live_library
        && min_rows * f32::from(side) > f32::from(viewport.height + side * 2.)
        && width > rems(1.).to_pixels(rem)
        && !window.is_a11y_active();
    let grid = if live_library {
        LibraryViewport::prepare(id, &hits, defer, window, cx).map(Rc::new)
    } else {
        None
    };
    render_artwork_tile_grid(
        app,
        id,
        hits.len(),
        (width, gap),
        window,
        cx,
        |index, width, opacity, window, cx| {
            let caption = if show_kind {
                ArtworkCaption::KindAndCreator
            } else {
                ArtworkCaption::Creator
            };
            let hit = hits[index];
            let show_subtitle = hit.shows_artwork_subtitle(app);
            let clipped_caption_height = (defer
                && hit.playback_id().is_none()
                && is_single_line(hit.title())
                && (!show_subtitle || hit.creator().is_none_or(is_single_line)))
            .then(|| {
                if show_subtitle && (show_kind || hit.creator().is_some()) {
                    two_lines
                } else {
                    title_height
                }
            });
            if let Some(grid) = &grid
                && let Some(height) = clipped_caption_height
                && grid.has_item(index)
            {
                let height = side + height + artwork_tile_chrome(rem);
                return grid.clone().reserve(
                    index,
                    size(width.into(), height.into()),
                    side,
                    CortlandApp::library_hit,
                    move |app, hit, window, cx| {
                        artwork_grid_cell(
                            width,
                            opacity,
                            artwork_tile_with_layout(
                                app,
                                id,
                                hit,
                                ArtworkTileSlot::eager(width),
                                caption,
                                window,
                                cx,
                            )
                            .into_any_element(),
                        )
                    },
                );
            }
            let layout = ArtworkTileSlot {
                width,
                clipped_caption_height,
            };
            let tile = artwork_tile_with_layout(app, id, hit, layout, caption, window, cx);
            let tile = match &grid {
                Some(grid) => grid.clone().retain(index, tile.into_any_element()),
                None => tile.into_any_element(),
            };
            artwork_grid_cell(width, opacity, tile)
        },
    )
}

pub(crate) fn artwork_tile_grid(
    app: &CortlandApp,
    id: &'static str,
    count: usize,
    max_tile_width: Option<Rems>,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
    mut tile: impl FnMut(usize, Pixels, &mut Window, &mut Context<CortlandApp>) -> AnyElement,
) -> Div {
    let (width, gap) = artwork_grid_geometry(app, window);
    let width = max_tile_width.map_or(width, |max| width.min(max.to_pixels(window.rem_size())));
    render_artwork_tile_grid(
        app,
        id,
        count,
        (width, gap),
        window,
        cx,
        |index, width, opacity, window, cx| {
            artwork_grid_cell(width, opacity, tile(index, width, window, cx))
        },
    )
}

fn artwork_grid_cell(width: Pixels, opacity: f32, tile: AnyElement) -> AnyElement {
    div()
        .w(width)
        .flex_none()
        .opacity(opacity)
        .child(tile)
        .into_any_element()
}

fn artwork_grid_geometry(app: &CortlandApp, window: &Window) -> (Pixels, Pixels) {
    let width = app.viewport_metrics(window).stage_w;
    let inset = browse_page_inset(width).to_pixels(window.rem_size());
    let gap = f32::from(rems(1.).to_pixels(window.rem_size()));
    let available = (width - 2. * f32::from(inset)).max(1.);
    let columns = ((available + gap) / (if width < 600. { 148. } else { 190. } + gap))
        .floor()
        .max(1.);
    let width = px(((available + gap) / columns - gap).floor().clamp(1., 260.));
    (width, px(gap))
}

fn render_artwork_tile_grid(
    app: &CortlandApp,
    id: &'static str,
    count: usize,
    (width, gap): (Pixels, Pixels),
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
    mut tile: impl FnMut(usize, Pixels, f32, &mut Window, &mut Context<CortlandApp>) -> AnyElement,
) -> Div {
    let reveal = StaggeredReveal::sample(id.into(), count, app.theme().reduce_motion, window, cx);
    let tiles: Vec<_> = (0..count)
        .map(|index| tile(index, width, reveal.read(cx).opacity(index), window, cx))
        .collect();
    div().flex().flex_wrap().gap(gap).children(tiles)
}

const LIBRARY_SONG_COVER: Pixels = SONG_RESULT_COVER;

/// How far the checkmarks have opened, from 0 to 1.
fn library_song_checks(
    app: &CortlandApp,
    selecting: bool,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    spring(
        "library-song-checks",
        f32::from(selecting),
        SEARCH_SPRING.with_travel(!app.theme().reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.)
}

/// Builds the live library's visible songs. Clipped runs keep their height and
/// tab stops without a layout node per song.
pub(crate) fn library_song_list(
    app: &CortlandApp,
    selecting: bool,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let count = app.library_song_count();
    let group = SearchSection::Songs.title();
    let rem = window.rem_size();
    let row_height = LIBRARY_SONG_COVER + SONG_RESULT_ROW_PADDING.to_pixels(rem) * 2.;
    let nearby = rems(4.).to_pixels(rem);
    let defer = !window.is_a11y_active()
        // The unwrapped text fits within the artwork, so the padding fixes the row height.
        && SongRowText::two_line_height(window) <= LIBRARY_SONG_COVER
        && row_height * count as f32 > window.viewport_size().height + 2. * nearby;
    let viewport = defer
        .then(|| SongViewport::prepare(app, group, (row_height, nearby), window, cx))
        .flatten();
    let Some(viewport) = viewport.map(Rc::new) else {
        let hits: Vec<_> = (0..count).filter_map(|row| app.library_song(row)).collect();
        return library_song_rows(app, selecting, &hits, window, cx);
    };
    let reveal = StaggeredReveal::sample(
        "library-song-rows".into(),
        count,
        app.theme().reduce_motion,
        window,
        cx,
    );
    let checks = library_song_checks(app, selecting, window, cx);
    let row = Rc::new(
        move |app: &CortlandApp,
              row: usize,
              hit: SearchHit<'_>,
              window: &mut Window,
              cx: &mut Context<CortlandApp>| {
            let opacity = reveal.read(cx).opacity(row);
            let neighbors = song_neighbors(app, row, |row| app.library_song(row));
            let place = (row + 1 < count, neighbors);
            library_song_row(app, checks, hit, place, opacity, window, cx)
        },
    );
    let mut list = div().flex().flex_col();
    let mut start = 0;
    for tall in app.tall_library_songs() {
        let Some(hit) = app.library_song(tall) else {
            continue;
        };
        if start < tall {
            list = list.child(viewport.clone().run(start..tall, row.clone()));
        }
        list = list.child(
            viewport
                .clone()
                .retain(tall, row(app, tall, hit, window, cx)),
        );
        start = tall + 1;
    }
    if start < count {
        list = list.child(viewport.run(start..count, row));
    }
    list
}

/// Builds every song. The live library uses this for short lists and assistive technology.
pub(crate) fn library_song_rows(
    app: &CortlandApp,
    selecting: bool,
    hits: &[SearchHit<'_>],
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let reveal = StaggeredReveal::sample(
        "library-song-rows".into(),
        hits.len(),
        app.theme().reduce_motion,
        window,
        cx,
    );
    let checks = library_song_checks(app, selecting, window, cx);
    if app.is_live() {
        // Remember these songs so focus survives when the list outgrows the window.
        LibraryViewport::prepare(SearchSection::Songs.title(), hits, false, window, cx);
    }
    div()
        .flex()
        .flex_col()
        .children(hits.iter().copied().enumerate().map(|(index, hit)| {
            let show_divider = index + 1 < hits.len();
            let neighbors = hit_neighbors(app, hits, index);
            let opacity = reveal.read(cx).opacity(index);
            let place = (show_divider, neighbors);
            library_song_row(app, checks, hit, place, opacity, window, cx)
        }))
}

fn library_song_row(
    app: &CortlandApp,
    checks: f32,
    hit: SearchHit<'_>,
    (show_divider, neighbors): (bool, HitNeighbors),
    opacity: f32,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = app.theme();
    let side = LIBRARY_SONG_COVER;
    let checked = hit.playback_id().is_some_and(|id| {
        app.song_selected(
            &crate::app::SongScope::Library,
            &crate::app::SongRow::unique(id),
        )
    });
    let (link, hovered, id, divider) = hit_link(
        Some((crate::app::SongOrigin::Library, neighbors)),
        SearchSection::Songs.title(),
        hit,
        false,
        app,
        window,
        cx,
    );
    let checked = spring(
        (id.clone(), "checked"),
        f32::from(checked),
        SEARCH_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let content = hit_row(
        app,
        hit,
        side,
        f32::from(show_divider) * divider,
        (hovered, id),
        false,
        (window, cx),
    )
    .when(checks > 0.01 && !hit.library_only(), |row| {
        row.child(
            div()
                .flex_none()
                .size_5()
                .mr(rems(-1.25 * (1. - checks)))
                .opacity(checks)
                .rounded_full()
                .border_1()
                .border_color(theme.row_divider)
                .flex()
                .items_center()
                .justify_center()
                .child(
                    icon(
                        CortlandIcon::Check,
                        rems(0.875).to_pixels(window.rem_size()),
                        theme.accent_text,
                    )
                    .opacity(checked),
                ),
        )
    })
    .children(hit.demand_release_covers(app, cx));
    div()
        .relative()
        .w_full()
        .opacity(opacity)
        .children(app.demand_cover(hit.artwork_id(), hit.artwork_url(), side, cx))
        .child(link.w_full().child(content))
        .into_any_element()
}

enum SearchAction {
    Artist(String, String),
    Collection(String),
    Song(String),
    ArtistSong(String, ArtistTopSong),
}

fn hit_key(group: &str, kind: &str, id: &str) -> SharedString {
    format!("search-{group}-{kind}-{id}").into()
}

fn hit_link(
    list: Option<(crate::app::SongOrigin, HitNeighbors)>,
    group: &'static str,
    hit: SearchHit<'_>,
    card: bool,
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> (Link, bool, SharedString, f32) {
    let (origin, neighbors) = list.unzip();
    let id = hit.id().to_owned();
    let key = hit_key(group, hit.kind(), &id);
    let prefetch = match hit {
        SearchHit::Collection(_) => Some(ArtworkIntentTarget::new(cx.weak_entity(), &id)),
        SearchHit::Artist(_) => Some(ArtworkIntentTarget::artist(cx.weak_entity(), &id)),
        _ => None,
    };
    let action = match hit {
        SearchHit::Artist(artist) => SearchAction::Artist(id, artist.name.to_owned()),
        SearchHit::Collection(_) => SearchAction::Collection(id),
        SearchHit::Song(..) => SearchAction::Song(id),
        SearchHit::ArtistSong(artist, song) => {
            SearchAction::ArtistSong(artist.id.clone(), song.clone())
        }
    };
    let target = match hit {
        SearchHit::Artist(artist) => MenuTarget::artist(artist.id),
        SearchHit::Collection(collection) => MenuTarget::collection(collection),
        SearchHit::Song(track, _) => MenuTarget::song(&track.id),
        SearchHit::ArtistSong(artist, song) => MenuTarget::artist_song(&artist.id, song),
    }
    .with_origin(origin.clone());
    let click_target = target.clone();
    let (link, hovered) = result_link(
        key.clone(),
        app.theme(),
        card,
        prefetch,
        window,
        move |app, event, window, cx| {
            if app.click_selects(&click_target, event.modifiers(), window, cx) {
                return;
            }
            match &action {
                SearchAction::Artist(id, name) => app.open_artist_credit(Some(id), name, cx),
                SearchAction::Collection(id) => app.select_collection(id, cx),
                SearchAction::Song(id) => match &origin {
                    Some(origin) => app.play_song_origin(origin, id, true, cx),
                    None => app.play_or_toggle_track(id, cx),
                },
                SearchAction::ArtistSong(artist, song) => app.play_artist_song(artist, song, cx),
            }
        },
        cx,
    );
    if hit.library_only() {
        return (
            link.accessibility_label(format!("{}, No catalog match", hit.title()))
                .disabled(true),
            false,
            key,
            1.,
        );
    }
    let neighbors = neighbors.unwrap_or_default();
    let (link, divider) = song_link_look(link, &target, neighbors, key.clone(), app, window, cx);
    let link = link.accessibility_label(if hit.is_explicit() {
        format!("{}, Explicit", hit.title())
    } else {
        hit.title().to_owned()
    });
    let disabled = hit.playback_unavailable(app);
    (
        target.bind(link.disabled(disabled), cx.weak_entity()),
        hovered && !disabled,
        key,
        divider,
    )
}

/// The songs touching one row above and below. Only a selection needs them.
type HitNeighbors = [Option<SongRow>; 2];

fn hit_neighbors(app: &CortlandApp, hits: &[SearchHit<'_>], index: usize) -> HitNeighbors {
    song_neighbors(app, index, |index| hits.get(index).copied())
}

fn song_neighbors<'a>(
    app: &CortlandApp,
    index: usize,
    hit: impl Fn(usize) -> Option<SearchHit<'a>>,
) -> HitNeighbors {
    if !app.has_selected_songs() {
        return [None, None];
    }
    [index.checked_sub(1), Some(index + 1)]
        .map(|index| Some(SongRow::unique(hit(index?)?.playback_id()?)))
}

/// Tint a selected song's link, and fade it while its song is dragged. Also
/// returns the opacity of the line under it.
fn song_link_look(
    link: Link,
    target: &MenuTarget,
    neighbors: [Option<SongRow>; 2],
    key: SharedString,
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> (Link, f32) {
    let Some((scope, row)) = target.song_row() else {
        return (link, 1.);
    };
    let theme = app.theme();
    let look = SongRowLink::new(app, target.clone(), cx.weak_entity())
        .between(app, neighbors)
        .look(key, &theme, window, cx);
    let link = link
        .aria_selected(app.song_selected(&scope, &row))
        .opacity(look.opacity)
        .child(look.tint(SONG_ROW_RADIUS, Pixels::ZERO));
    (link, look.divider())
}

/// Songs in the current search, in the order its Songs page lists them.
pub(crate) fn search_song_ids(app: &CortlandApp) -> Vec<String> {
    let query = app.search_query();
    let hits = match app.live_search(query) {
        Some(Ok(results)) => catalog_hits(&results.results).collect(),
        Some(Err(_)) => Vec::new(),
        None => search(app.library(), query),
    };
    let mut seen = std::collections::HashSet::new();
    SearchSection::Songs
        .hits(&[], &hits)
        .into_iter()
        .filter(|hit| !app.skips_explicit() || !hit.is_explicit())
        .filter_map(SearchHit::playback_id)
        .filter(|id| seen.insert(*id))
        .map(str::to_owned)
        .collect()
}

fn result_hover(id: &SharedString, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state((ElementId::from(id.clone()), "hover"), cx, |_, _| false)
}

pub(crate) fn result_link(
    id: SharedString,
    theme: CortlandTheme,
    card: bool,
    prefetch: Option<ArtworkIntentTarget>,
    window: &mut Window,
    activate: impl Fn(&mut CortlandApp, &ClickEvent, &mut Window, &mut Context<CortlandApp>) + 'static,
    cx: &mut Context<CortlandApp>,
) -> (Link, bool) {
    let hover = result_hover(&id, window, cx);
    let hovered = *hover.read(cx);
    let strength = spring(
        (id.clone(), "result-hover"),
        f32::from(hovered),
        SEARCH_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    );
    let link = Link::new(id)
        .min_w_0()
        .cursor_pointer()
        .when_some(prefetch.as_ref(), |link, target| target.track_pointer(link))
        .when(card, |link| link.rounded(TOP_RESULT_RADIUS))
        .when(!card, |link| link.rounded_md())
        .focus_visible(move |style| {
            if card {
                style.opacity(0.78)
            } else {
                style.bg(theme.row_hover)
            }
        })
        .on_hover(move |entered, _, cx| {
            if let Some(target) = &prefetch {
                target.hover_changed(*entered, cx);
            }
            hover.update(cx, |hover, cx| {
                if *hover != *entered {
                    *hover = *entered;
                    cx.notify();
                }
            });
        })
        .on_activate(cx.listener(move |app, event, window, cx| {
            app.dismiss_search_preview(cx);
            activate(app, event, window, cx);
        }))
        .when(card, |link| {
            link.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(TOP_RESULT_RADIUS)
                    .bg(theme.row_hover.blend(theme.row_hover.opacity(strength)))
                    .border_1()
                    .border_color(theme.row_divider),
            )
        })
        .when(!card && strength > 0., |link| {
            link.child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded_md()
                    .bg(theme.row_hover.opacity(strength)),
            )
        })
        .relative();
    (link, hovered)
}

fn search_song_swipe(
    app: &CortlandApp,
    hit: SearchHit<'_>,
    id: SharedString,
    row: Div,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let artist_song = match hit {
        SearchHit::ArtistSong(artist, song) => Some((artist.id.clone(), song.clone())),
        _ => None,
    };
    if let Some(id_to_queue) = hit.playback_id()
        && let Some(swipe) = SongQueueSwipe::for_song(app, id_to_queue, artist_song, cx)
    {
        return swipe
            .wrap(id, row, app.theme(), window, cx)
            .into_any_element();
    }
    row.into_any_element()
}

fn hit_row(
    app: &CortlandApp,
    hit: SearchHit<'_>,
    size: Pixels,
    divider: f32,
    (hovered, id): (bool, SharedString),
    show_kind: bool,
    (window, cx): (&mut Window, &mut App),
) -> Div {
    let theme = app.theme();
    let placeholder = app.placeholder_cover();
    let favorite = hit.favorite_badge(app, &id, window, cx);
    let artwork = if let Some(playback_id) = hit.playback_id() {
        SongArtwork {
            id,
            cover: app.song_cover_art(playback_id, hit.artwork_id()).clone(),
            size,
            theme,
            glyph: PlaybackGlyph::for_song(
                app.is_current_track(playback_id),
                app.playback_state().is_playing,
                hovered,
            ),
        }
        .revealed(placeholder)
        .into_any_element()
    } else {
        ArtworkReveal::with_shape(
            id,
            app.cover_for(hit.artwork_id()),
            placeholder,
            size,
            hit.artwork_shape(px(7.)),
            theme,
        )
        .into_any_element()
    };
    div()
        .relative()
        .px_2()
        .py(SONG_RESULT_ROW_PADDING)
        .flex()
        .items_center()
        .gap_2p5()
        .child(artwork)
        .child(hit_text(hit, &theme, show_kind, favorite))
        .when(divider > 0., |row| {
            row.child(
                div()
                    .absolute()
                    .bottom_0()
                    .right_2()
                    .left_2()
                    .pl_2p5()
                    .h(px(1.))
                    .flex()
                    .child(div().w(size).flex_none())
                    .child(div().flex_1().bg(theme.row_divider.opacity(divider))),
            )
        })
}

pub(crate) fn compact_song_result(
    app: &CortlandApp,
    group: &'static str,
    track: &Track,
    accessory: AnyElement,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Link {
    let hit = SearchHit::Song(track, &track.id);
    let (link, hovered, id, _) = hit_link(None, group, hit, false, app, window, cx);
    let size = px(38.);
    link.w_full().child(
        hit_row(app, hit, size, 0., (hovered, id), false, (window, cx))
            .children(app.demand_track_cover(track, size, cx.weak_entity()))
            .child(
                div()
                    .id("song-row-accessory")
                    .flex_none()
                    // Keep accessory clicks local, including clicks on a disabled control.
                    .on_click(|_, _, cx| cx.stop_propagation())
                    .child(accessory),
            ),
    )
}

pub(crate) fn is_single_line(text: &str) -> bool {
    !text.is_empty() && !text.contains(['\n', '\r', '\u{85}', '\u{2028}', '\u{2029}'])
}

fn hit_subtitle(hit: SearchHit<'_>, show_kind: bool) -> Option<String> {
    if hit.library_only() {
        return Some(match hit.creator().filter(|name| !name.is_empty()) {
            Some(artist) => format!("No catalog match · {artist}"),
            None => "No catalog match".to_owned(),
        });
    }
    match (show_kind, hit.creator()) {
        (true, Some(creator)) => Some(format!("{} · {creator}", hit.kind())),
        (true, None) => Some(hit.kind().to_owned()),
        (false, creator) => creator.map(str::to_owned),
    }
}

fn hit_text(
    hit: SearchHit<'_>,
    theme: &CortlandTheme,
    show_kind: bool,
    favorite: Option<Div>,
) -> Div {
    let subtitle = hit_subtitle(hit, show_kind);
    if !matches!(hit, SearchHit::Song(..) | SearchHit::ArtistSong(..)) {
        return catalog_item_text(
            hit.title(),
            subtitle.map(|text| TileCaption::plain_subtitle(text, CATALOG_SUBTITLE_SIZE, theme)),
            hit.is_explicit(),
            theme,
            TileCaptionStyle::Catalog,
            favorite,
        );
    }
    song_hit_text(hit, subtitle, theme)
}

fn song_hit_text(hit: SearchHit<'_>, subtitle: Option<String>, theme: &CortlandTheme) -> Div {
    SongRowText {
        title: hit.title().to_owned().into(),
        title_weight: FontWeight::MEDIUM,
        title_color: theme.text_primary,
        explicit: hit.is_explicit(),
        title_accessory: None,
        subtitle: subtitle.map(|text| song_row_subtitle(text, theme).into_any_element()),
    }
    .into_div(theme)
}

fn catalog_item_text(
    title: &str,
    subtitle: Option<Div>,
    explicit: bool,
    theme: &CortlandTheme,
    style: TileCaptionStyle,
    favorite: Option<Div>,
) -> Div {
    TileCaption {
        title,
        explicit,
        style,
        heading: None,
        subtitle,
        description: None,
    }
    .render_with_accessory(theme, favorite)
}

#[cfg(test)]
mod tests {
    use super::{RankedCatalogResults, SearchScope};
    use cortland_core::{CatalogResults, SearchResultId, sample_library};

    #[test]
    fn song_sections_show_creator_and_mixed_results_keep_kind() {
        let sample = sample_library();
        let track = &sample.default_collection().tracks[0];
        let hit = super::SearchHit::Song(track, &track.id);
        assert_eq!(
            super::hit_subtitle(hit, false).as_deref(),
            Some(track.artist.as_str())
        );
        assert_eq!(
            super::hit_subtitle(hit, true),
            Some(format!("{} · {}", hit.kind(), track.artist))
        );
    }

    #[test]
    fn preview_resolves_late_unique_suggestions_and_limits_rows() {
        let sample = sample_library();
        let titles = [
            "X", "x", "other", "more", "last", "X one", "X one", "X two", "X three",
        ];
        let results = CatalogResults {
            tracks: titles
                .iter()
                .enumerate()
                .map(|(index, title)| {
                    let mut track = sample.default_collection().tracks[0].clone();
                    track.id = index.to_string();
                    track.title = title.to_string();
                    track
                })
                .collect(),
            ..Default::default()
        };
        let ranked = RankedCatalogResults::with_scope(results, "x", SearchScope::AppleMusic);
        for _ in 0..2 {
            let (hits, suggestions) = ranked.preview("x");
            assert_eq!(
                hits.iter().map(|hit| hit.title()).collect::<Vec<_>>(),
                titles[..5]
            );
            assert_eq!(suggestions, ["X one", "X two"]);
        }
        assert_eq!(ranked.top_hits("x").len(), 6);
        assert_eq!(ranked.hits().len(), titles.len());
    }

    #[test]
    fn scratch_matches_unicode_and_resets_between_candidates() {
        let sample = sample_library();
        let mut track = sample.default_collection().tracks[0].clone();
        let mut scratch = String::new();
        track.title = "ΟΣ".into();
        track.artist = "İpek".into();
        track.album = "Deluxe".into();
        let greek = super::search_key("ος");
        assert!(
            super::SearchHit::Song(&track, "")
                .matches(&[&greek, "i\u{307}pek", "deluxe"], &mut scratch)
        );
        track.title = "AAA".into();
        track.artist = "BBB".into();
        assert!(!super::SearchHit::Song(&track, "").matches(&[&greek], &mut scratch));
        assert!(super::SearchHit::Song(&track, "").matches(&["aaa", "bbb"], &mut scratch));
    }

    #[test]
    fn full_width_titles_diacritics_and_cjk_queries_match_without_mutating_display_text() {
        let mut track = sample_library().default_collection().tracks[0].clone();
        track.title = "東京 ＬＩＶＥ ｶﾀｶﾅ".into();
        track.artist = "Café Straße".into();
        let mut scratch = String::new();
        let query = super::search_key("東京　live カタカナ Cafe\u{301} STRASSE");
        assert!(
            super::SearchHit::Song(&track, "")
                .matches(&query.split_whitespace().collect::<Vec<_>>(), &mut scratch)
        );
        assert_eq!(track.title, "東京 ＬＩＶＥ ｶﾀｶﾅ");
        assert_eq!(
            super::suggestion_positions(
                ["ＬＩＶＥ", "LIVE band", "ＬＩＶＥ band", "Live mix"].into_iter(),
                "live"
            ),
            [1, 3]
        );
    }

    #[test]
    fn apple_order_survives_exact_and_library_matches() {
        let sample = sample_library();
        let mut artist = sample.artists()[0].clone();
        let mut album = sample.collections()[0].clone();
        let mut unrelated = album.clone();
        artist.name = "Angel".into();
        album.title = "Angel Deluxe".into();
        unrelated.id = "unrelated".into();
        unrelated.title = "Unrelated".into();
        unrelated.subtitle = "Different".into();
        let album_id = SearchResultId::collection(&album);
        let artist_id = SearchResultId::Artist(artist.id.clone());
        let mut results = CatalogResults {
            top_results: vec![album_id, artist_id],
            collections: vec![album.clone()],
            artists: vec![artist.clone()],
            ..CatalogResults::default()
        };
        let ranked =
            RankedCatalogResults::with_scope(results.clone(), "angel", SearchScope::AppleMusic);
        assert_eq!(ranked.hits()[0].id(), album.id);
        results.apply_library_prior(CatalogResults {
            collections: vec![unrelated],
            artists: vec![artist.clone()],
            ..CatalogResults::default()
        });
        let personal =
            RankedCatalogResults::with_scope(results.clone(), "angel", SearchScope::Library);
        assert_eq!(personal.hits()[0].id(), artist.id);
        let ranked = RankedCatalogResults::with_scope(results, "angel", SearchScope::AppleMusic);
        let hits = ranked.hits();
        assert_eq!(
            hits.iter().map(|hit| hit.id()).collect::<Vec<_>>(),
            [album.id.as_str(), artist.id.as_str()]
        );
    }
}
