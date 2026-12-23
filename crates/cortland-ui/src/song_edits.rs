//! Playlist and queue edits made in place, and the undo history shared by every
//! reversible change. Playlist edits show at once and are written to Apple Music
//! one at a time.
use super::*;
use crate::{
    labels::dialogs,
    metadata::{METADATA, Unit},
};
use cortland_core::{
    CoreError, IncomingTrack, LibraryUpdate, ListPatch, PlaylistDetails, PlaylistEntry,
    PlaylistGap, PlaylistRevision, TrackEdit, TrackEditOutcome, traits::PlaylistEdits,
};
use playlist_footer::SuggestionOutcome;
use std::collections::VecDeque;

const UNDO_LIMIT: usize = 32;
const NOTICE_DURATION: Duration = Duration::from_secs(6);

#[derive(Default)]
pub(super) struct SongEdits {
    /// Waiting writes by playlist. The first one is in flight.
    writes: HashMap<String, VecDeque<TrackWrite>>,
    undo: Vec<EditStep>,
    redo: Vec<EditStep>,
    /// An undo or redo asked for while the edit it reverses was still being saved.
    waiting: Option<Direction>,
    /// How the last visible edit moved each row, and how many edits there have been.
    shift: Option<(String, Vec<RowMotion>)>,
    shifts: usize,
    pub(super) notice: Option<EditNotice>,
    notice_timer: Option<Task<()>>,
}

/// Rows that move further than this start from here, so they never cross the page.
const ROW_SHIFT_LIMIT: f32 = 6.;

/// Where a row begins its move to its new place in a list.
#[derive(Clone, Copy)]
pub(crate) enum RowMotion {
    Shifted(f32),
    Added,
}

impl RowMotion {
    pub(crate) fn offset(self, progress: f32) -> f32 {
        match self {
            Self::Shifted(rows) => rows * (1. - progress),
            Self::Added => 0.,
        }
    }

    pub(crate) fn opacity(self, progress: f32) -> f32 {
        match self {
            Self::Shifted(_) => 1.,
            Self::Added => progress,
        }
    }
}

#[derive(Clone)]
pub(super) struct EditNotice {
    pub(super) text: String,
    /// The edit named in the notice can still be reversed from it.
    pub(super) reversible: Option<Direction>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Direction {
    Undo,
    Redo,
}

pub(super) enum EditStep {
    Queue(QueueEdit),
    Autoplay(Box<autoplay::AutoplayEdit>),
    /// The entries a clear removed.
    History(Arc<Vec<HistoryEntry>>),
    Feedback(Vec<item_library::FeedbackChange>),
    /// Whether the playlist was pinned before.
    Pin {
        id: String,
        pinned: bool,
    },
    /// The fields to put back.
    Details {
        id: String,
        edits: PlaylistEdits,
    },
    Playlist {
        id: String,
        /// Reverses the visible change. Absent when only Apple knows the result.
        local: Option<ListPatch<Track>>,
        /// The saved change. Absent for offline demo playlists.
        revision: Option<PlaylistRevision>,
    },
}

struct TrackWrite {
    edit: Option<TrackEdit>,
    local: Option<ListPatch<Track>>,
    /// Set when this write itself reverses or repeats an earlier edit.
    replay: Option<Direction>,
    insert: Option<PlaylistInsert>,
    notice: String,
}

/// Songs on their way into a playlist, kept while the listener decides whether
/// to add duplicates.
#[derive(Clone)]
pub(super) struct PlaylistInsert {
    pub(super) playlist: String,
    pub(super) items: Vec<SearchResultId>,
    /// Appends when absent.
    pub(super) before: Option<usize>,
    pub(super) window: AnyWindowHandle,
}

pub(super) struct PendingInsert {
    insert: PlaylistInsert,
    accepted: Option<TrackEdit>,
}

pub(super) struct QueueEdit {
    before: Arc<Vec<QueuedTrack>>,
    after: std::sync::Weak<Vec<QueuedTrack>>,
    cursor: Option<usize>,
    /// The repeat mode to put back, when the edit also changed it.
    repeat: Option<RepeatMode>,
}

impl QueueEdit {
    /// Playback may have advanced or refilled the queue since this edit.
    fn valid(&self, queue: &Arc<Vec<QueuedTrack>>, cursor: Option<usize>) -> bool {
        self.cursor == cursor && self.after.ptr_eq(&Arc::downgrade(queue))
    }
}

impl SongEdits {
    pub(super) fn push(&mut self, step: EditStep, replay: Option<Direction>) {
        let stack = match replay {
            Some(Direction::Undo) => &mut self.redo,
            Some(Direction::Redo) => &mut self.undo,
            None => {
                self.redo.clear();
                &mut self.undo
            }
        };
        if stack.len() == UNDO_LIMIT {
            stack.remove(0);
        }
        stack.push(step);
    }

    fn stack(&mut self, direction: Direction) -> &mut Vec<EditStep> {
        match direction {
            Direction::Undo => &mut self.undo,
            Direction::Redo => &mut self.redo,
        }
    }

    /// A write still in flight will change what `direction` should reverse.
    fn unsettled(&self, direction: Direction) -> bool {
        self.writes
            .values()
            .flatten()
            .any(|write| write.replay != Some(direction))
    }
}

fn replay_label(direction: Direction) -> String {
    match direction {
        Direction::Undo => crate::labels::EDIT_UNDONE,
        Direction::Redo => crate::labels::EDIT_REDONE,
    }
    .text()
    .into()
}

pub(super) fn item_count(items: &[SearchResultId]) -> String {
    let songs = items
        .iter()
        .all(|item| matches!(item, SearchResultId::Song(_)));
    METADATA.count(
        if songs { Unit::Song } else { Unit::Item },
        items.len() as u64,
    )
}

impl CortlandApp {
    pub(super) fn show_edit_notice(
        &mut self,
        text: String,
        reversible: Option<Direction>,
        cx: &mut Context<Self>,
    ) {
        self.song_edits.notice = Some(EditNotice { text, reversible });
        self.song_edits.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(NOTICE_DURATION).await;
            let _ = this.update(cx, |app, cx| {
                app.song_edits.notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn dismiss_edit_notice(&mut self, cx: &mut Context<Self>) {
        self.song_edits.notice = None;
        self.song_edits.notice_timer = None;
        cx.notify();
    }

    pub(super) fn record_queue_edit(
        &mut self,
        before: Arc<Vec<QueuedTrack>>,
        repeat: Option<RepeatMode>,
    ) {
        self.song_edits.push(
            EditStep::Queue(QueueEdit {
                before,
                after: Arc::downgrade(&self.playback_order),
                cursor: self.queue_cursor,
                repeat,
            }),
            None,
        );
    }

    pub(crate) fn playlist_shift_count(&self) -> usize {
        self.song_edits.shifts
    }

    pub(crate) fn playlist_row_motion(&self, id: &str, row: usize) -> RowMotion {
        self.song_edits
            .shift
            .as_ref()
            .filter(|(playlist, _)| playlist == id)
            .and_then(|(_, rows)| rows.get(row))
            .copied()
            .unwrap_or(RowMotion::Shifted(0.))
    }

    pub(super) fn playlist_name(&self, id: &str) -> &str {
        self.library
            .collection(id)
            .map_or("", |playlist| playlist.title.as_str())
    }

    /// Rows can move or leave only while the visible list matches what the
    /// pending writes will produce.
    pub(crate) fn can_remove_playlist_rows(&self, id: &str) -> bool {
        let writes = self.song_edits.writes.get(id);
        self.library
            .collection(id)
            .is_some_and(|playlist| self.playlist_can_edit(playlist))
            && self.collection_load_complete(id)
            && writes.is_none_or(|writes| writes.iter().all(|write| write.insert.is_none()))
            && (writes.is_some() || !self.playlist_writes.contains(id))
    }

    pub(crate) fn can_reorder_playlist(&self, id: &str) -> bool {
        self.can_remove_playlist_rows(id)
            && !(self.is_live() && self.favorite_playlist_id() == Some(id))
    }

    /// Playlist rows keep their identity through an edit, so the row that is
    /// playing has to follow its song.
    fn patch_playlist(&mut self, id: &str, patch: ListPatch<Track>) -> Option<ListPatch<Track>> {
        let tracks = self
            .library
            .matching_collection_tracks_mut(|playlist| playlist.id == id)?;
        let playing = self
            .playing_collection
            .as_mut()
            .filter(|(source, _)| source.id == id)
            .map(|(_, row)| row);
        let song = playing
            .as_ref()
            .and_then(|row| Some(tracks.get(**row)?.id.clone()));
        let motion = patch
            .origins()
            .enumerate()
            .map(|(row, origin)| {
                origin.map_or(RowMotion::Added, |origin| {
                    RowMotion::Shifted(
                        (origin as f32 - row as f32).clamp(-ROW_SHIFT_LIMIT, ROW_SHIFT_LIMIT),
                    )
                })
            })
            .collect();
        let undo = patch.apply(tracks)?;
        self.song_edits.shift = Some((id.to_owned(), motion));
        self.song_edits.shifts += 1;
        if let Some((row, song)) = playing.zip(song) {
            let old = *row;
            if let Some(nearest) = tracks
                .iter()
                .enumerate()
                .filter(|(_, track)| track.id == song)
                .map(|(index, _)| index)
                .min_by_key(|index| index.abs_diff(old))
            {
                *row = nearest;
            }
        }
        Some(undo)
    }

    /// Keep the listed rows, in this order.
    pub(super) fn arrange_playlist(
        &mut self,
        id: &str,
        order: &[usize],
        notice: String,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(playlist) = self.library.collection(id) else {
            return false;
        };
        let visible: Vec<_> = playlist
            .tracks
            .iter()
            .map(|track| track.id.clone())
            .collect();
        if order.len() < visible.len() {
            // Queued songs outlive the playlist that supplied them.
            let kept: HashSet<_> = order.iter().copied().collect();
            let removed: Vec<_> = playlist
                .tracks
                .iter()
                .enumerate()
                .filter(|(index, _)| !kept.contains(index))
                .map(|(_, track)| (track.id.clone(), track.clone()))
                .collect();
            self.queued_track_details.extend(removed);
        }
        let Some(undo) = self.patch_playlist(id, ListPatch::arrange(visible.len(), order)) else {
            return false;
        };
        let edit = TrackEdit::Arrange {
            visible,
            order: order.to_vec(),
        };
        self.save_track_edit(id, edit, Some(undo), None, notice, cx);
        true
    }

    fn save_track_edit(
        &mut self,
        id: &str,
        edit: TrackEdit,
        local: Option<ListPatch<Track>>,
        replay: Option<Direction>,
        notice: String,
        cx: &mut Context<Self>,
    ) {
        if self.is_live() {
            let write = TrackWrite {
                edit: Some(edit),
                local,
                replay,
                insert: None,
                notice,
            };
            self.queue_track_write(id, write, cx);
        } else {
            self.finish_local_edit(id, local, replay, notice, cx);
        }
        cx.notify();
    }

    fn finish_local_edit(
        &mut self,
        id: &str,
        local: Option<ListPatch<Track>>,
        replay: Option<Direction>,
        notice: String,
        cx: &mut Context<Self>,
    ) {
        self.finish_edit_step(id, local, None, replay, notice, cx);
        self.load_playlist_footer(cx);
    }

    pub(super) fn finish_edit_step(
        &mut self,
        id: &str,
        local: Option<ListPatch<Track>>,
        revision: Option<PlaylistRevision>,
        replay: Option<Direction>,
        notice: String,
        cx: &mut Context<Self>,
    ) {
        let step = (local.is_some() || revision.is_some()).then(|| EditStep::Playlist {
            id: id.to_owned(),
            local,
            revision,
        });
        self.finish_edit(step, replay, notice, cx);
    }

    /// Announce a change, with a way to reverse it when there is one.
    pub(super) fn finish_edit(
        &mut self,
        step: Option<EditStep>,
        replay: Option<Direction>,
        notice: String,
        cx: &mut Context<Self>,
    ) {
        let reversible = step.map(|step| {
            self.song_edits.push(step, replay);
            match replay {
                Some(Direction::Undo) => Direction::Redo,
                _ => Direction::Undo,
            }
        });
        self.show_edit_notice(notice, reversible, cx);
    }

    /// Show saved playlist details. `undo` holds the values they replaced.
    pub(super) fn finish_details_edit(
        &mut self,
        id: String,
        edits: PlaylistEdits,
        undo: PlaylistEdits,
        replay: Option<Direction>,
        cx: &mut Context<Self>,
    ) {
        self.apply_playlist_details(&id, edits, cx);
        let notice = match replay {
            Some(direction) => replay_label(direction),
            None => crate::labels::PLAYLIST_UPDATED.with(self.playlist_name(&id)),
        };
        self.finish_edit(
            Some(EditStep::Details { id, edits: undo }),
            replay,
            notice,
            cx,
        );
    }

    fn playlist_write_error(&self, id: &str, error: CoreError) -> player::PlaybackNotice {
        match error {
            CoreError::PlaylistChanged => crate::labels::PLAYLIST_CHANGED
                .with(self.playlist_name(id))
                .into(),
            error => error.into(),
        }
    }

    fn queue_track_write(&mut self, id: &str, write: TrackWrite, cx: &mut Context<Self>) {
        let writes = self.song_edits.writes.entry(id.to_owned()).or_default();
        writes.push_back(write);
        if writes.len() > 1 {
            return;
        }
        if self.playlist_writes.insert(id.to_owned()) {
            self.start_track_write(id.to_owned(), cx);
        } else {
            // A details edit or suggestion is still being saved.
            self.fail_track_writes(id.to_owned(), dialogs::BUSY.text().into(), cx);
        }
    }

    fn start_track_write(&mut self, id: String, cx: &mut Context<Self>) {
        let Some(edit) = self
            .song_edits
            .writes
            .get_mut(&id)
            .and_then(|writes| writes.front_mut()?.edit.take())
        else {
            self.song_edits.writes.remove(&id);
            self.playlist_writes.remove(&id);
            return;
        };
        let playlist = id.clone();
        self.catalog_request(
            cx,
            move |provider| edit.submit(provider, &playlist),
            move |app, result, cx| app.finish_track_write(id, result, cx),
        );
    }

    fn finish_track_write(
        &mut self,
        id: String,
        result: CoreResult<TrackEditOutcome>,
        cx: &mut Context<Self>,
    ) {
        let outcome = match result {
            Ok(outcome) => outcome,
            Err(error) => {
                let notice = self.playlist_write_error(&id, error);
                self.fail_track_writes(id, notice, cx);
                return;
            }
        };
        let Some(write) = self
            .song_edits
            .writes
            .get_mut(&id)
            .and_then(VecDeque::pop_front)
        else {
            return;
        };
        match outcome {
            TrackEditOutcome::Saved(revision) => {
                // Only the server can describe rows whose local change is unknown.
                let refresh = write.local.is_none() || self.collection_loading(&id);
                if write.replay.is_some() {
                    self.finish_playlist_suggestion(&id, SuggestionOutcome::Replayed);
                } else if write.insert.is_some() {
                    self.finish_playlist_suggestion(&id, SuggestionOutcome::Added);
                }
                self.finish_edit_step(&id, write.local, revision, write.replay, write.notice, cx);
                if refresh {
                    self.refresh_edited_playlist(id.clone(), cx);
                }
            }
            TrackEditOutcome::Duplicates {
                count, accepted, ..
            } => {
                self.song_edits.waiting = None;
                self.finish_playlist_suggestion(&id, SuggestionOutcome::Asked);
                if let Some(insert) = write.insert {
                    self.ask_about_duplicates(insert, Some(accepted), count, cx);
                }
            }
        }
        self.start_track_write(id, cx);
        if let Some(direction) = self.song_edits.waiting.take() {
            self.replay_song_edit(direction, cx);
        }
    }

    /// Roll back every unsaved edit, then show what Apple Music has.
    fn fail_track_writes(
        &mut self,
        id: String,
        notice: player::PlaybackNotice,
        cx: &mut Context<Self>,
    ) {
        let owned = self
            .song_edits
            .writes
            .get(&id)
            .and_then(VecDeque::front)
            .is_some_and(|write| write.edit.is_none());
        for write in self
            .song_edits
            .writes
            .remove(&id)
            .into_iter()
            .flatten()
            .rev()
        {
            if let Some(undo) = write.local {
                self.patch_playlist(&id, undo);
            }
        }
        if owned {
            self.playlist_writes.remove(&id);
        }
        self.song_edits.waiting = None;
        self.finish_playlist_suggestion(&id, SuggestionOutcome::Failed);
        self.playback_error = Some(notice);
        self.refresh_edited_playlist(id, cx);
        cx.notify();
    }

    pub(super) fn can_insert_into_playlist(&self, id: &str) -> bool {
        self.library
            .collection(id)
            .is_some_and(|playlist| self.playlist_can_edit(playlist))
            && (self.song_edits.writes.contains_key(id) || !self.playlist_writes.contains(id))
    }

    pub(super) fn insert_into_playlist(&mut self, insert: PlaylistInsert, cx: &mut Context<Self>) {
        if insert.items.is_empty() {
            return;
        }
        if !self.can_insert_into_playlist(&insert.playlist) {
            self.playback_error = Some(dialogs::BUSY.text().into());
            cx.notify();
            return;
        }
        if !self.is_live() {
            let tracks = &self.library.collection(&insert.playlist).unwrap().tracks;
            let entries: Vec<_> = tracks.iter().map(PlaylistEntry::from).collect();
            let count = PlaylistEntry::duplicate_count(
                &entries,
                insert
                    .items
                    .iter()
                    .map(|item| (item, self.item_recording_code(item))),
            );
            if count > 0 {
                self.ask_about_duplicates(insert, None, count, cx);
            } else {
                self.insert_demo_tracks(insert, cx);
            }
            return;
        }
        let gap = insert.before.and_then(|before| {
            let playlist = self.library.collection(&insert.playlist)?;
            Some(PlaylistGap {
                visible: playlist
                    .tracks
                    .iter()
                    .map(|track| track.id.clone())
                    .collect(),
                before,
            })
        });
        let tracks = insert
            .items
            .iter()
            .map(|item| IncomingTrack {
                item: item.clone(),
                isrc: self.item_recording_code(item).map(str::to_owned),
            })
            .collect();
        let edit = TrackEdit::Insert {
            tracks,
            gap,
            accepted: None,
        };
        self.queue_insert(insert, edit, cx);
    }

    fn item_recording_code(&self, item: &SearchResultId) -> Option<&str> {
        match item {
            SearchResultId::Song(id) => self.library_track(id)?.isrc.as_deref(),
            _ => None,
        }
    }

    fn insert_notice(&self, insert: &PlaylistInsert) -> String {
        crate::labels::ADDED_TO.with_pair(
            &item_count(&insert.items),
            self.playlist_name(&insert.playlist),
        )
    }

    fn queue_insert(&mut self, insert: PlaylistInsert, edit: TrackEdit, cx: &mut Context<Self>) {
        let write = TrackWrite {
            edit: Some(edit),
            local: None,
            replay: None,
            notice: self.insert_notice(&insert),
            insert: Some(insert.clone()),
        };
        self.queue_track_write(&insert.playlist, write, cx);
        cx.notify();
    }

    fn insert_demo_tracks(&mut self, insert: PlaylistInsert, cx: &mut Context<Self>) {
        let tracks: Vec<_> = insert
            .items
            .iter()
            .filter_map(|item| match item {
                SearchResultId::Song(id) => self.library_track(id).cloned(),
                _ => None,
            })
            .collect();
        if tracks.is_empty() {
            return;
        }
        let notice = self.insert_notice(&insert);
        let len = self
            .library
            .collection(&insert.playlist)
            .map_or(0, |playlist| playlist.tracks.len());
        let patch = ListPatch::insert(len, insert.before.unwrap_or(len), tracks);
        if let Some(undo) = self.patch_playlist(&insert.playlist, patch) {
            self.finish_local_edit(&insert.playlist, Some(undo), None, notice, cx);
        }
    }

    fn ask_about_duplicates(
        &mut self,
        insert: PlaylistInsert,
        accepted: Option<TrackEdit>,
        count: usize,
        cx: &mut Context<Self>,
    ) {
        let name = self.playlist_name(&insert.playlist).to_owned();
        let window = insert.window;
        let pending = PendingInsert { insert, accepted };
        let entity = cx.weak_entity();
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| {
                let _ = entity.update(cx, |app, cx| {
                    app.confirm_duplicates(pending, name, count, window, cx);
                });
            });
        });
    }

    pub(super) fn insert_duplicates(&mut self, pending: PendingInsert, cx: &mut Context<Self>) {
        let PendingInsert { insert, accepted } = pending;
        if !self.can_insert_into_playlist(&insert.playlist) {
            self.playback_error = Some(dialogs::BUSY.text().into());
            cx.notify();
            return;
        }
        match accepted {
            Some(edit) => self.queue_insert(insert, edit, cx),
            None => self.insert_demo_tracks(insert, cx),
        }
    }

    pub(super) fn replay_song_edit(&mut self, direction: Direction, cx: &mut Context<Self>) {
        if self.song_edits.unsettled(direction) {
            self.song_edits.waiting = Some(direction);
            return;
        }
        // Steps that no longer apply give way to the one before them.
        while let Some(step) = self.song_edits.stack(direction).pop() {
            if self.replay_step(step, direction, cx) {
                cx.notify();
                return;
            }
        }
    }

    /// Returns false when the step has nothing left to change.
    fn replay_step(
        &mut self,
        step: EditStep,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        match step {
            EditStep::Queue(_) | EditStep::Autoplay(_) | EditStep::History(_)
                if self.playback_pending() =>
            {
                self.song_edits.stack(direction).push(step);
            }
            EditStep::Queue(edit) => {
                if !edit.valid(&self.playback_order, self.queue_cursor) {
                    return false;
                }
                let before = std::mem::replace(&mut self.playback_order, edit.before);
                let repeat = edit.repeat.map(|repeat| {
                    let current = self.playback.repeat;
                    self.set_repeat(repeat, cx);
                    current
                });
                let step = EditStep::Queue(QueueEdit {
                    before,
                    after: Arc::downgrade(&self.playback_order),
                    cursor: self.queue_cursor,
                    repeat,
                });
                self.prepare_autoplay(cx);
                self.prepare_playback_boundary();
                self.finish_edit(Some(step), Some(direction), replay_label(direction), cx);
            }
            EditStep::Autoplay(edit) => {
                let Some(step) = self.replay_autoplay(*edit, cx) else {
                    return false;
                };
                self.finish_edit(Some(step), Some(direction), replay_label(direction), cx);
            }
            EditStep::History(cleared) => {
                if direction == Direction::Undo {
                    self.restore_playback_history(&cleared);
                    let step = EditStep::History(cleared);
                    self.finish_edit(Some(step), Some(direction), replay_label(direction), cx);
                } else {
                    self.clear_playback_history(Some(direction), cx);
                }
                self.prepare_playback_boundary();
            }
            EditStep::Feedback(changes) => return self.replay_feedback(changes, direction, cx),
            EditStep::Pin { id, pinned } => {
                return self.pin_playlist(&id, pinned, Some(direction), cx);
            }
            EditStep::Details { id, edits } => {
                return self.replay_details(id, edits, direction, cx);
            }
            EditStep::Playlist {
                id,
                local,
                revision,
            } => return self.replay_playlist(id, local, revision, direction, cx),
        }
        true
    }

    /// Keep a step until its playlist can accept it.
    fn postpone_replay(&mut self, step: EditStep, direction: Direction) {
        self.song_edits.stack(direction).push(step);
        self.playback_error = Some(dialogs::BUSY.text().into());
    }

    fn replay_details(
        &mut self,
        id: String,
        edits: PlaylistEdits,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(playlist) = self
            .library
            .collection(&id)
            .filter(|playlist| self.playlist_can_edit(playlist))
        else {
            return false;
        };
        let previous = PlaylistDetails::from(playlist);
        if self.playlist_writes.contains(&id) {
            self.postpone_replay(EditStep::Details { id, edits }, direction);
            return true;
        }
        let undo = edits.inverse(&previous);
        let update = LibraryUpdate::EditPlaylist {
            playlist: id.clone(),
            previous,
            edits: edits.clone(),
        };
        self.request_library_update(cx, update, move |app, result, cx| match result {
            Ok(()) => app.finish_details_edit(id, edits, undo, Some(direction), cx),
            Err(error) => {
                app.playback_error = Some(app.playlist_write_error(&id, error));
                app.refresh_edited_playlist(id, cx);
            }
        })
    }

    fn replay_playlist(
        &mut self,
        id: String,
        local: Option<ListPatch<Track>>,
        revision: Option<PlaylistRevision>,
        direction: Direction,
        cx: &mut Context<Self>,
    ) -> bool {
        if !self
            .library
            .collection(&id)
            .is_some_and(|playlist| self.playlist_can_edit(playlist))
        {
            return false;
        }
        let ready = if local.is_some() {
            self.can_remove_playlist_rows(&id)
        } else {
            self.can_insert_into_playlist(&id)
        };
        if !ready {
            let step = EditStep::Playlist {
                id,
                local,
                revision,
            };
            self.postpone_replay(step, direction);
            return true;
        }
        let label = replay_label(direction);
        let undo = local.and_then(|patch| self.patch_playlist(&id, patch));
        match revision {
            Some(revision) if self.is_live() => {
                let edit = TrackEdit::Restore(revision);
                self.save_track_edit(&id, edit, undo, Some(direction), label, cx);
            }
            _ if undo.is_some() => {
                self.finish_local_edit(&id, undo, Some(direction), label, cx);
            }
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::{Arc, Direction, EditStep, QueueEdit, SongEdits, TrackWrite};

    #[test]
    fn queue_undo_rejects_cursor_changes_and_in_place_edits() {
        let mut queue = Arc::new(Vec::new());
        let undo = QueueEdit {
            before: Arc::default(),
            after: Arc::downgrade(&queue),
            cursor: None,
            repeat: None,
        };
        assert!(undo.valid(&queue, None));
        assert!(!undo.valid(&queue, Some(0)));
        Arc::make_mut(&mut queue).clear();
        assert!(!undo.valid(&queue, None));
    }

    #[test]
    fn a_new_edit_clears_redo_but_replaying_one_does_not() {
        let step = || EditStep::Playlist {
            id: String::new(),
            local: None,
            revision: None,
        };
        let mut edits = SongEdits::default();
        edits.push(step(), None);
        edits.push(step(), None);
        let undone = edits.stack(Direction::Undo).pop().unwrap();
        edits.push(undone, Some(Direction::Undo));
        assert_eq!((edits.undo.len(), edits.redo.len()), (1, 1));
        let redone = edits.stack(Direction::Redo).pop().unwrap();
        edits.push(redone, Some(Direction::Redo));
        assert_eq!((edits.undo.len(), edits.redo.len()), (2, 0));
        let undone = edits.stack(Direction::Undo).pop().unwrap();
        edits.push(undone, Some(Direction::Undo));
        edits.push(step(), None);
        assert_eq!((edits.undo.len(), edits.redo.len()), (2, 0));
        for _ in 0..40 {
            edits.push(step(), None);
        }
        assert_eq!(edits.undo.len(), super::UNDO_LIMIT);
    }

    #[test]
    fn undo_waits_for_new_edits_but_not_for_earlier_undos() {
        let write = |replay| TrackWrite {
            edit: None,
            local: None,
            replay,
            insert: None,
            notice: String::new(),
        };
        let mut edits = SongEdits::default();
        assert!(!edits.unsettled(Direction::Undo));
        let writes = edits.writes.entry("p".into()).or_default();
        writes.push_back(write(Some(Direction::Undo)));
        assert!(!edits.unsettled(Direction::Undo));
        assert!(edits.unsettled(Direction::Redo));
        let writes = edits.writes.get_mut("p").unwrap();
        writes.push_back(write(None));
        assert!(edits.unsettled(Direction::Undo));
    }
}
