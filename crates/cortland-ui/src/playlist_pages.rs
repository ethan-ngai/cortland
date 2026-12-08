use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::icon,
        loading_indicator::{centered_loading_indicator, delayed_loading_opacity},
    },
    theme::ARTWORK_CORNER_FRACTION,
    views::search::{SearchHit, artwork_grid, artwork_tile_grid, result_link},
};
use cortland_core::{CatalogResults, CoreError, LibraryUpdate, PlaylistFolder, PlaylistPage};

struct FolderContents {
    title: Option<String>,
    folders: Vec<PlaylistFolder>,
    playlists: Vec<String>,
}

enum FolderLoad {
    Pending(u64),
    Ready(Result<FolderContents, CoreError>),
}

#[derive(Default)]
pub(super) struct PlaylistPages {
    folders: HashMap<String, FolderLoad>,
    next_request: u64,
    favorites: Option<Result<Option<String>, String>>,
    favorite_writes: HashSet<String>,
    pinned: Vec<String>,
    pin_changes_during_load: Option<Vec<(String, bool)>>,
    pins_failed: bool,
}

impl CortlandApp {
    fn select_playlist_folder(&mut self, id: String, cx: &mut Context<Self>) {
        self.navigate(
            Destination {
                stage: StageView::PlaylistFolder,
                playlist_folder_id: id,
                nav: SidebarNav::AllPlaylists,
                ..self.destination()
            },
            cx,
        );
    }

    pub(super) fn finish_personal_playlists(
        &mut self,
        favorite: Result<Option<String>, String>,
        cx: &mut Context<Self>,
    ) {
        let previously_loaded = favorite
            .as_ref()
            .ok()
            .and_then(Option::as_deref)
            .filter(|id| self.favorite_playlist_id() != Some(*id))
            .filter(|id| self.collection_load_complete(id))
            .and_then(|id| self.library.collection(id));
        if let Some(collection) = previously_loaded {
            self.favorite_tracks = collection
                .tracks
                .iter()
                .map(|track| track.id.clone())
                .collect();
        }
        self.playlist_pages.favorites = Some(favorite);
        if self.stage_view == StageView::FavoriteSongs {
            self.load_playlist_page(cx);
        }
        if let Some(id) = self.favorite_playlist_id() {
            self.load_collection(id.to_owned(), cx);
        }
    }

    pub(crate) fn favorite_playlist_id(&self) -> Option<&str> {
        self.playlist_pages
            .favorites
            .as_ref()?
            .as_ref()
            .ok()?
            .as_deref()
    }

    fn playlist_folder_key(&self) -> String {
        match self.stage_view {
            StageView::PlaylistFolder => self.active_playlist_folder_id.clone(),
            _ => String::new(),
        }
    }

    pub(super) fn load_playlist_page(&mut self, cx: &mut Context<Self>) {
        if !self.is_live() {
            return;
        }
        if self.stage_view == StageView::FavoriteSongs {
            if let Some(Ok(Some(id))) = self.playlist_pages.favorites.clone() {
                self.open_favorite_playlist(&id, cx);
            }
            return;
        }
        let key = self.playlist_folder_key();
        if self.playlist_pages.folders.contains_key(&key) {
            return;
        }
        self.playlist_pages.next_request += 1;
        let request = self.playlist_pages.next_request;
        self.playlist_pages
            .folders
            .insert(key.clone(), FolderLoad::Pending(request));
        let requested = key.clone();
        self.catalog_request(
            cx,
            move |provider| provider.playlist_folder((!requested.is_empty()).then_some(&requested)),
            move |app, result, _| {
                if !matches!(app.playlist_pages.folders.get(&key), Some(FolderLoad::Pending(active)) if *active == request) {
                    return;
                }
                let result = result.map(|PlaylistPage { folder_title, folders, playlists, .. }| {
                    let playlist_ids: Vec<_> = playlists.iter().map(|item| item.id.clone()).collect();
                    app.cache_browse_results(CatalogResults {
                            library_playlist_ids: playlist_ids.iter().cloned().collect(),
                            collections: playlists,
                            ..CatalogResults::default()
                        });
                    FolderContents { title: folder_title, folders, playlists: playlist_ids }
                });
                app.playlist_pages.folders.insert(key, FolderLoad::Ready(result));
            },
        );
    }

    pub(super) fn retry_playlist_page(&mut self, cx: &mut Context<Self>) {
        let key = self.playlist_folder_key();
        if matches!(
            self.playlist_pages.folders.get(&key),
            Some(FolderLoad::Ready(Err(_)))
        ) {
            self.playlist_pages.folders.remove(&key);
        }
        if self.stage_view == StageView::FavoriteSongs
            || self.stage_view == StageView::AllPlaylists
                && self.personal_playlists_error().is_some()
        {
            self.playlist_pages.favorites = None;
            self.load_personal_playlists(cx);
        }
        self.load_playlist_page(cx);
        cx.notify();
    }

    pub(super) fn refresh_playlist_root(&mut self, cx: &mut Context<Self>) {
        self.playlist_pages.folders.remove("");
        if self.stage_view == StageView::AllPlaylists {
            self.load_playlist_page(cx);
        }
    }

    pub(crate) fn favorite_write_pending(&self, id: &str) -> bool {
        self.playlist_pages.favorite_writes.contains(id)
    }

    pub(crate) fn toggle_favorite_track(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.is_live() {
            if !self.favorite_tracks.remove(id) {
                self.favorite_tracks.insert(id.to_owned());
            }
            cx.notify();
            return;
        }
        let id = id.to_owned();
        if !self.playlist_pages.favorite_writes.insert(id.clone()) {
            return;
        }
        let favorite = !self.is_track_favorited(&id);
        let song = SearchResultId::Song(id.clone());
        let auto_add = favorite && self.app_settings().library.auto_add_favorites_to_library;
        let update = if favorite {
            LibraryUpdate::Favorite(song.clone())
        } else {
            LibraryUpdate::UnfavoriteSong(id.clone())
        };
        self.request_library_update(cx, update, move |app, result, cx| {
            app.playlist_pages.favorite_writes.remove(&id);
            if let Err(error) = result {
                app.playback_error = Some(error.to_string());
                return;
            }
            if favorite {
                app.favorite_tracks.insert(id);
            } else {
                app.favorite_tracks.remove(&id);
            }
            if let Some(playlist) = app.favorite_playlist_id() {
                app.refresh_edited_playlist(playlist.to_owned(), cx);
            } else {
                app.load_personal_playlists(cx);
            }
            app.invalidate_library_sections(cx);
            if auto_add && !app.added_items.contains(&song) && !app.known_library_item(&song) {
                app.request_library_update(
                    cx,
                    LibraryUpdate::Add(song.clone()),
                    move |app, result, cx| match result {
                        Ok(()) => {
                            app.added_items.insert(song);
                            app.invalidate_library_sections(cx);
                        }
                        Err(error) => {
                            app.playback_error = Some(format!(
                                "Favorited song, but couldn’t add it to your library. {error}"
                            ));
                        }
                    },
                );
            }
        });
        cx.notify();
    }

    pub(crate) fn load_playlist_pins(&mut self, cx: &mut Context<Self>) {
        if !self.is_live() || self.playlist_pages.pin_changes_during_load.is_some() {
            return;
        }
        self.playlist_pages.pins_failed = false;
        self.playlist_pages.pin_changes_during_load = Some(Vec::new());
        self.catalog_request(
            cx,
            |provider| provider.pinned_playlists(),
            |app, result, _| {
                let changes = app
                    .playlist_pages
                    .pin_changes_during_load
                    .take()
                    .unwrap_or_default();
                let Ok(collections) = result else {
                    app.playlist_pages.pins_failed = true;
                    return;
                };
                let mut ids: Vec<_> = collections.iter().map(|item| item.id.clone()).collect();
                app.cache_browse_results(CatalogResults {
                    library_playlist_ids: ids.iter().cloned().collect(),
                    collections,
                    ..CatalogResults::default()
                });
                // Keep writes confirmed while the startup snapshot was in flight.
                for (id, pinned) in changes {
                    set_pinned(&mut ids, &id, pinned);
                }
                app.playlist_pages.pinned = ids;
            },
        );
    }

    pub(crate) fn pins_loading(&self) -> bool {
        self.playlist_pages.pin_changes_during_load.is_some()
    }

    pub(crate) fn pins_failed(&self) -> bool {
        self.playlist_pages.pins_failed
    }

    pub(super) fn playlist_pin_ids(&self) -> &[String] {
        &self.playlist_pages.pinned
    }

    pub(crate) fn pinned_playlists(&self) -> impl Iterator<Item = &Collection> {
        self.playlist_pin_ids()
            .iter()
            .filter_map(|id| self.library.collection(id))
            .filter(|item| item.kind == CollectionKind::Playlist)
    }

    pub(super) fn playlist_can_pin(&self, id: &str) -> bool {
        self.library
            .collection(id)
            .is_some_and(|item| item.kind == CollectionKind::Playlist)
            && (!self.is_live() || self.is_personal_playlist(id))
    }

    pub(super) fn set_playlist_pin(&mut self, id: &str, pinned: bool, cx: &mut Context<Self>) {
        if !self.playlist_can_pin(id) {
            return;
        }
        if let Some(changes) = &mut self.playlist_pages.pin_changes_during_load {
            changes.push((id.to_owned(), pinned));
        }
        set_pinned(&mut self.playlist_pages.pinned, id, pinned);
        cx.notify();
    }

    pub(super) fn render_playlist_page(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme();
        let loading = |label: &'static str, window: &mut Window, cx: &mut App| {
            let opacity = delayed_loading_opacity(
                label.into(),
                Duration::from_millis(180),
                theme.reduce_motion,
                window,
                cx,
            );
            centered_loading_indicator(&theme, label, opacity)
        };
        let fallback = |text| {
            div()
                .text_color(theme.text_secondary)
                .child(text)
                .into_any_element()
        };
        if self.stage_view == StageView::FavoriteSongs {
            let content = match &self.playlist_pages.favorites {
                Some(Err(error)) => self.playlist_error(error, cx),
                Some(Ok(_)) => fallback("Favorite Songs is unavailable in your library."),
                None if self.is_live() => {
                    return div()
                        .relative()
                        .size_full()
                        .child(loading("Loading Favorite Songs", window, cx))
                        .into_any_element();
                }
                None => fallback("Connect Apple Music to see your Favorite Songs."),
            };
            return self.browse_page("Favorite Songs", content, window);
        }

        let key = self.playlist_folder_key();
        let root = key.is_empty();
        let folder_result = match self.playlist_pages.folders.get(&key) {
            Some(FolderLoad::Ready(result)) => Some(result),
            _ => None,
        };
        let folder = folder_result.and_then(|result| result.as_ref().ok());
        let title = if root {
            "All Playlists"
        } else {
            folder
                .and_then(|folder| folder.title.as_deref())
                .unwrap_or("Playlist Folder")
        };
        let folders = folder.map_or(&[][..], |folder| folder.folders.as_slice());
        let mut playlists: Vec<_> = if root {
            self.personal_playlists()
        } else {
            folder
                .into_iter()
                .flat_map(|folder| &folder.playlists)
                .filter_map(|id| self.library.collection(id))
                .collect()
        };
        if root && let Some(Ok(Some(favorite_id))) = &self.playlist_pages.favorites {
            playlists.sort_by_key(|playlist| &playlist.id != favorite_id);
        }
        let pending = self.is_live()
            && (folder_result.is_none() || root && self.playlist_pages.favorites.is_none());
        let mut content = div().flex().flex_col().gap_6();
        if let Some(Err(error)) = folder_result {
            content = content.child(self.catalog_error_status(error, cx));
        }
        if root && let Some(error) = self.personal_playlists_error() {
            content = content.child(self.playlist_error(&error, cx));
        }
        if !folders.is_empty() {
            content = content.child(artwork_tile_grid(
                self,
                "playlist-folder-grid",
                folders.len(),
                window,
                cx,
                |index, width, window, cx| {
                    self.render_playlist_folder(&folders[index], width, window, cx)
                },
            ));
        }
        if !playlists.is_empty() {
            content = content.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_3()
                    .when(root, |grid| {
                        grid.child(
                            div()
                                .text_lg()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("My Playlists"),
                        )
                    })
                    .child(artwork_grid(
                        self,
                        "personal-playlists",
                        playlists.into_iter().map(SearchHit::Collection),
                        false,
                        window,
                        cx,
                    )),
            );
        } else if !pending
            && !matches!(folder_result, Some(Err(_)))
            && folders.is_empty()
            && self.personal_playlists_error().is_none()
        {
            content = content.child(fallback("No playlists."));
        }
        div()
            .relative()
            .size_full()
            .child(self.browse_page(title.to_owned(), content.into_any_element(), window))
            .when(pending, |page| {
                page.child(loading("Loading playlists", window, cx))
            })
            .into_any_element()
    }

    fn playlist_error(&self, error: &str, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .items_center()
            .gap_3()
            .text_color(self.theme().text_secondary)
            .child(error.to_owned())
            .child(
                gpui_kit::base::Link::new("retry-playlist-library")
                    .child("Retry")
                    .text_color(self.theme().accent_text)
                    .on_click(cx.listener(|app, _, _, cx| app.retry_playlist_page(cx))),
            )
            .into_any_element()
    }

    fn render_playlist_folder(
        &self,
        folder: &PlaylistFolder,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme();
        let target = folder.id.clone();
        let (link, _) = result_link(
            format!("playlist-folder-{}", folder.id).into(),
            theme,
            false,
            None,
            window,
            move |app, _, cx| app.select_playlist_folder(target.clone(), cx),
            cx,
        );
        let side = (width - px(16.)).max(px(1.));
        link.w_full()
            .child(
                div()
                    .p_2()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .child(
                        div()
                            .size(side)
                            .rounded(side * ARTWORK_CORNER_FRACTION)
                            .bg(theme.accent_soft)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(icon(CortlandIcon::Folder, side * 0.35, theme.accent_text)),
                    )
                    .child(
                        div()
                            .truncate()
                            .text_sm()
                            .font_weight(FontWeight::MEDIUM)
                            .child(folder.title.clone()),
                    ),
            )
            .into_any_element()
    }
}

fn set_pinned(ids: &mut Vec<String>, id: &str, pinned: bool) {
    if !pinned {
        ids.retain(|pin| pin != id);
    } else if !ids.iter().any(|pin| pin == id) {
        ids.push(id.to_owned());
    }
}
