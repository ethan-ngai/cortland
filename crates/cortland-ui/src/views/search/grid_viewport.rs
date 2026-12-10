use super::{
    ArtworkCaption, ArtworkTileSlot, SearchHit, artwork_grid_cell, artwork_tile_with_layout,
    hit_key, result_hover,
};
use crate::{
    app::CortlandApp,
    components::{
        artwork_tile::{
            ARTWORK_TILE_GAP, ARTWORK_TILE_PADDING, artwork_subtitle_id, has_album_artist_subtitle,
        },
        collection_play::CollectionPlay,
        viewport_visual::{OffscreenGap, viewport_elements},
    },
};
use cortland_core::SearchResultId;
use gpui_kit::{base::Link, *};
use std::{any::type_name, cell::RefCell, collections::HashSet, rc::Rc};

#[derive(Default)]
struct GridFocus {
    mounted: Vec<MountedTile>,
    accessibility: bool,
    eager_items: HashSet<SearchResultId>,
}

#[derive(Clone)]
struct MountedTile {
    id: SearchResultId,
    tile: FocusHandle,
    play: Option<FocusHandle>,
    subtitle: Option<FocusHandle>,
    hover: Option<Entity<bool>>,
}

pub(super) struct ArtworkGridViewport {
    app: WeakEntity<CortlandApp>,
    group: &'static str,
    show_kind: bool,
    items: Vec<Option<SearchResultId>>,
    artist_subtitles: Vec<bool>,
    focus: Rc<RefCell<GridFocus>>,
    focused: Option<SearchResultId>,
    hovered: Vec<SearchResultId>,
    eager_focus: Option<(FocusHandle, HashSet<SearchResultId>)>,
    gap: RefCell<OffscreenGap>,
}

impl ArtworkGridViewport {
    pub(super) fn prepare(
        group: &'static str,
        show_kind: bool,
        hits: &[SearchHit<'_>],
        defer: bool,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Option<Self> {
        let focus = window
            .use_keyed_state(
                (ElementId::from("artwork-grid-focus"), group),
                cx,
                |_, _| Rc::new(RefCell::new(GridFocus::default())),
            )
            .read(cx)
            .clone();
        let mut state = focus.borrow_mut();
        // Keep the complete tree for this visit once assistive technology uses it.
        state.accessibility |= window.is_a11y_active();
        if state.accessibility {
            state.mounted.clear();
            state.eager_items.clear();
            return None;
        }
        if !defer {
            state.mounted.clear();
            state.eager_items.clear();
            state
                .eager_items
                .extend(hits.iter().copied().filter_map(item_id));
            return None;
        }
        let current = window.focused(cx);
        let focused = current.as_ref().and_then(|current| {
            state.mounted.iter().find_map(|item| {
                (&item.tile == current
                    || item.play.as_ref() == Some(current)
                    || item.subtitle.as_ref() == Some(current))
                .then(|| item.id.clone())
            })
        });
        let hovered = state
            .mounted
            .iter()
            .filter(|item| item.hover.as_ref().is_some_and(|hover| *hover.read(cx)))
            .map(|item| item.id.clone())
            .collect();
        // A continuation can turn a small eager grid into a sparse grid while a tile is focused.
        let eager_items = std::mem::take(&mut state.eager_items);
        let eager_focus = current
            .filter(|_| !eager_items.is_empty())
            .map(|handle| (handle, eager_items));
        state.mounted.clear();
        drop(state);
        Some(Self {
            app: cx.weak_entity(),
            group,
            show_kind,
            items: hits.iter().copied().map(item_id).collect(),
            artist_subtitles: hits
                .iter()
                .map(|hit| matches!(hit, SearchHit::Collection(album) if has_album_artist_subtitle(album)))
                .collect(),
            focused,
            hovered,
            eager_focus,
            focus,
            gap: RefCell::default(),
        })
    }

    pub(super) fn has_item(&self, index: usize) -> bool {
        self.items[index].is_some()
    }

    fn handles(
        &self,
        index: usize,
        mounted: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> MountedTile {
        let item = self.items[index]
            .as_ref()
            .expect("clipped tile has a catalog id");
        let (kind, id, has_play) = match item {
            SearchResultId::Artist(id) => ("Artist", id, false),
            SearchResultId::Album(id) => ("Album", id, true),
            SearchResultId::Playlist(id) => ("Playlist", id, true),
            _ => unreachable!(),
        };
        let key = hit_key(self.group, kind, id);
        let hover = mounted.then(|| result_hover(&key, window, cx));
        let subtitle_id = artwork_subtitle_id(&key);
        let key = ElementId::from(key);
        // GPUI scopes RenderOnce state by type. Reuse the handles of the tile
        // link and its nested controls when a proxy becomes focused.
        let (tile, play, subtitle) = window.with_element_namespace(type_name::<Link>(), |window| {
            let tile = window
                .use_keyed_state(key.clone(), cx, |_, cx| cx.focus_handle())
                .read(cx)
                .clone();
            let (play, subtitle) = window.with_element_namespace(key.clone(), |window| {
                let play = has_play.then(|| {
                    window.with_element_namespace(type_name::<CollectionPlay>(), |window| {
                        CollectionPlay::focus_handle(key, window, cx)
                    })
                });
                let subtitle = self.artist_subtitles[index].then(|| {
                    window.with_element_namespace(type_name::<Link>(), |window| {
                        window
                            .use_keyed_state(subtitle_id, cx, |_, cx| cx.focus_handle())
                            .read(cx)
                            .clone()
                    })
                });
                (play, subtitle)
            });
            (tile, play, subtitle)
        });
        let mounted = MountedTile {
            id: item.clone(),
            tile,
            play,
            subtitle,
            hover,
        };
        self.focus.borrow_mut().mounted.push(mounted.clone());
        mounted
    }

    fn close_gap(&self, window: &mut Window, cx: &mut App) -> [Option<AnyElement>; 2] {
        let Some(gap) = self.gap.borrow_mut().close() else {
            return [None, None];
        };
        let first = self.handles(gap.start, false, window, cx);
        let last = if gap.len() == 1 {
            first.subtitle.or(first.play)
        } else {
            let last = self.handles(gap.end - 1, false, window, cx);
            last.subtitle.or(last.play).or(Some(last.tile))
        };
        // Both entrances are registered in place, before the next materialized tile.
        [Some(first.tile), last].map(|handle| {
            handle.map(|handle| {
                div()
                    .id(ElementId::from(&handle))
                    .size_0()
                    .track_focus(&handle.tab_stop(true))
                    .into_any_element()
            })
        })
    }

    pub(super) fn retain(self: Rc<Self>, index: usize, tile: AnyElement) -> AnyElement {
        div()
            .relative()
            .child(div().absolute().size_0().child(viewport_elements(
                gpui_kit::size(px(0.).into(), px(0.).into()),
                move |_, window, cx| {
                    let gap = self.close_gap(window, cx);
                    if self.has_item(index) {
                        self.handles(index, false, window, cx);
                    }
                    gap
                },
            )))
            .child(tile)
            .into_any_element()
    }

    pub(super) fn reserve(
        self: Rc<Self>,
        index: usize,
        width: Pixels,
        side: Pixels,
        caption: Pixels,
        rem: Pixels,
        opacity: f32,
    ) -> AnyElement {
        let height = side + caption + (ARTWORK_TILE_PADDING * 2. + ARTWORK_TILE_GAP).to_pixels(rem);
        // Keep flex-wrap geometry without laying out an outer cell for clipped tiles.
        // Materialized cells retain the original opacity wrapper.
        viewport_elements(
            gpui_kit::size(width.into(), height.into()),
            move |bounds, window, cx| {
                let item = self.items[index]
                    .as_ref()
                    .expect("clipped tile has a catalog id");
                let retained_focus =
                    self.eager_focus
                        .as_ref()
                        .is_some_and(|(focused, eager_items)| {
                            if !eager_items.contains(item) {
                                return false;
                            }
                            let tile = self.handles(index, false, window, cx);
                            &tile.tile == focused
                                || tile.play.as_ref() == Some(focused)
                                || tile.subtitle.as_ref() == Some(focused)
                        });
                if retained_focus
                    || self.focused.as_ref() == Some(item)
                    || self.hovered.contains(item)
                    || window
                        .content_mask()
                        .bounds
                        .dilate(side)
                        .intersects(&bounds)
                {
                    let [first, last] = self.close_gap(window, cx);
                    self.handles(index, true, window, cx);
                    let body = self
                        .app
                        .update(cx, |app, cx| {
                            let hit = app.library_hit(item)?;
                            let caption = if self.show_kind {
                                ArtworkCaption::KindAndCreator
                            } else {
                                ArtworkCaption::Creator
                            };
                            Some(artwork_grid_cell(
                                width,
                                opacity,
                                artwork_tile_with_layout(
                                    app,
                                    self.group,
                                    hit,
                                    ArtworkTileSlot::eager(width),
                                    caption,
                                    window,
                                    cx,
                                )
                                .into_any_element(),
                            ))
                        })
                        .ok()
                        .flatten();
                    [first, last, body]
                } else {
                    self.gap.borrow_mut().visit(index);
                    let [first, last] = if index + 1 == self.items.len() {
                        self.close_gap(window, cx)
                    } else {
                        [None, None]
                    };
                    [first, last, None]
                }
            },
        )
        .into_any_element()
    }
}

fn item_id(hit: SearchHit<'_>) -> Option<SearchResultId> {
    match hit {
        SearchHit::Artist(artist) => Some(SearchResultId::Artist(artist.id.to_owned())),
        SearchHit::Collection(collection) => Some(SearchResultId::collection(collection)),
        _ => None,
    }
}
