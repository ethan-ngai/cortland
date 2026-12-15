use super::*;
use crate::components::item_menu::MenuTarget;
use cortland_core::{LibraryUpdate, SearchResultId, traits::LibraryRating};

#[derive(PartialEq, Eq)]
enum FeedbackRead {
    Current,
    Superseded,
}

#[derive(Default)]
pub(super) struct ItemLibrary {
    feedback_writes: HashSet<SearchResultId>,
    feedback_reads: HashMap<SearchResultId, FeedbackRead>,
    add_writes: HashSet<SearchResultId>,
    membership_reads: HashSet<SearchResultId>,
}

impl CortlandApp {
    pub(super) fn can_add_item(&self, item: &SearchResultId) -> bool {
        !matches!(item, SearchResultId::Artist(_))
            && !item.is_library_resource()
            && !self.is_broadcast_item(item)
            && !matches!(item, SearchResultId::Playlist(id) if self.is_personal_playlist(id))
    }

    pub(super) fn is_broadcast_item(&self, item: &SearchResultId) -> bool {
        matches!(item, SearchResultId::Song(id) if self.stations.broadcast_track().is_some_and(|track| track.id == *id))
    }

    pub(super) fn menu_item_in_library(&self, item: &SearchResultId) -> bool {
        self.added_items.contains(item)
            || self.known_library_item(item)
            || matches!(item, SearchResultId::Playlist(id) if self.editable_playlist_id(id).is_some())
    }

    pub(super) fn item_add_pending(&self, item: &SearchResultId) -> bool {
        self.item_library.add_writes.contains(item)
    }

    pub(super) fn item_feedback_pending(&self, item: &SearchResultId) -> bool {
        self.item_library.feedback_writes.contains(item)
    }

    pub(crate) fn can_favorite_artist(&self, id: &str) -> bool {
        let item = SearchResultId::Artist(id.to_owned());
        !self.item_feedback_pending(&item)
            && (!self.is_live() || (!item.is_library_resource() && !self.is_artist_favorited(id)))
    }

    pub(super) fn refresh_item_menu_state(
        &mut self,
        item: &SearchResultId,
        cx: &mut Context<Self>,
    ) {
        if !self.is_live() {
            return;
        }

        if self.can_add_item(item)
            && !self.menu_item_in_library(item)
            && !self.item_add_pending(item)
            && !self.item_library.membership_reads.contains(item)
        {
            let item = item.clone();
            self.item_library.membership_reads.insert(item.clone());
            self.catalog_request(
                cx,
                {
                    let item = item.clone();
                    move |provider| provider.library_contains(&item)
                },
                move |app, result, _| {
                    app.item_library.membership_reads.remove(&item);
                    if let Ok(true) = result {
                        app.mark_item_in_library(&item);
                    }
                },
            );
        }

        self.refresh_item_feedback(item, cx);
    }

    pub(super) fn refresh_item_feedback(&mut self, item: &SearchResultId, cx: &mut Context<Self>) {
        if !self.is_broadcast_item(item)
            && !self.item_feedback_pending(item)
            && !self.item_library.feedback_reads.contains_key(item)
        {
            let item = item.clone();
            self.item_library
                .feedback_reads
                .insert(item.clone(), FeedbackRead::Current);
            self.catalog_request(
                cx,
                {
                    let item = item.clone();
                    move |provider| provider.library_rating(&item)
                },
                move |app, result, _| {
                    if app.item_library.feedback_reads.remove(&item) == Some(FeedbackRead::Current)
                        && let Ok(rating) = result
                    {
                        app.apply_item_feedback(&item, rating);
                    }
                },
            );
        }
    }

    pub(super) fn request_library_add(&mut self, item: SearchResultId, cx: &mut Context<Self>) {
        if !self.can_add_item(&item)
            || self.menu_item_in_library(&item)
            || self.item_add_pending(&item)
        {
            return;
        }
        self.item_library.add_writes.insert(item.clone());
        self.catalog_request(
            cx,
            {
                let item = item.clone();
                move |provider| {
                    provider.update_library(LibraryUpdate::Add(item.clone()))?;
                    // Apple can accept the write before the library relationship is visible.
                    Ok(provider.library_contains(&item).unwrap_or(false))
                }
            },
            move |app, result, cx| {
                app.item_library.add_writes.remove(&item);
                match result {
                    Ok(confirmed) => {
                        if confirmed {
                            app.mark_item_in_library(&item);
                        }
                        app.invalidate_library_sections(cx);
                        if matches!(item, SearchResultId::Playlist(_)) {
                            app.load_personal_playlists(cx);
                            app.refresh_playlist_root(cx);
                        }
                    }
                    Err(error) => app.playback_error = Some(error.into()),
                }
            },
        );
        cx.notify();
    }

    pub(super) fn set_item_favorite(
        &mut self,
        target: &MenuTarget,
        favorite: bool,
        cx: &mut Context<Self>,
    ) {
        if let SearchResultId::Artist(id) = &target.item
            && !self.can_favorite_artist(id)
        {
            return;
        }
        self.set_feedback(&target.item, favorite.then_some(LibraryRating::Like), cx);
    }

    pub(super) fn set_feedback(
        &mut self,
        item: &SearchResultId,
        rating: Option<LibraryRating>,
        cx: &mut Context<Self>,
    ) {
        if self.is_broadcast_item(item) || self.item_feedback_pending(item) {
            return;
        }
        if !self.is_live() {
            self.apply_item_feedback(item, rating);
            cx.notify();
            return;
        }
        let favorite = rating == Some(LibraryRating::Like);
        let was_favorite = matches!(item, SearchResultId::Song(id) if self.is_track_favorited(id));
        let update = if favorite && !item.is_library_resource() {
            LibraryUpdate::Favorite(item.clone())
        } else {
            LibraryUpdate::SetRating(item.clone(), rating)
        };
        // Keep the read deduplicated until it completes, but discard its pre-write value.
        if let Some(read) = self.item_library.feedback_reads.get_mut(item) {
            *read = FeedbackRead::Superseded;
        }
        self.item_library.feedback_writes.insert(item.clone());
        let item = item.clone();
        self.request_library_update(cx, update, move |app, result, cx| {
            app.item_library.feedback_writes.remove(&item);
            if let Err(error) = result {
                app.playback_error = Some(error.into());
                return;
            }
            app.apply_item_feedback(&item, rating);
            if favorite != was_favorite && matches!(item, SearchResultId::Song(_)) {
                if let Some(playlist) = app.favorite_playlist_id() {
                    app.refresh_edited_playlist(playlist.to_owned(), cx);
                } else {
                    app.load_personal_playlists(cx);
                }
            }
            app.invalidate_library_sections(cx);
            if favorite
                && matches!(item, SearchResultId::Song(_))
                && app.app_settings().library.auto_add_favorites_to_library
            {
                app.request_library_add(item, cx);
            }
        });
        cx.notify();
    }

    fn apply_item_feedback(&mut self, item: &SearchResultId, rating: Option<LibraryRating>) {
        let favorite = rating == Some(LibraryRating::Like);
        match item {
            SearchResultId::Song(id) => set_membership(&mut self.favorite_tracks, id, favorite),
            SearchResultId::Artist(id) => set_membership(&mut self.favorite_artists, id, favorite),
            _ => set_membership(&mut self.favorite_collections, item, favorite),
        }
        set_membership(
            &mut self.suggested_less,
            item,
            rating == Some(LibraryRating::Dislike),
        );
    }

    fn mark_item_in_library(&mut self, item: &SearchResultId) {
        self.added_items.insert(item.clone());
        if let SearchResultId::Album(id) | SearchResultId::Playlist(id) = item {
            self.saved_collections.insert(id.clone());
        }
    }
}

fn set_membership<T: Clone + Eq + std::hash::Hash>(
    items: &mut HashSet<T>,
    item: &T,
    present: bool,
) {
    if present {
        items.insert(item.clone());
    } else {
        items.remove(item);
    }
}
