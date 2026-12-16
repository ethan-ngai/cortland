use super::*;
use crate::components::item_menu::{
    ItemMenu, MenuAction, MenuArtwork, MenuRow, MenuSubject, MenuTarget,
};
use cortland_core::{
    DiscoveryLink, LibraryUpdate, PlaylistEntry, SearchResultId, traits::LibraryRating,
};
use gpui_kit::ClipboardItem;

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

    pub(crate) fn page_link_action<'a>(
        &'a self,
        target: &'a MenuTarget,
    ) -> Option<(MenuAction, (&'a str, &'a str))> {
        let link = self.item_share_link(target)?;
        let action = if self.share_handler.is_some() {
            MenuAction::Share
        } else {
            MenuAction::CopyLink
        };
        Some((action, link))
    }

    fn item_share_link<'a>(&'a self, target: &'a MenuTarget) -> Option<(&'a str, &'a str)> {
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
            SearchResultId::Song(id) => {
                let track = self
                    .live
                    .as_ref()
                    .and_then(|live| live.track(id))
                    .filter(|track| track.web_url.is_some())
                    .or_else(|| self.library_track(id))
                    .or_else(|| self.current_track().filter(|track| track.id == *id))?;
                (track.web_url.as_deref()?, track.title.as_str())
            }
            SearchResultId::MusicVideo(_) => return media_share_link(target.music_video.as_ref()?),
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
        let Some(target) = self.page_menu_target() else {
            return;
        };
        let Some((action, link)) = self.page_link_action(&target) else {
            return;
        };
        self.run_link_action(action, Some(owned_link(link)), position, window, cx);
    }

    fn run_link_action(
        &mut self,
        action: MenuAction,
        link: Option<(String, String)>,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((url, title)) = link else { return };
        self.close_item_menu(window, cx);
        self.tooltips.dismiss(cx);
        match action {
            MenuAction::Share => {
                if let Some(handler) = &mut self.share_handler {
                    handler(&url, &title, position, window);
                }
            }
            MenuAction::CopyLink => cx.write_to_clipboard(ClipboardItem::new_string(url)),
            MenuAction::OpenInAppleMusic => cx.open_url(&url),
            _ => {}
        }
    }

    fn append_link_rows(
        &self,
        rows: &mut Vec<MenuRow>,
        link: Option<(&str, &str)>,
        open_external: bool,
    ) {
        if link.is_none() {
            return;
        }
        if self.share_handler.is_some() {
            rows.push(MenuRow::new(
                crate::labels::SHARE_DIALOG.text(),
                MenuAction::Share,
            ));
        }
        rows.push(MenuRow::new(
            crate::labels::COPY_LINK.text(),
            MenuAction::CopyLink,
        ));
        if open_external {
            rows.push(MenuRow::new(
                crate::labels::OPEN_APPLE.text(),
                MenuAction::OpenInAppleMusic,
            ));
        }
    }

    pub(crate) fn open_item_menu(
        &mut self,
        mut target: MenuTarget,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open() {
            return;
        }
        if let SearchResultId::Playlist(id) = &mut target.item
            && let Some(library_id) = self.editable_playlist_id(id)
        {
            *id = library_id.to_owned();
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

    pub(crate) fn open_menu(
        &mut self,
        subject: MenuSubject,
        position: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_open() {
            return;
        }
        if let MenuSubject::Item(target) = &subject
            && !self.disabled_collection_row(target)
        {
            self.refresh_item_menu_state(&target.item, cx);
        }
        let rows = self.item_menu_rows(&subject, cx);
        if rows.is_empty() {
            self.close_item_menu(window, cx);
            return;
        }
        self.tooltips.dismiss(cx);
        let previous_focus = if self.item_menu.open {
            self.item_menu.previous_focus.clone()
        } else {
            window.focused(cx)
        };
        self.item_menu = ItemMenu {
            selected: matches!(subject, MenuSubject::Account(_)).then_some(MenuAction::Settings),
            subject: Some(subject),
            position,
            previous_focus,
            open: true,
            serial: self.item_menu.serial + 1,
            ..ItemMenu::default()
        };
        self.focus_handle.focus(window, cx);
        for row in rows {
            if let MenuAction::GoToArtist { id, name } = row.command {
                self.load_menu_artist(id, name, cx);
            }
        }
        cx.notify();
    }

    pub(crate) fn close_item_menu(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.item_menu.open {
            return;
        }
        self.item_menu.open = false;
        self.item_menu.playlists = false;
        self.item_menu.playlist_close = None;
        self.tooltips.dismiss(cx);
        if let Some(previous_focus) = self.item_menu.previous_focus.take() {
            previous_focus.focus(window, cx);
        }
        cx.notify();
    }

    fn disabled_collection_row(&self, target: &MenuTarget) -> bool {
        target.collection_row.as_ref().is_some_and(|(id, index)| {
            self.library
                .collection(id)
                .and_then(|list| list.tracks.get(*index))
                .is_some_and(|track| !track.is_playable())
        })
    }

    fn append_playlist_edit_rows(&self, rows: &mut Vec<MenuRow>, target: &MenuTarget) {
        use MenuAction::*;
        if let Some((playlist, index)) = &target.collection_row
            && self
                .library
                .collection(playlist)
                .is_some_and(|list| self.playlist_can_edit(list))
        {
            for (direction, label) in [
                (-1, crate::labels::MOVE_UP.text()),
                (1, crate::labels::MOVE_DOWN.text()),
            ] {
                if self
                    .playlist_move_destination(playlist, *index, direction)
                    .is_some()
                {
                    rows.push(MenuRow::new(label, MovePlaylistTrack(direction)));
                }
            }
            rows.extend(MenuRow::when_available(
                crate::labels::REMOVE_PLAYLIST.text(),
                RemoveFromPlaylist,
                !self.playlist_writes.contains(playlist),
            ));
        }
    }

    pub(crate) fn item_menu_rows(&self, subject: &MenuSubject, cx: &App) -> Vec<MenuRow> {
        use MenuAction::*;
        let target = match subject {
            MenuSubject::Account(_) => {
                let mut rows = Vec::new();
                if self.is_demo_mode() && self.account_handler.is_some() {
                    rows.push(MenuRow::new(
                        crate::sign_in::CONNECT.text(),
                        ConnectAppleMusic,
                    ));
                }
                rows.push(MenuRow::new(crate::labels::SETTINGS.text(), Settings));
                return rows;
            }
            MenuSubject::Station(station) => {
                let playing = self.station_playback(&station.id, cx) == MusicVideoPlayback::Playing;
                let mut rows = Vec::new();
                rows.extend(MenuRow::when_available(
                    if playing {
                        crate::labels::PAUSE_STATION.text()
                    } else {
                        crate::labels::PLAY_STATION.text()
                    },
                    ToggleMedia { playing },
                    self.can_play_station(&station.id),
                ));
                self.append_link_rows(&mut rows, media_share_link(station), true);
                return rows;
            }
            MenuSubject::Item(target) => target,
        };
        let item = &target.item;
        let mut rows = Vec::new();
        if self.disabled_collection_row(target) {
            self.append_playlist_edit_rows(&mut rows, target);
            return rows;
        }
        let song = self.menu_song(target);
        let can_use_song = song.as_ref().is_some_and(|track| self.can_play_song(track))
            && !self.is_broadcast_item(item);
        let can_use_collection = target
            .collection_id()
            .is_some_and(|id| self.can_request_collection_playback(id));
        if let Some(video) = &target.music_video {
            let playing = self.music_video_playback(&video.id, cx) == MusicVideoPlayback::Playing;
            rows.extend(MenuRow::when_available(
                if playing {
                    crate::labels::PAUSE_VIDEO.text()
                } else {
                    crate::labels::PLAY_VIDEO.text()
                },
                ToggleMedia { playing },
                self.can_play_music_video(),
            ));
        }
        if let Some(id) = target.collection_id() {
            let can_play = self.can_start_item_playback() && can_use_collection;
            rows.extend(MenuRow::when_available(
                if matches!(item, SearchResultId::Album(_)) {
                    crate::labels::PLAY_ALBUM.text()
                } else {
                    crate::labels::PLAY_PLAYLIST.text()
                },
                Play,
                can_play,
            ));
            rows.extend(MenuRow::when_available(
                crate::labels::SHUFFLE_PLAY.text(),
                Shuffle,
                can_play,
            ));
            if self.can_manage_playlist(id) {
                rows.push(MenuRow::new(
                    crate::labels::EDIT_PLAYLIST.text(),
                    EditPlaylist,
                ));

                rows.push(MenuRow::new(
                    crate::labels::DELETE_PLAYLIST.text(),
                    DeletePlaylist,
                ));
            }
            if self.can_edit_tracks(id) {
                rows.push(MenuRow::new(
                    crate::labels::EDIT_TRACKS.text(),
                    EditPlaylistTracks,
                ));
            }
            if self.playlist_can_pin(id) {
                let pinned = self.playlist_pin_ids().iter().any(|pin| pin == id);
                rows.push(MenuRow::new(
                    if pinned {
                        crate::labels::UNPIN.text()
                    } else {
                        crate::labels::PIN.text()
                    },
                    PinPlaylist(!pinned),
                ));
            }
        }
        let queue_position = target.queue_row.and_then(|(generation, occurrence)| {
            self.upcoming_occurrence_position(generation, occurrence)
        });
        if matches!(item, SearchResultId::Song(_)) {
            let can_play = if target.queue_row.is_some() {
                queue_position.is_some()
            } else if target.now_playing {
                self.can_start_item_playback()
                    && self.playback.current_track_id.as_deref() == Some(target.id())
            } else {
                self.can_start_item_playback()
                    && can_use_song
                    && target.collection_row.as_ref().is_none_or(|(id, index)| {
                        self.can_play_menu_collection_row(id, *index, target.id())
                    })
            };
            let playing = target.now_playing && self.playback.is_playing;
            rows.extend(MenuRow::when_available(
                if playing {
                    crate::labels::PAUSE.text()
                } else {
                    crate::labels::PLAY_NOW.text()
                },
                if target.now_playing {
                    ToggleMedia { playing }
                } else {
                    Play
                },
                can_play,
            ));
        }
        let after_source = self.play_after_source_title();
        if target.queue_row.is_some() {
            rows.extend(MenuRow::when_available(
                crate::labels::MOVE_NEXT.text(),
                MoveQueue(QueuePlacement::Next),
                queue_position.is_some_and(|(index, _)| index > 0),
            ));
            if let (Some(title), Some((index, _))) = (after_source, queue_position)
                && self.playback_order[self.upcoming_queue_start() + index]
                    .placement
                    .is_some()
            {
                rows.push(
                    MenuRow::new(
                        crate::labels::MOVE_AFTER.text(),
                        MoveQueue(QueuePlacement::AfterSource),
                    )
                    .subtitle(title),
                );
            }
            rows.extend(MenuRow::when_available(
                crate::labels::MOVE_END.text(),
                MoveQueue(QueuePlacement::Last),
                queue_position.is_some_and(|(index, count)| index + 1 < count),
            ));
            rows.extend(MenuRow::when_available(
                crate::labels::REMOVE_QUEUE.text(),
                RemoveFromQueue,
                queue_position.is_some(),
            ));
        } else if matches!(item, SearchResultId::Song(_)) || target.collection_id().is_some() {
            let can_queue = (can_use_song || can_use_collection) && self.can_queue_from_menu();
            rows.extend(MenuRow::when_available(
                crate::labels::PLAY_NEXT.text(),
                Queue(QueuePlacement::Next),
                can_queue,
            ));
            if let Some(title) = after_source {
                rows.extend(
                    MenuRow::when_available(
                        crate::labels::PLAY_AFTER.text(),
                        Queue(QueuePlacement::AfterSource),
                        can_queue,
                    )
                    .map(|row| row.subtitle(title)),
                );
            }
            if self.has_manual_queue_before_source() {
                rows.extend(MenuRow::when_available(
                    crate::labels::ENQUEUE.text(),
                    Queue(QueuePlacement::Append),
                    can_queue,
                ));
            }
        }

        if self.can_add_item(item) && !self.menu_item_in_library(item) {
            rows.extend(MenuRow::when_available(
                crate::labels::ADD_LIBRARY.text(),
                AddToLibrary,
                !self.item_add_pending(item),
            ));
        }
        let can_append_song =
            (song.is_some() && !self.is_broadcast_item(item)) || target.music_video.is_some();
        if can_append_song || target.collection_id().is_some() {
            let can_append = (can_append_song
                || target.collection_id().is_some_and(|id| {
                    self.can_request_collection_tracks(id, TrackPlayback::Standard)
                }))
                && (self.can_create_playlist()
                    || self.available_playlist_destinations().next().is_some());
            rows.extend(MenuRow::when_available(
                crate::labels::ADD_PLAYLIST.text(),
                Playlists,
                can_append,
            ));
        }
        self.append_playlist_edit_rows(&mut rows, target);
        self.append_feedback_rows(&mut rows, item);
        if let Some(track) = song.as_ref() {
            if let Some(id) = self.track_album_id(track)
                && !self.is_viewing_album(id)
            {
                let title = self
                    .library
                    .collection(id)
                    .map(|album| album.title.as_str())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or(&track.album);
                rows.push(
                    MenuRow::new(crate::labels::GO_ALBUM.text(), GoToAlbum(id.to_owned()))
                        .subtitle(title),
                );
            }
            rows.extend(self.go_to_artist_row(
                self.track_artist_id(track).map(str::to_owned),
                &track.artist,
            ));
            if target.now_playing && self.can_open_playing_context(track) {
                rows.push(MenuRow::new(
                    crate::labels::CONTEXT.text(),
                    ShowPlayingContext,
                ));
            }
        } else if let SearchResultId::Album(id) = item
            && let Some(album) = self.library.collection(id)
        {
            rows.extend(self.go_to_artist_row(self.artist_id_for(album), &album.subtitle));
        }
        self.append_link_rows(
            &mut rows,
            self.item_share_link(target),
            target.music_video.is_some(),
        );
        rows
    }

    fn is_viewing_album(&self, id: &str) -> bool {
        if self.stage_view != StageView::Collection || self.fullscreen_player.is_open() {
            return false;
        }
        self.active_collection().is_some_and(|album| {
            album.kind == CollectionKind::Album
                && (album.id == id
                    || library_album_catalog_id(album).unwrap_or(&album.id)
                        == self
                            .library
                            .collection(id)
                            .and_then(library_album_catalog_id)
                            .unwrap_or(id))
        })
    }

    fn go_to_artist_row(&self, id: Option<String>, name: &str) -> Option<MenuRow> {
        let id = id
            .filter(|id| !id.is_empty() && (self.is_live() || self.library.artist(id).is_some()))
            .or_else(|| {
                self.editorial_artist_credit(name)
                    .map(|credit| credit.id.clone())
            })
            .map(Some)
            .or_else(|| self.track_artist_name_target(name))?;
        if self.stage_view == StageView::Artist
            && !self.fullscreen_player.is_open()
            && id.as_deref().map_or_else(
                || {
                    self.active_artist()
                        .is_some_and(|artist| artist.name.eq_ignore_ascii_case(name))
                },
                |id| id == self.active_artist_id,
            )
        {
            return None;
        }
        let subtitle = id
            .as_deref()
            .and_then(|id| self.library.artist(id))
            .map(|artist| artist.name.as_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or(name);
        Some(
            MenuRow::new(
                crate::labels::GO_ARTIST.text(),
                MenuAction::GoToArtist {
                    id,
                    name: name.to_owned(),
                },
            )
            .subtitle(subtitle),
        )
    }

    pub(super) fn available_playlist_destinations(&self) -> impl Iterator<Item = &Collection> {
        self.editable_playlists()
            .filter(|playlist| !self.playlist_writes.contains(&playlist.id))
    }

    pub(crate) fn playlist_menu_rows(&self) -> Vec<MenuRow> {
        self.can_create_playlist()
            .then(|| MenuRow::new(crate::labels::NEW_PLAYLIST.text(), MenuAction::NewPlaylist))
            .into_iter()
            .chain(self.available_playlist_destinations().map(|playlist| {
                MenuRow::new(
                    playlist.title.clone(),
                    MenuAction::AppendTo(playlist.id.clone()),
                )
            }))
            .collect()
    }

    pub(crate) fn item_menu_artwork(
        &self,
        action: &MenuAction,
        subject: &MenuSubject,
        side: Pixels,
        cx: &Context<Self>,
    ) -> Option<MenuArtwork> {
        let artwork = match action {
            MenuAction::GoToAlbum(id) => {
                let song = match subject {
                    MenuSubject::Item(target) => self.menu_song(target),
                    _ => None,
                };
                self.menu_collection_artwork(id, song.as_ref(), side, cx)
            }
            MenuAction::Queue(QueuePlacement::AfterSource)
            | MenuAction::MoveQueue(QueuePlacement::AfterSource) => {
                if let Some(track) = self.queue_list_cover() {
                    return Some(self.menu_collection_artwork(&track.id, Some(track), side, cx));
                }
                let source = self.queue_collection()?;
                self.menu_collection_artwork(
                    &source.id,
                    self.queue_source_album_track(source),
                    side,
                    cx,
                )
            }
            MenuAction::GoToArtist { id, name } => {
                let id = id.as_deref().or_else(|| {
                    self.editorial_artist_credit(name)
                        .map(|credit| credit.id.as_str())
                })?;
                let artist = self.library.artist(id)?;
                let image = self
                    .cached_cover(&artist.portrait_id)
                    .map(|art| art.image.clone());
                let demand =
                    self.demand_cover(&artist.portrait_id, artist.artwork_url.as_deref(), side, cx);
                MenuArtwork {
                    image,
                    demand,
                    round: true,
                }
            }
            MenuAction::AppendTo(id) => {
                self.library.collection(id)?;
                self.menu_collection_artwork(id, None, side, cx)
            }
            _ => return None,
        };
        Some(artwork)
    }

    fn menu_collection_artwork(
        &self,
        id: &str,
        track: Option<&Track>,
        side: Pixels,
        cx: &Context<Self>,
    ) -> MenuArtwork {
        let url = self
            .library
            .collection(id)
            .and_then(|collection| collection.artwork_url.as_deref())
            .or_else(|| track.and_then(|track| track.artwork_url.as_deref()));
        MenuArtwork {
            image: self
                .cached_cover(id)
                .or_else(|| track.and_then(|track| self.cached_cover(&track.id)))
                .map(|art| art.image.clone()),
            demand: self.demand_cover(id, url, side, cx),
            round: false,
        }
    }

    fn append_feedback_rows(&self, rows: &mut Vec<MenuRow>, item: &SearchResultId) {
        use MenuAction::*;
        let pending = self.item_feedback_pending(item);
        if self.is_broadcast_item(item) {
            return;
        }
        if let SearchResultId::Artist(id) = item {
            let favorite = self.is_artist_favorited(id);
            rows.extend(MenuRow::when_available(
                if favorite {
                    crate::labels::REMOVE_FAVORITE.text()
                } else {
                    crate::labels::FAVORITE.text()
                },
                Favorite(!favorite),
                self.can_favorite_artist(id),
            ));
            return;
        }
        let suggested_less = self.suggested_less.contains(item);
        rows.extend(MenuRow::when_available(
            if suggested_less {
                crate::labels::UNDO_LESS.text()
            } else {
                crate::labels::LESS.text()
            },
            SuggestLess(!suggested_less),
            !pending,
        ));
        if !matches!(item, SearchResultId::MusicVideo(_)) {
            let favorite = match item {
                SearchResultId::Song(id) => self.is_track_favorited(id),
                _ => self.favorite_collections.contains(item),
            };
            rows.extend(MenuRow::when_available(
                if favorite {
                    crate::labels::REMOVE_FAVORITE.text()
                } else {
                    crate::labels::FAVORITE.text()
                },
                Favorite(!favorite),
                !pending,
            ));
        }
    }

    pub(crate) fn run_menu_action(
        &mut self,
        action: MenuAction,
        subject: &MenuSubject,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.item_menu.open || !self.menu_action_is_enabled(subject, &action, cx) {
            return;
        }
        match subject {
            MenuSubject::Account(_) if action == MenuAction::ConnectAppleMusic => {
                self.close_item_menu(window, cx);
                self.connect_demo(cx);
            }
            MenuSubject::Account(_) => self.open_settings(window, cx),
            MenuSubject::Item(target) => self.run_item_action(action, target, window, cx),
            MenuSubject::Station(station) => {
                let position = self.item_menu.position;
                if matches!(action, MenuAction::ToggleMedia { .. }) {
                    self.close_item_menu(window, cx);
                    if self.can_play_station(&station.id) {
                        self.play_station((**station).clone(), cx);
                    }
                } else {
                    self.run_link_action(
                        action,
                        media_share_link(station).map(owned_link),
                        position,
                        window,
                        cx,
                    );
                }
            }
        }
    }

    fn menu_action_is_enabled(&self, subject: &MenuSubject, action: &MenuAction, cx: &App) -> bool {
        if matches!(action, MenuAction::AppendTo(_) | MenuAction::NewPlaylist) {
            self.item_menu.playlists
                && self
                    .playlist_menu_rows()
                    .iter()
                    .any(|row| row.command == *action)
        } else {
            self.item_menu_rows(subject, cx)
                .iter()
                .any(|row| row.command == *action)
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
        if matches!(action, Playlists) {
            self.set_playlist_menu_open(true, cx);
            self.item_menu.selected = self
                .playlist_menu_rows()
                .into_iter()
                .next()
                .map(|row| row.command);
            return;
        }
        let position = self.item_menu.position;
        self.close_item_menu(window, cx);
        match action {
            NewPlaylist => self.open_playlist_from_item(target, window, cx),
            EditPlaylistTracks => {
                if let Some(id) = target.collection_id() {
                    self.edit_playlist_tracks(id, window, cx);
                }
            }
            EditPlaylist | DeletePlaylist => {
                if let Some(id) = target.collection_id() {
                    self.open_playlist_editor(id, matches!(action, DeletePlaylist), window, cx);
                }
            }
            MovePlaylistTrack(direction) => self.move_playlist_track(target, direction, cx),
            ToggleMedia { .. } => {
                if let Some(video) = &target.music_video {
                    self.play_music_video(video.clone(), cx);
                } else if target.now_playing
                    && self.playback.current_track_id.as_deref() == Some(target.id())
                {
                    self.toggle_play_pause(cx);
                }
            }
            Play => self.play_item_now(target, cx),
            Shuffle => {
                if self.can_start_item_playback()
                    && let Some(id) = target.collection_id()
                {
                    self.request_collection_play(id, true, cx);
                }
            }
            GoToAlbum(id) => {
                if let Some(track) = self.menu_song(target) {
                    let source_index = target
                        .collection_row
                        .as_ref()
                        .filter(|(collection, _)| collection == &id)
                        .map(|(_, index)| *index);
                    let jump = self.track_jump_for(&track, source_index);
                    self.leave_fullscreen_for_item_navigation(window, cx);
                    self.open_collection_at_track(&id, jump, cx);
                }
            }
            GoToArtist { id, name } => {
                self.leave_fullscreen_for_item_navigation(window, cx);
                self.open_artist_credit(id.as_deref(), &name, cx);
            }
            ShowPlayingContext => {
                if self.playback.current_track_id.as_deref() == Some(target.id()) {
                    self.leave_fullscreen_for_item_navigation(window, cx);
                    self.open_playing_context(cx);
                }
            }
            Share | CopyLink | OpenInAppleMusic => {
                self.run_link_action(
                    action,
                    self.item_share_link(target).map(owned_link),
                    position,
                    window,
                    cx,
                );
            }
            Queue(placement) => {
                if self.can_queue_from_menu() {
                    if target.collection_id().is_none() {
                        if let Some(track) = self.menu_song(target) {
                            self.enqueue_track(track, placement, cx);
                        } else {
                            self.playback_error = Some("No tracks are available.".into());
                        }
                        return;
                    }
                    let generation = self.queue_generation();
                    self.with_menu_tracks(
                        target,
                        cx,
                        |track| track.id.clone(),
                        move |app, result, cx| match result {
                            Ok(tracks)
                                if app.queue_generation() == generation
                                    && app.can_queue_from_menu() =>
                            {
                                app.enqueue_track_ids(tracks, placement, cx);
                            }
                            Ok(_) => {
                                app.playback_error = Some(
                                    "The playing queue changed. Choose the item again.".into(),
                                );
                            }
                            Err(error) => app.playback_error = Some(error.into()),
                        },
                    );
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
            AddToLibrary if self.is_live() => self.request_library_add(target.item.clone(), cx),
            Favorite(favorite) => self.set_item_favorite(target, favorite, cx),
            SuggestLess(suggest_less) => self.set_feedback(
                &target.item,
                suggest_less.then_some(LibraryRating::Dislike),
                cx,
            ),
            AppendTo(playlist) => {
                if !self.playlist_writes.insert(playlist.clone()) {
                    return;
                }
                let window = window.window_handle();
                let source = target.clone();
                self.with_playlist_items(target, cx, move |app, result, cx| {
                    let tracks = match result {
                        Ok(tracks) => tracks,
                        Err(error) => {
                            app.playlist_writes.remove(&playlist);
                            app.playback_error = Some(error.into());
                            cx.notify();
                            return;
                        }
                    };
                    app.check_append(playlist, tracks, Some(source), window, cx);
                });
            }
            RemoveFromPlaylist if self.is_live() => {
                if let Some((playlist, _)) = &target.collection_row
                    && self.playlist_writes.insert(playlist.clone())
                {
                    let target = target.clone();
                    let id = playlist.clone();
                    self.with_collection_loaded(playlist, cx, move |app, result, cx| {
                        app.playlist_writes.remove(&id);
                        match result {
                            Ok(()) => app.request_item_update(RemoveFromPlaylist, &target, cx),
                            Err(error) => app.playback_error = Some(error.into()),
                        }
                    });
                }
            }
            action if self.is_live() => self.request_item_update(action, target, cx),
            action => self.apply_item_update(action, target, cx),
        }
    }

    fn leave_fullscreen_for_item_navigation(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.fullscreen_player.is_open() {
            self.toggle_fullscreen_player(window, cx);
        }
    }

    fn can_start_item_playback(&self) -> bool {
        !self.playback_pending() && self.can_play_queue()
    }

    fn play_item_now(&mut self, target: &MenuTarget, cx: &mut Context<Self>) {
        if !self.can_start_item_playback() {
            return;
        }
        if let Some(id) = target.collection_id() {
            self.request_collection_play(id, false, cx);
        } else if let Some((generation, occurrence)) = target.queue_row {
            if self
                .upcoming_occurrence_position(generation, occurrence)
                .is_some()
            {
                self.play_queue_entry(occurrence, target.id(), cx);
            }
        } else if let Some((id, index)) = &target.collection_row {
            if self.can_play_menu_collection_row(id, *index, target.id()) {
                self.play_collection_track(id, *index, cx);
            }
        } else if let Some(origin) = &target.song_origin {
            self.play_song_origin(origin, target.id(), false, cx);
        } else if let Some(track) = self
            .menu_song(target)
            .filter(|track| self.can_play_song(track))
        {
            self.play_single_track(track, cx);
        }
    }

    fn can_play_menu_collection_row(&self, id: &str, index: usize, song: &str) -> bool {
        self.library.collection(id).is_some_and(|collection| {
            self.can_play_collection_row(collection)
                && collection
                    .tracks
                    .get(index)
                    .is_some_and(|track| track.id == song && self.can_play_song(track))
        })
    }

    fn menu_song(&self, target: &MenuTarget) -> Option<Track> {
        let SearchResultId::Song(id) = &target.item else {
            return None;
        };
        self.queue_song_details(id, target.artist_song.as_ref())
    }

    fn editable_playlists(&self) -> impl Iterator<Item = &Collection> {
        self.library
            .collections()
            .iter()
            .filter(|collection| self.playlist_can_edit(collection))
    }

    pub(super) fn playlist_can_edit(&self, collection: &Collection) -> bool {
        collection.can_edit_playlist()
            && !self.playlist_editor.is_deleted(&collection.id)
            && (!self.is_live() || self.is_personal_playlist(&collection.id))
    }

    fn menu_tracks<T>(&self, target: &MenuTarget, project: impl Fn(&Track) -> T) -> Vec<T> {
        if let Some(id) = target.collection_id() {
            return self
                .library
                .collection(id)
                .filter(|_| self.collection_load_complete(id))
                .map_or_else(Vec::new, |collection| {
                    collection
                        .tracks
                        .iter()
                        .filter(|track| track.is_playable())
                        .map(project)
                        .collect()
                });
        }
        self.menu_song(target).iter().map(project).collect()
    }

    fn with_menu_tracks<T: 'static>(
        &mut self,
        target: &MenuTarget,
        cx: &mut Context<Self>,
        project: fn(&Track) -> T,
        complete: impl FnOnce(&mut Self, Result<Vec<T>, String>, &mut Context<Self>) + 'static,
    ) {
        let collection_id = target.collection_id();
        let target = target.clone();
        let complete =
            move |app: &mut Self, result: cortland_core::CoreResult<()>, cx: &mut Context<Self>| {
                let tracks = result.map_err(|error| error.to_string()).and_then(|()| {
                    let tracks = app.menu_tracks(&target, project);
                    if tracks.is_empty() {
                        Err("No tracks are available.".into())
                    } else {
                        Ok(tracks)
                    }
                });
                complete(app, tracks, cx);
            };
        match collection_id {
            Some(id) => self.with_collection_loaded(id, cx, complete),
            None => complete(self, Ok(()), cx),
        }
    }

    pub(super) fn with_playlist_items(
        &mut self,
        target: &MenuTarget,
        cx: &mut Context<Self>,
        complete: impl FnOnce(&mut Self, Result<Vec<SearchResultId>, String>, &mut Context<Self>)
        + 'static,
    ) {
        if target.music_video.is_some() {
            complete(self, Ok(vec![target.item.clone()]), cx);
        } else {
            self.with_menu_tracks(
                target,
                cx,
                |track| SearchResultId::Song(track.id.clone()),
                complete,
            );
        }
    }

    fn remove_demo_playlist_row(&mut self, target: &MenuTarget) {
        let SearchResultId::Song(id) = &target.item else {
            return;
        };
        let Some((playlist, index)) = &target.collection_row else {
            return;
        };
        if self.is_live() {
            return;
        }
        if let Some(tracks) = self.library.matching_collection_tracks_mut(|collection| {
            collection.id == *playlist
                && collection.can_edit_playlist()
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
                let Some((playlist, index)) = &target.collection_row else {
                    return;
                };
                let Some(collection) = self.library.collection(playlist).filter(|collection| {
                    self.playlist_can_edit(collection)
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

    pub(super) fn append_selection(
        &mut self,
        playlist: String,
        tracks: Vec<SearchResultId>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_live() && !tracks.is_empty() && self.playlist_writes.insert(playlist.clone()) {
            self.check_append(playlist, tracks, None, window.window_handle(), cx);
        }
    }

    fn check_append(
        &mut self,
        playlist: String,
        tracks: Vec<SearchResultId>,
        source: Option<MenuTarget>,
        window: AnyWindowHandle,
        cx: &mut Context<Self>,
    ) {
        let id = playlist.clone();
        let complete = move |app: &mut Self,
                             result: cortland_core::CoreResult<Option<Vec<PlaylistEntry>>>,
                             cx: &mut Context<Self>| {
            app.playlist_writes.remove(&playlist);
            let snapshot = match result {
                Ok(snapshot) => snapshot,
                Err(error) => {
                    app.playback_error = Some(error.into());
                    app.refresh_edited_playlist(playlist, cx);
                    return;
                }
            };
            let Some(destination) = app
                .library
                .collection(&playlist)
                .filter(|item| app.playlist_can_edit(item))
            else {
                app.playback_error = Some("This playlist is no longer editable.".into());
                cx.notify();
                return;
            };
            let snapshot = snapshot
                .unwrap_or_else(|| destination.tracks.iter().map(PlaylistEntry::from).collect());
            let duplicates = PlaylistEntry::duplicate_count(
                &snapshot,
                tracks.iter().map(|item| {
                    let code = match item {
                        SearchResultId::Song(id) => app
                            .library
                            .track(id)
                            .and_then(|track| track.isrc.as_deref()),
                        _ => None,
                    };
                    (item, code)
                }),
            );
            let pending = PendingAppend {
                snapshot: Some(snapshot),
                playlist,
                tracks,
                source,
            };
            if duplicates == 0 {
                app.append_checked(pending, cx);
            } else {
                let name = destination.title.clone();
                let entity = cx.weak_entity();
                cx.defer(move |cx| {
                    let _ = window.update(cx, |_, window, cx| {
                        let _ = entity.update(cx, |app, cx| {
                            app.confirm_duplicates(pending, name, duplicates, window, cx);
                        });
                    });
                });
            }
        };
        if self.is_live() {
            self.catalog_request(
                cx,
                move |provider| provider.editable_entries(&id).map(Some),
                complete,
            );
        } else {
            complete(self, Ok(None), cx);
        }
    }

    pub(super) fn append_checked(&mut self, pending: PendingAppend, cx: &mut Context<Self>) {
        let PendingAppend {
            snapshot,
            playlist,
            tracks,
            source,
        } = pending;
        if !self.editable_playlists().any(|item| item.id == playlist) {
            self.playback_error = Some("This playlist is no longer editable.".into());
            cx.notify();
            return;
        }
        if self.is_live() {
            let selected = source.is_none().then(|| tracks.clone());
            let update = LibraryUpdate::AppendTracks {
                snapshot,
                playlist: playlist.clone(),
                tracks,
            };
            if !self.request_library_update(cx, update, move |app, result, cx| {
                // An interrupted response can follow an accepted write.
                app.refresh_edited_playlist(playlist, cx);
                match result {
                    Err(error) => app.playback_error = Some(error.into()),
                    Ok(())
                        if selected.is_some_and(|items| {
                            app.selected_songs()
                                .into_iter()
                                .map(SearchResultId::Song)
                                .eq(items)
                        }) =>
                    {
                        app.finish_library_selection()
                    }
                    Ok(()) => {}
                }
                cx.notify();
            }) {
                self.playback_error = Some("A playlist edit is already in progress.".into());
            }
            cx.notify();
        } else if let Some(source) = source {
            self.apply_item_update(MenuAction::AppendTo(playlist), &source, cx);
        }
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
                && let Some((playlist, _)) = &target.collection_row
            {
                app.refresh_edited_playlist(playlist.clone(), cx);
            }
            match result {
                Ok(()) => app.apply_item_update(action, &target, cx),
                Err(error) => app.playback_error = Some(error.into()),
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
            LibraryUpdate::ReviseTracks { playlist, .. }
            | LibraryUpdate::AppendTracks { playlist, .. }
            | LibraryUpdate::RemovePlaylistTrack { playlist, .. }
            | LibraryUpdate::MovePlaylistTrack { playlist, .. }
            | LibraryUpdate::EditPlaylist { playlist, .. }
            | LibraryUpdate::DeletePlaylist { playlist } => Some(playlist.clone()),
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
        let library_changed = matches!(action, MenuAction::AddToLibrary);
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
            MenuAction::PinPlaylist(pinned) => {
                if let Some(id) = target.collection_id() {
                    self.set_playlist_pin(id, pinned, cx);
                }
            }
            MenuAction::AppendTo(playlist) => {
                if self.is_live() {
                    self.refresh_edited_playlist(playlist, cx);
                } else if self.editable_playlists().any(|item| item.id == playlist) {
                    let tracks = self.menu_tracks(target, Track::clone);
                    if let Some(playlist_tracks) =
                        self.library.matching_collection_tracks_mut(|item| {
                            item.id == playlist && item.can_edit_playlist()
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

fn library_album_catalog_id(album: &Collection) -> Option<&str> {
    // Library albums keep a separate ID and carry the catalog release in their share URL.
    if album.kind != CollectionKind::Album || !album.id.starts_with("l.") {
        return None;
    }
    let url = album.album_details.as_ref()?.url.as_deref()?;
    let (_, path) = url
        .strip_prefix("https://music.apple.com/")?
        .split_once("/album/")?;
    let path = path.split(['?', '#']).next()?;
    let id = path.trim_end_matches('/').rsplit('/').next()?;
    (!id.is_empty() && id.bytes().all(|byte| byte.is_ascii_digit())).then_some(id)
}

fn media_share_link(link: &DiscoveryLink) -> Option<(&str, &str)> {
    link.url
        .starts_with("https://music.apple.com/")
        .then_some((&link.url, &link.title))
}

fn owned_link((url, title): (&str, &str)) -> (String, String) {
    (url.to_owned(), title.to_owned())
}

pub(super) struct PendingAppend {
    snapshot: Option<Vec<PlaylistEntry>>,
    playlist: String,
    tracks: Vec<SearchResultId>,
    source: Option<MenuTarget>,
}
