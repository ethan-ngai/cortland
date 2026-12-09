use super::*;
use crate::components::item_menu::{ItemMenu, MenuAction, MenuRow, MenuSubject, MenuTarget};
use cortland_core::{LibraryUpdate, SearchResultId};

pub(super) type ShareHandler = Box<dyn FnMut(&str, &str, Point<Pixels>, &Window)>;

impl CortlandApp {
    pub(crate) fn page_menu_target(&self) -> Option<MenuTarget> {
        match self.stage_view {
            StageView::Collection => self.active_collection().map(MenuTarget::collection),
            StageView::Artist => self
                .active_artist()
                .map(|artist| MenuTarget::artist(&artist.id)),
            StageView::TopSongs
            | StageView::UpcomingConcerts
            | StageView::Albums
            | StageView::SinglesAndEps
            | StageView::SimilarArtists
            | StageView::FeaturedPlaylists
            | StageView::TopMusicVideos
            | StageView::FeaturedMusicVideos
            | StageView::FeaturedAlbums
            | StageView::LiveAlbums
            | StageView::CompilationAlbums
            | StageView::AppearsOn
            | StageView::Search
            | StageView::SearchSection(_)
            | StageView::Discovery(_)
            | StageView::Library(_)
            | StageView::AllPlaylists
            | StageView::FavoriteSongs
            | StageView::PlaylistFolder => None,
        }
    }

    pub fn set_share_handler(
        &mut self,
        handler: impl FnMut(&str, &str, Point<Pixels>, &Window) + 'static,
    ) {
        self.share_handler = Some(Box::new(handler));
    }

    pub(crate) fn page_share_link(&self, target: &MenuTarget) -> Option<(&str, &str)> {
        self.share_handler.as_ref()?;
        let (url, title) = match &target.item {
            SearchResultId::Artist(id) => {
                let artist = self.library.artist(id)?;
                (artist.web_url.as_deref()?, artist.name.as_str())
            }
            SearchResultId::Album(id) => {
                let album = self.library.collection(id)?;
                (
                    album.album_details.as_ref()?.url.as_deref()?,
                    album.title.as_str(),
                )
            }
            SearchResultId::Playlist(id) => {
                let playlist = self.library.collection(id)?;
                (
                    playlist.playlist_share_url.as_deref()?,
                    playlist.title.as_str(),
                )
            }
            SearchResultId::Song(_) | SearchResultId::MusicVideo(_) => return None,
        };
        url.starts_with("https://music.apple.com/")
            .then_some((url, title))
    }

    pub(crate) fn share_page(
        &mut self,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((url, title)) = self
            .page_menu_target()
            .and_then(|target| self.page_share_link(&target))
            .map(|(url, title)| (url.to_owned(), title.to_owned()))
        {
            self.close_item_menu(window, cx);
            self.tooltips.dismiss(cx);
            if let Some(handler) = &mut self.share_handler {
                handler(&url, &title, position, window);
            }
        }
    }

    pub(crate) fn open_item_menu(
        &mut self,
        target: MenuTarget,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open() {
            return;
        }
        self.open_menu(MenuSubject::Item(Rc::new(target)), position, window, cx);
    }

    pub(crate) fn account_menu_open(&self) -> bool {
        self.item_menu.open && matches!(self.item_menu.subject, Some(MenuSubject::Account(_)))
    }

    pub(crate) fn toggle_account_menu(
        &mut self,
        bounds: Rc<std::cell::Cell<Bounds<Pixels>>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.account_menu_open() {
            self.close_item_menu(window, cx);
        } else if !self.settings_open() {
            self.open_menu(MenuSubject::Account(bounds), Point::default(), window, cx);
        }
    }

    fn open_menu(
        &mut self,
        subject: MenuSubject,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.tooltips.dismiss(cx);
        let previous_focus = if self.item_menu.open {
            self.item_menu.previous_focus.clone()
        } else {
            window.focused(cx)
        };
        self.item_menu = ItemMenu {
            selected: matches!(subject, MenuSubject::Account(_)).then_some(0),
            subject: Some(subject),
            position,
            previous_focus,
            open: true,
            serial: self.item_menu.serial + 1,
            ..ItemMenu::default()
        };
        self.focus_handle.focus(window, cx);
        cx.notify();
    }

    pub(crate) fn close_item_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.item_menu.open {
            return;
        }
        self.item_menu.open = false;
        if let Some(previous_focus) = self.item_menu.previous_focus.take() {
            previous_focus.focus(window, cx);
        }
        cx.notify();
    }

    pub(crate) fn item_menu_rows(&self, subject: &MenuSubject, cx: &App) -> Vec<MenuRow> {
        use MenuAction::*;
        let MenuSubject::Item(target) = subject else {
            return vec![MenuRow::new("Settings", Settings)];
        };
        let item = &target.item;
        if self.item_menu.playlists {
            let mut rows = vec![MenuRow::new("Back", Back)];
            rows.extend(self.editable_playlists().map(|playlist| {
                MenuRow::new(playlist.title.clone(), AppendTo(playlist.id.clone()))
            }));
            if rows.len() == 1 {
                rows.push(MenuRow::disabled("No editable playlists"));
            }
            return rows;
        }
        let mut rows = Vec::new();
        if let Some(video) = &target.music_video {
            let playing = self.music_video_playback(&video.id, cx) == MusicVideoPlayback::Playing;
            let label = if playing { "Pause Video" } else { "Play Video" };
            rows.push(MenuRow::action(
                label,
                ToggleVideo { playing },
                self.can_play_music_video(),
            ));
        }
        let can_use_tracks = matches!(item, SearchResultId::Song(_))
            || target
                .collection_id()
                .is_some_and(|id| self.can_request_collection_tracks(id));
        if target.collection_id().is_some() {
            rows.push(MenuRow::action("Shuffle Play", Shuffle, can_use_tracks));
        }
        if let Some(id) = target.collection_id()
            && self.playlist_can_pin(id)
        {
            let pinned = self.playlist_pin_ids().iter().any(|pin| pin == id);
            rows.push(MenuRow::new(
                if pinned {
                    "Unpin Playlist"
                } else {
                    "Pin Playlist"
                },
                PinPlaylist(!pinned),
            ));
        }
        let has_tracks = matches!(
            item,
            SearchResultId::Album(_) | SearchResultId::Playlist(_) | SearchResultId::Song(_)
        );
        if target.queue_row.is_some() {
            rows.extend([
                MenuRow::new("Move to Play Next", MoveQueue(QueuePlacement::Next)),
                MenuRow::new("Move to End", MoveQueue(QueuePlacement::Last)),
                MenuRow::new("Remove from Queue", RemoveFromQueue),
            ]);
        } else if has_tracks {
            let can_queue = can_use_tracks && !self.playback_pending();
            rows.push(MenuRow::action(
                "Play Next",
                Queue(QueuePlacement::Next),
                can_queue,
            ));
            if self.has_upcoming_tracks() {
                rows.push(MenuRow::action(
                    "Add to Queue",
                    Queue(QueuePlacement::Last),
                    can_queue,
                ));
            }
        }
        if !matches!(item, SearchResultId::Artist(_)) {
            let in_library = self.added_items.contains(item)
                || self.known_library_item(item)
                || target.collection_id().is_some_and(|id| {
                    self.is_collection_saved(id) || self.is_personal_playlist(id)
                });
            if !in_library {
                rows.push(MenuRow::new("Add to Library", AddToLibrary));
            }
        }
        if has_tracks {
            rows.push(MenuRow::action(
                "Add to Playlist…",
                Playlists,
                can_use_tracks,
            ));
        }
        if let Some((playlist, _)) = &target.playlist_row
            && self
                .library
                .collection(playlist)
                .is_some_and(|list| list.playlist_editable)
        {
            rows.push(MenuRow::action(
                "Remove from Playlist",
                RemoveFromPlaylist,
                !self.is_live() || self.is_personal_playlist(playlist),
            ));
        }
        if !matches!(item, SearchResultId::Artist(_)) {
            rows.push(if self.suggested_less.contains(item) {
                MenuRow::action("Suggested Less", SuggestLess, false)
            } else {
                MenuRow::new("Suggest Less", SuggestLess)
            });
        }
        if target.music_video.is_some() {
            return rows;
        }
        if let SearchResultId::Song(id) = item {
            let label = if self.is_track_favorited(id) {
                "Remove from Favorites"
            } else {
                "Favorite"
            };
            rows.push(MenuRow::action(
                label,
                Favorite,
                !self.favorite_write_pending(id),
            ));
            return rows;
        }
        let favorite = match item {
            SearchResultId::Artist(id) => self.is_artist_favorited(id),
            _ => self.favorite_collections.contains(item),
        };
        rows.push(if favorite && self.is_live() {
            MenuRow::action("Favorited", Favorite, false)
        } else if favorite {
            MenuRow::new("Remove from Favorites", Favorite)
        } else {
            MenuRow::new("Favorite", Favorite)
        });
        rows
    }

    pub(crate) fn run_menu_action(
        &mut self,
        action: MenuAction,
        subject: &MenuSubject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match subject {
            MenuSubject::Account(_) => self.open_settings(window, cx),
            MenuSubject::Item(target) => self.run_item_action(action, target, window, cx),
        }
    }

    fn run_item_action(
        &mut self,
        action: MenuAction,
        target: &MenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use MenuAction::*;
        if !self.item_menu.open {
            return;
        }
        if matches!(action, Playlists | Back) {
            self.item_menu.playlists = matches!(action, Playlists);
            self.item_menu.selected = None;
            self.item_menu.scroll.set_offset(point(px(0.), px(0.)));
            cx.notify();
            return;
        }
        self.close_item_menu(window, cx);
        match action {
            ToggleVideo { .. } => {
                if let Some(video) = &target.music_video {
                    self.play_music_video(video.clone(), cx);
                }
            }
            Shuffle => {
                if let Some(id) = target.collection_id() {
                    self.request_collection_play(id, true, cx);
                }
            }
            Queue(placement) => {
                if !self.playback_pending() {
                    self.with_menu_tracks(target, cx, move |app, tracks, cx| {
                        app.enqueue_item_tracks(tracks, placement, cx);
                    });
                }
            }
            MoveQueue(placement) => {
                if let Some((generation, occurrence)) = target.queue_row {
                    self.move_upcoming_track_to_edge(generation, occurrence, placement, cx);
                }
            }
            RemoveFromQueue => {
                if let Some((generation, occurrence)) = target.queue_row {
                    self.remove_upcoming(generation, occurrence, cx);
                }
            }
            Favorite if let SearchResultId::Song(id) = &target.item => {
                self.toggle_favorite_track(id, cx);
            }
            AppendTo(playlist) if self.is_live() => {
                let target_data = target.clone();
                self.with_menu_tracks(target, cx, move |app, tracks, cx| {
                    if app.editable_playlists().any(|item| item.id == playlist) {
                        let update = LibraryUpdate::AppendTracks {
                            playlist: playlist.clone(),
                            songs: tracks.into_iter().map(|track| track.id).collect(),
                        };
                        app.write_item_update(AppendTo(playlist), &target_data, update, cx);
                    }
                });
            }
            RemoveFromPlaylist if self.is_live() => {
                if let Some((playlist, _)) = &target.playlist_row {
                    let target = target.clone();
                    self.with_collection_loaded(
                        playlist,
                        cx,
                        move |app, result, cx| match result {
                            Ok(()) => app.request_item_update(RemoveFromPlaylist, &target, cx),
                            Err(error) => app.playback_error = Some(error.to_string()),
                        },
                    );
                }
            }
            action if self.is_live() => self.request_item_update(action, target, cx),
            action => self.apply_item_update(action, target, cx),
        }
    }

    fn editable_playlists(&self) -> impl Iterator<Item = &Collection> {
        self.library
            .collections()
            .iter()
            .filter(|collection| self.playlist_can_edit(collection))
    }

    pub(super) fn playlist_can_edit(&self, collection: &Collection) -> bool {
        collection.kind == CollectionKind::Playlist
            && collection.playlist_editable
            && (!self.is_live() || self.is_personal_playlist(&collection.id))
    }

    fn menu_tracks(&self, target: &MenuTarget) -> Vec<Track> {
        if let Some(id) = target.collection_id() {
            return self
                .library
                .collection(id)
                .filter(|_| self.collection_load_complete(id))
                .map_or_else(Vec::new, |collection| collection.tracks.clone());
        }
        match &target.item {
            SearchResultId::Song(id) => self
                .queue_song_details(id, target.artist_song.as_ref())
                .into_iter()
                .collect(),
            _ => Vec::new(),
        }
    }

    fn with_menu_tracks(
        &mut self,
        target: &MenuTarget,
        cx: &mut Context<Self>,
        complete: impl FnOnce(&mut Self, Vec<Track>, &mut Context<Self>) + 'static,
    ) {
        let collection_id = target.collection_id();
        let target = target.clone();
        let complete =
            move |app: &mut Self, result: cortland_core::CoreResult<()>, cx: &mut Context<Self>| {
                let tracks = app.menu_tracks(&target);
                match result {
                    Ok(()) if !tracks.is_empty() => complete(app, tracks, cx),
                    Ok(()) => app.playback_error = Some("No playable tracks.".into()),
                    Err(error) => app.playback_error = Some(error.to_string()),
                }
            };
        match collection_id {
            Some(id) => self.with_collection_loaded(id, cx, complete),
            None => complete(self, Ok(()), cx),
        }
    }

    fn remove_demo_playlist_row(&mut self, target: &MenuTarget) {
        let SearchResultId::Song(id) = &target.item else {
            return;
        };
        let Some((playlist, index)) = &target.playlist_row else {
            return;
        };
        if self.is_live() {
            return;
        }
        if let Some(tracks) = self.library.matching_collection_tracks_mut(|collection| {
            collection.id == *playlist
                && collection.playlist_editable
                && collection
                    .tracks
                    .get(*index)
                    .is_some_and(|track| track.id == *id)
        }) {
            let track = tracks.remove(*index);
            self.queued_track_details.insert(track.id.clone(), track);
        }
    }

    fn request_item_update(
        &mut self,
        action: MenuAction,
        target: &MenuTarget,
        cx: &mut Context<Self>,
    ) {
        let item = target.item.clone();
        let update = match &action {
            MenuAction::AddToLibrary => LibraryUpdate::Add(item),
            MenuAction::Favorite => LibraryUpdate::Favorite(item),
            MenuAction::SuggestLess => LibraryUpdate::SuggestLess(
                item,
                target
                    .collection_id()
                    .is_some_and(|id| self.is_personal_playlist(id)),
            ),
            MenuAction::PinPlaylist(pinned) => {
                let Some(id) = target
                    .collection_id()
                    .filter(|id| self.playlist_can_pin(id))
                else {
                    return;
                };
                LibraryUpdate::SetPlaylistPin {
                    id: id.to_owned(),
                    pinned: *pinned,
                }
            }
            MenuAction::RemoveFromPlaylist => {
                let Some((playlist, index)) = &target.playlist_row else {
                    return;
                };
                let Some(collection) = self.library.collection(playlist).filter(|collection| {
                    collection.playlist_editable
                        && self.is_personal_playlist(playlist)
                        && self.collection_load_complete(playlist)
                        && collection.tracks.get(*index).is_some_and(
                            |track| matches!(&item, SearchResultId::Song(id) if *id == track.id),
                        )
                }) else {
                    self.playback_error =
                        Some("The playlist changed. Select the track again.".into());
                    return;
                };
                LibraryUpdate::RemovePlaylistTrack {
                    playlist: playlist.clone(),
                    index: *index,
                    visible_tracks: collection
                        .tracks
                        .iter()
                        .map(|track| track.id.clone())
                        .collect(),
                }
            }
            _ => return,
        };
        self.write_item_update(action, target, update, cx);
    }

    fn write_item_update(
        &mut self,
        action: MenuAction,
        target: &MenuTarget,
        update: LibraryUpdate,
        cx: &mut Context<Self>,
    ) {
        let target = target.clone();
        if !self.request_library_update(cx, update, move |app, result, cx| {
            if matches!(action, MenuAction::RemoveFromPlaylist)
                && let Some((playlist, _)) = &target.playlist_row
            {
                app.refresh_edited_playlist(playlist.clone(), cx);
            }
            match result {
                Ok(()) => app.apply_item_update(action, &target, cx),
                Err(error) => app.playback_error = Some(error.to_string()),
            }
        }) {
            self.playback_error = Some("A playlist edit is already in progress.".into());
        }
        cx.notify();
    }

    pub(super) fn request_library_update(
        &mut self,
        cx: &mut Context<Self>,
        update: LibraryUpdate,
        complete: impl FnOnce(&mut Self, cortland_core::CoreResult<()>, &mut Context<Self>) + 'static,
    ) -> bool {
        let playlist = match &update {
            LibraryUpdate::AppendTracks { playlist, .. }
            | LibraryUpdate::RemovePlaylistTrack { playlist, .. } => Some(playlist.clone()),
            _ => None,
        };
        if let Some(id) = &playlist
            && !self.playlist_writes.insert(id.clone())
        {
            return false;
        }
        self.catalog_request(
            cx,
            move |provider| provider.update_library(update),
            move |app, result, cx| {
                if let Some(id) = playlist {
                    app.playlist_writes.remove(&id);
                }
                complete(app, result, cx);
            },
        );
        true
    }

    pub(super) fn apply_item_update(
        &mut self,
        action: MenuAction,
        target: &MenuTarget,
        cx: &mut Context<Self>,
    ) {
        let library_changed = matches!(action, MenuAction::AddToLibrary | MenuAction::Favorite);
        match action {
            MenuAction::AddToLibrary => {
                self.added_items.insert(target.item.clone());
                if let Some(id) = target.collection_id() {
                    self.saved_collections.insert(id.to_owned());
                }
                if self.is_live() && matches!(target.item, SearchResultId::Playlist(_)) {
                    self.load_personal_playlists(cx);
                    self.refresh_playlist_root(cx);
                }
            }
            MenuAction::Favorite => match &target.item {
                SearchResultId::Artist(id) => {
                    if self.is_live() || !self.favorite_artists.remove(id) {
                        self.favorite_artists.insert(id.clone());
                    }
                }
                item => {
                    if self.is_live() || !self.favorite_collections.remove(item) {
                        self.favorite_collections.insert(item.clone());
                    }
                }
            },
            MenuAction::SuggestLess => {
                self.suggested_less.insert(target.item.clone());
            }
            MenuAction::PinPlaylist(pinned) => {
                if let Some(id) = target.collection_id() {
                    self.set_playlist_pin(id, pinned, cx);
                }
            }
            MenuAction::AppendTo(playlist) => {
                if self.is_live() {
                    self.refresh_edited_playlist(playlist, cx);
                } else if self.editable_playlists().any(|item| item.id == playlist) {
                    let tracks = self.menu_tracks(target);
                    if let Some(playlist_tracks) =
                        self.library.matching_collection_tracks_mut(|item| {
                            item.id == playlist && item.playlist_editable
                        })
                    {
                        playlist_tracks.extend(tracks);
                    }
                    self.load_playlist_footer(cx);
                }
            }
            MenuAction::RemoveFromPlaylist => {
                self.remove_demo_playlist_row(target);
                self.load_playlist_footer(cx);
            }
            _ => {}
        }
        if library_changed {
            self.invalidate_library_sections(cx);
        }
        cx.notify();
    }
}
