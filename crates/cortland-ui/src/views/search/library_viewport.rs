use super::{SearchHit, hit_key, result_hover};
use crate::{
    app::CortlandApp,
    components::{
        artwork_tile::{artwork_subtitle_id, has_album_artist_subtitle},
        collection_play::CollectionPlay,
        viewport_visual::{OffscreenGap, viewport_elements},
    },
};
use cortland_core::SearchResultId;
use gpui_kit::{base::Link, *};
use std::{any::type_name, cell::RefCell, collections::HashSet, rc::Rc};

#[path = "library_songs.rs"]
mod library_songs;
pub(super) use library_songs::SongViewport;

#[derive(Default)]
struct LibraryFocus {
    mounted: Vec<MountedItem>,
    accessibility: bool,
    eager_items: HashSet<SearchResultId>,
}

#[derive(Clone)]
struct MountedItem {
    index: usize,
    id: SearchResultId,
    tile: FocusHandle,
    play: Option<FocusHandle>,
    subtitle: Option<FocusHandle>,
    hover: Option<Entity<bool>>,
}

/// Finds the row again at prepaint, when the rendered borrow has ended.
pub(super) type FindHit = for<'a> fn(&'a CortlandApp, &SearchResultId) -> Option<SearchHit<'a>>;

pub(super) struct LibraryViewport {
    app: WeakEntity<CortlandApp>,
    group: &'static str,
    items: Vec<Option<SearchResultId>>,
    artist_subtitles: Vec<bool>,
    focus: Rc<RefCell<LibraryFocus>>,
    focused: Option<SearchResultId>,
    hovered: Vec<SearchResultId>,
    /// Where the focused and hovered items last appeared.
    retained: Vec<(SearchResultId, usize)>,
    eager_focus: Option<(FocusHandle, HashSet<SearchResultId>)>,
    gap: RefCell<OffscreenGap>,
}

impl LibraryViewport {
    pub(super) fn prepare(
        group: &'static str,
        hits: &[SearchHit<'_>],
        defer: bool,
        window: &mut Window,
        cx: &mut Context<CortlandApp>,
    ) -> Option<Self> {
        let focus = window
            .use_keyed_state(
                (ElementId::from("library-result-focus"), group),
                cx,
                |_, _| Rc::new(RefCell::new(LibraryFocus::default())),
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
        let hovered: Vec<_> = state
            .mounted
            .iter()
            .filter(|item| item.hover.as_ref().is_some_and(|hover| *hover.read(cx)))
            .map(|item| item.id.clone())
            .collect();
        let retained = state
            .mounted
            .iter()
            .filter(|item| focused.as_ref() == Some(&item.id) || hovered.contains(&item.id))
            .map(|item| (item.id.clone(), item.index))
            .collect();
        // A continuation can turn a small eager list into a sparse list while an item is focused.
        let eager_items = std::mem::take(&mut state.eager_items);
        let eager_focus = current
            .filter(|_| !eager_items.is_empty())
            .map(|handle| (handle, eager_items));
        state.mounted.clear();
        drop(state);
        Some(Self {
            app: cx.weak_entity(),
            group,
            items: hits.iter().copied().map(item_id).collect(),
            artist_subtitles: hits
                .iter()
                .map(|hit| matches!(hit, SearchHit::Collection(album) if has_album_artist_subtitle(album)))
                .collect(),
            focused,
            hovered,
            retained,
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
    ) -> MountedItem {
        let item = self.items[index]
            .as_ref()
            .expect("clipped result has a catalog id");
        self.item_handles(
            index,
            item,
            self.artist_subtitles[index],
            mounted,
            window,
            cx,
        )
    }

    fn item_handles(
        &self,
        index: usize,
        item: &SearchResultId,
        artist_subtitle: bool,
        mounted: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> MountedItem {
        let (kind, id, has_play) = match item {
            SearchResultId::Artist(id) => (crate::labels::ARTIST.text(), id, false),
            SearchResultId::Album(id) => (crate::labels::ALBUM.text(), id, true),
            SearchResultId::Playlist(id) => (crate::labels::PLAYLIST.text(), id, true),
            SearchResultId::Song(id) => (crate::labels::SONG.text(), id, false),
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
                let subtitle = artist_subtitle.then(|| {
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
        let mounted = MountedItem {
            index,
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
        [Some(first.tile), last].map(|handle| handle.map(focus_proxy))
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
        extent: Size<Length>,
        nearby: Pixels,
        find: FindHit,
        build: impl FnOnce(
            &CortlandApp,
            SearchHit<'_>,
            &mut Window,
            &mut Context<CortlandApp>,
        ) -> AnyElement
        + 'static,
    ) -> AnyElement {
        // Preserve layout and tab order without mounting controls for clipped results.
        viewport_elements(extent, move |bounds, window, cx| {
            let item = self.items[index]
                .as_ref()
                .expect("clipped result has a catalog id");
            let retained_focus = self
                .eager_focus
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
                    .dilate(nearby)
                    .intersects(&bounds)
            {
                let [first, last] = self.close_gap(window, cx);
                self.handles(index, true, window, cx);
                let body = self
                    .app
                    .update(cx, |app, cx| {
                        let hit = find(app, item)?;
                        Some(build(app, hit, window, cx))
                    })
                    .ok()
                    .flatten();
                [first, last, body]
            } else {
                self.gap.borrow_mut().visit(index..index + 1);
                let [first, last] = if index + 1 == self.items.len() {
                    self.close_gap(window, cx)
                } else {
                    [None, None]
                };
                [first, last, None]
            }
        })
        .into_any_element()
    }
}

/// Lets keyboard traversal enter a clipped run without mounting its controls.
fn focus_proxy(handle: FocusHandle) -> AnyElement {
    div()
        .id(ElementId::from(&handle))
        .size_0()
        .track_focus(&handle.tab_stop(true))
        .into_any_element()
}

fn item_id(hit: SearchHit<'_>) -> Option<SearchResultId> {
    match hit {
        SearchHit::Artist(artist) => Some(SearchResultId::Artist(artist.id.to_owned())),
        SearchHit::Collection(collection) => Some(SearchResultId::collection(collection)),
        SearchHit::Song(track, _) if track.is_playable() => {
            Some(SearchResultId::Song(track.id.clone()))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::{SearchHit, SearchResultId, item_id};

    #[test]
    fn only_playable_songs_get_keyboard_proxies() {
        let mut track = cortland_core::sample_library().default_collection().tracks[0].clone();
        let id = |song: &cortland_core::Track| item_id(SearchHit::Song(song, "different-cover"));
        assert_eq!(id(&track), Some(SearchResultId::Song(track.id.clone())));
        track.unavailable = true;
        assert_eq!(id(&track), None);
        track.unavailable = false;
        track.id = "i.imported".into();
        assert_eq!(id(&track), None);
    }
}
