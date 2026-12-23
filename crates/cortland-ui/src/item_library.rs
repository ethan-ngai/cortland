use super::*;
use crate::components::item_menu::MenuTarget;
use cortland_core::{CoreError, LibraryUpdate, SearchResultId, traits::LibraryRating};
use song_edits::{Direction, EditStep};
use std::{collections::hash_map::Entry, hash::Hash};

/// Values shown at once and saved one at a time, so the last choice always wins.
struct PendingWrites<K, V>(HashMap<K, PendingWrite<V>>);

struct PendingWrite<V> {
    confirmed: V,
    target: V,
}

#[derive(Debug, PartialEq, Eq)]
enum Settled<V> {
    /// The value changed again while the last one was being saved.
    Send(V),
    Done(V),
    /// Nothing newer is waiting, so show this value again.
    Failed(V),
}

impl<K, V> Default for PendingWrites<K, V> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Eq + Hash, V: Copy + Eq> PendingWrites<K, V> {
    fn target(&self, key: &K) -> Option<V> {
        self.0.get(key).map(|write| write.target)
    }

    /// Returns whether the caller has to send `target` now.
    fn begin(&mut self, key: K, confirmed: V, target: V) -> bool {
        match self.0.entry(key) {
            Entry::Occupied(mut write) => {
                write.get_mut().target = target;
                false
            }
            Entry::Vacant(slot) => {
                slot.insert(PendingWrite { confirmed, target });
                true
            }
        }
    }

    fn finish(&mut self, key: &K, sent: V, saved: bool) -> Settled<V> {
        let Some(write) = self.0.get_mut(key) else {
            return Settled::Done(sent);
        };
        if saved {
            write.confirmed = sent;
        }
        let PendingWrite { confirmed, target } = *write;
        if target != confirmed && target != sent {
            return Settled::Send(target);
        }
        self.0.remove(key);
        if target == confirmed {
            Settled::Done(confirmed)
        } else {
            Settled::Failed(confirmed)
        }
    }
}

pub(super) struct FeedbackChange {
    item: SearchResultId,
    before: Option<LibraryRating>,
    after: Option<LibraryRating>,
}

#[derive(PartialEq, Eq)]
enum FeedbackRead {
    Current,
    Superseded,
}

#[derive(Default)]
pub(super) struct ItemLibrary {
    feedback_writes: PendingWrites<SearchResultId, Option<LibraryRating>>,
    pin_writes: PendingWrites<String, bool>,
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

    fn item_feedback(&self, item: &SearchResultId) -> Option<LibraryRating> {
        if let Some(rating) = self.item_library.feedback_writes.target(item) {
            return rating;
        }
        let favorite = match item {
            SearchResultId::Song(id) => self.is_track_favorited(id),
            SearchResultId::Artist(id) => self.is_artist_favorited(id),
            _ => self.favorite_collections.contains(item),
        };
        if favorite {
            Some(LibraryRating::Like)
        } else {
            self.suggested_less
                .contains(item)
                .then_some(LibraryRating::Dislike)
        }
    }

    /// Artists have no ratings resource, so a saved artist favorite cannot be cleared.
    fn can_set_feedback(&self, item: &SearchResultId, rating: Option<LibraryRating>) -> bool {
        !self.is_broadcast_item(item)
            && (!self.is_live()
                || !matches!(item, SearchResultId::Artist(_))
                || (rating == Some(LibraryRating::Like) && !item.is_library_resource()))
    }

    pub(crate) fn can_favorite_artist(&self, id: &str) -> bool {
        let item = SearchResultId::Artist(id.to_owned());
        !self.is_live() || (!item.is_library_resource() && !self.is_artist_favorited(id))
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
            && self.item_library.feedback_writes.target(item).is_none()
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
        self.set_feedback(&target.item, favorite.then_some(LibraryRating::Like), cx);
    }

    pub(super) fn set_feedback(
        &mut self,
        item: &SearchResultId,
        rating: Option<LibraryRating>,
        cx: &mut Context<Self>,
    ) {
        self.change_feedback([(item.clone(), rating)], None, cx);
    }

    /// Change ratings as one undoable edit. Returns false when nothing would change.
    pub(super) fn change_feedback(
        &mut self,
        ratings: impl IntoIterator<Item = (SearchResultId, Option<LibraryRating>)>,
        replay: Option<Direction>,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut changes = Vec::new();
        for (item, after) in ratings {
            let before = self.item_feedback(&item);
            if before == after || !self.can_set_feedback(&item, after) {
                continue;
            }
            self.apply_item_feedback(&item, after);
            if self.is_live()
                && self
                    .item_library
                    .feedback_writes
                    .begin(item.clone(), before, after)
            {
                self.send_feedback(item.clone(), after, cx);
            }
            changes.push(FeedbackChange {
                item,
                before,
                after,
            });
        }
        let Some(first) = changes.first() else {
            return false;
        };
        let label = match (first.before, first.after) {
            (_, Some(LibraryRating::Like)) => crate::labels::FAVORITED,
            (_, Some(LibraryRating::Dislike)) => crate::labels::SUGGESTED_LESS,
            (Some(LibraryRating::Dislike), None) => crate::labels::SUGGESTED_AGAIN,
            _ => crate::labels::UNFAVORITED,
        };
        let subject = match changes.as_slice() {
            [change] => self.item_title(&change.item).map(str::to_owned),
            _ => None,
        }
        .unwrap_or_else(|| {
            let items: Vec<_> = changes.iter().map(|change| change.item.clone()).collect();
            song_edits::item_count(&items)
        });
        let reversible = changes
            .iter()
            .all(|change| self.can_set_feedback(&change.item, change.before));
        let step = reversible.then_some(EditStep::Feedback(changes));
        self.finish_edit(step, replay, label.with(&subject), cx);
        true
    }

    pub(super) fn replay_feedback(
        &mut self,
        changes: Vec<FeedbackChange>,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        let ratings = changes
            .into_iter()
            .map(|change| (change.item, change.before));
        self.change_feedback(ratings, Some(direction), cx)
    }

    fn item_title(&self, item: &SearchResultId) -> Option<&str> {
        match item {
            SearchResultId::Song(id) => self.library_track(id).map(|track| track.title.as_str()),
            SearchResultId::Artist(id) => {
                self.library.artist(id).map(|artist| artist.name.as_str())
            }
            SearchResultId::Album(id) | SearchResultId::Playlist(id) => self
                .library
                .collection(id)
                .map(|collection| collection.title.as_str()),
            _ => None,
        }
        .filter(|title| !title.is_empty())
    }

    fn send_feedback(
        &mut self,
        item: SearchResultId,
        rating: Option<LibraryRating>,
        cx: &mut Context<Self>,
    ) {
        // Keep the read deduplicated until it completes, but discard its pre-write value.
        if let Some(read) = self.item_library.feedback_reads.get_mut(&item) {
            *read = FeedbackRead::Superseded;
        }
        let update = LibraryUpdate::feedback(item.clone(), rating);
        self.request_library_update(cx, update, move |app, result, cx| {
            let settled = app
                .item_library
                .feedback_writes
                .finish(&item, rating, result.is_ok());
            match settled {
                Settled::Send(rating) => app.send_feedback(item, rating, cx),
                Settled::Done(rating) => app.finish_feedback(item, rating, cx),
                Settled::Failed(rating) => {
                    app.apply_item_feedback(&item, rating);
                    app.report_unsaved_edit(result, cx);
                }
            }
        });
    }

    fn finish_feedback(
        &mut self,
        item: SearchResultId,
        rating: Option<LibraryRating>,
        cx: &mut Context<Self>,
    ) {
        // A library snapshot read before the write may have replaced this meanwhile.
        self.apply_item_feedback(&item, rating);
        self.invalidate_library_sections(cx);
        if !matches!(item, SearchResultId::Song(_)) {
            return;
        }
        if let Some(playlist) = self.favorite_playlist_id() {
            self.refresh_edited_playlist(playlist.to_owned(), cx);
        } else {
            self.load_personal_playlists(cx);
        }
        if rating == Some(LibraryRating::Like)
            && self.app_settings().library.auto_add_favorites_to_library
        {
            self.request_library_add(item, cx);
        }
    }

    /// The change was already on screen, so its notice no longer holds.
    fn report_unsaved_edit(
        &mut self,
        result: cortland_core::CoreResult<()>,
        cx: &mut Context<Self>,
    ) {
        self.dismiss_edit_notice(cx);
        self.playback_error = result.err().map(CoreError::into);
    }

    /// Pin or unpin as an undoable edit. Returns false when nothing would change.
    pub(super) fn pin_playlist(
        &mut self,
        id: &str,
        pinned: bool,
        replay: Option<Direction>,
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self
            .item_library
            .pin_writes
            .target(&id.to_owned())
            .unwrap_or_else(|| self.playlist_pin_ids().iter().any(|pin| pin == id));
        if before == pinned || !self.playlist_can_pin(id) {
            return false;
        }
        self.set_playlist_pin(id, pinned, cx);
        if self.is_live()
            && self
                .item_library
                .pin_writes
                .begin(id.to_owned(), before, pinned)
        {
            self.send_playlist_pin(id.to_owned(), pinned, cx);
        }
        let label = if pinned {
            crate::labels::PINNED
        } else {
            crate::labels::UNPINNED
        };
        let notice = label.with(self.playlist_name(id));
        let step = EditStep::Pin {
            id: id.to_owned(),
            pinned: before,
        };
        self.finish_edit(Some(step), replay, notice, cx);
        true
    }

    fn send_playlist_pin(&mut self, id: String, pinned: bool, cx: &mut Context<Self>) {
        let update = LibraryUpdate::SetPlaylistPin {
            id: id.clone(),
            pinned,
        };
        self.request_library_update(cx, update, move |app, result, cx| {
            let settled = app
                .item_library
                .pin_writes
                .finish(&id, pinned, result.is_ok());
            match settled {
                Settled::Send(pinned) => app.send_playlist_pin(id, pinned, cx),
                Settled::Done(pinned) => app.set_playlist_pin(&id, pinned, cx),
                Settled::Failed(pinned) => {
                    app.set_playlist_pin(&id, pinned, cx);
                    app.report_unsaved_edit(result, cx);
                }
            }
        });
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

#[cfg(test)]
mod tests {
    use super::{PendingWrites, Settled};

    #[test]
    fn a_change_made_during_a_write_is_sent_next() {
        let mut writes = PendingWrites::default();
        assert!(writes.begin("song", 0, 1));
        assert!(!writes.begin("song", 1, 2));
        assert_eq!(writes.finish(&"song", 1, true), Settled::Send(2));
        assert_eq!(writes.finish(&"song", 2, true), Settled::Done(2));
        assert_eq!(writes.target(&"song"), None);
    }

    #[test]
    fn undoing_during_a_write_restores_the_saved_value() {
        let mut writes = PendingWrites::default();
        writes.begin("song", 0, 1);
        writes.begin("song", 1, 0);
        assert_eq!(writes.finish(&"song", 1, true), Settled::Send(0));
        assert_eq!(writes.finish(&"song", 0, false), Settled::Failed(1));

        // A failed write that was already undone leaves nothing to send or report.
        writes.begin("song", 0, 1);
        writes.begin("song", 1, 0);
        assert_eq!(writes.finish(&"song", 1, false), Settled::Done(0));
    }
}
