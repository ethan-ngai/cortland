use super::*;

/// Whether each track's ID occurs in `queue`, found in one pass over it.
pub(super) fn already_queued<'a>(
    queue: &[QueuedTrack],
    tracks: impl Iterator<Item = &'a Track> + Clone,
) -> Vec<bool> {
    // Most queued songs differ from every candidate in their last characters.
    fn slot(id: &str) -> (usize, u64) {
        let tail = id
            .as_bytes()
            .last_chunk()
            .map_or(0, |b| u32::from_le_bytes(*b));
        let hash = tail.wrapping_mul(0x9e37_79b9) >> 20;
        ((hash >> 6) as usize, 1 << (hash & 63))
    }
    let mut endings = [0_u64; 64];
    let mut ids = HashMap::new();
    for track in tracks.clone() {
        let (word, bit) = slot(&track.id);
        endings[word] |= bit;
        ids.insert(track.id.as_str(), false);
    }
    for entry in queue.iter().filter(|entry| {
        let (word, bit) = slot(&entry.id);
        endings[word] & bit != 0
    }) {
        if let Some(queued) = ids.get_mut(entry.id.as_str()) {
            *queued = true;
        }
    }
    tracks.map(|track| ids[track.id.as_str()]).collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QueueStep {
    RepeatCurrent,
    History(usize),
    Entry(usize),
    Wrap(usize),
}

pub(super) fn plan_queue_step(
    order: &[QueuedTrack],
    next: usize,
    history_next: Option<usize>,
    repeat: RepeatMode,
    loading_source: bool,
    allowed: impl Fn(&QueuedTrack) -> bool,
) -> Option<QueueStep> {
    if repeat == RepeatMode::One {
        return Some(QueueStep::RepeatCurrent);
    }
    if let Some(index) = history_next {
        return Some(QueueStep::History(index));
    }
    if let Some((next, entry)) = order
        .iter()
        .enumerate()
        .skip(next)
        .find(|(_, entry)| allowed(entry))
    {
        let waits_for_source = loading_source
            && matches!(
                entry.placement,
                Some(QueuePlacement::AfterSource | QueuePlacement::Last)
            );
        return (!waits_for_source).then_some(QueueStep::Entry(next));
    }
    if repeat == RepeatMode::All && !loading_source {
        // A new pass starts with the source, which excludes consumed manual picks.
        return order
            .iter()
            .position(|entry| entry.placement.is_none() && allowed(entry))
            .map(QueueStep::Wrap);
    }
    None
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum QueuePlayback {
    Entry(u64),
    History(usize),
    Autoplay,
    Broadcast,
}

pub(super) use cortland_core::model::HistoryEntry;

pub(super) fn merge_manual_picks(
    source: &mut Vec<QueuedTrack>,
    current: usize,
    manual: Vec<QueuedTrack>,
) {
    let (front, after): (Vec<_>, Vec<_>) = manual
        .into_iter()
        .partition(|entry| is_front_pick(entry.placement));
    source.splice(current + 1..current + 1, front);
    let (after, last): (Vec<_>, Vec<_>) = after
        .into_iter()
        .partition(|entry| entry.placement == Some(QueuePlacement::AfterSource));
    source.extend(after);
    source.extend(last);
}

fn is_front_pick(placement: Option<QueuePlacement>) -> bool {
    matches!(
        placement,
        Some(QueuePlacement::Next | QueuePlacement::Append)
    )
}

fn manual_queue_end(upcoming: &[QueuedTrack]) -> usize {
    upcoming
        .iter()
        .take_while(|entry| is_front_pick(entry.placement))
        .count()
}

/// Playlist pages extend the source before either kind of tail pick.
pub(super) fn collection_tail_start(queue: &[QueuedTrack]) -> usize {
    queue
        .iter()
        .rposition(|entry| entry.placement.is_none() || is_front_pick(entry.placement))
        .map_or(0, |index| index + 1)
}

fn play_after_insert_at(upcoming: &[QueuedTrack]) -> usize {
    let source_end = collection_tail_start(upcoming);
    source_end
        + upcoming[source_end..]
            .iter()
            .take_while(|entry| entry.placement == Some(QueuePlacement::AfterSource))
            .count()
}

pub(super) fn shuffle_upcoming(queue: &mut [QueuedTrack], pins: &HashSet<usize>, shuffle: bool) {
    let reorder = |source: &mut [QueuedTrack]| {
        if shuffle {
            source.shuffle(&mut rand::rng());
        } else {
            source.sort_unstable_by_key(|entry| entry.source_index);
        }
    };
    if pins.is_empty() && queue.iter().all(|entry| entry.placement.is_none()) {
        return reorder(queue);
    }

    // Keep manual picks and pinned occurrences in place. Move the remaining
    // entries out and back without allocating a new ID for each song.
    let mut source = Vec::with_capacity(queue.len());
    let mut slots = Vec::with_capacity(queue.len());
    for entry in queue {
        if entry.placement.is_none() && !pins.contains(&entry.source_index) {
            source.push(std::mem::replace(
                entry,
                QueuedTrack {
                    id: String::new(),
                    source_index: 0,
                    placement: None,
                },
            ));
            slots.push(entry);
        }
    }
    reorder(&mut source);
    for (slot, entry) in slots.into_iter().zip(source) {
        *slot = entry;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueSection {
    Manual,
    Source,
    AfterSource,
    Last,
    Autoplay,
    History,
}

impl QueueSection {
    pub(crate) fn for_placement(placement: Option<QueuePlacement>) -> Self {
        match placement {
            None => Self::Source,
            Some(QueuePlacement::AfterSource) => Self::AfterSource,
            Some(QueuePlacement::Last) => Self::Last,
            Some(QueuePlacement::Next | QueuePlacement::Append) => Self::Manual,
        }
    }
}

pub(crate) struct QueuePanelSource<'a> {
    pub(crate) id: &'a str,
    pub(crate) title: &'a str,
    pub(crate) artwork_url: Option<&'a str>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueAvailability {
    Available,
    LoadingPlaylist,
    Empty,
}

impl CortlandApp {
    pub(super) fn queue_song_details(
        &self,
        id: &str,
        artist_song: Option<&(String, ArtistTopSong)>,
    ) -> Option<Track> {
        self.library_track(id)
            .or_else(|| self.current_track().filter(|track| track.id == id))
            .cloned()
            .or_else(|| {
                let (artist, song) = artist_song?;
                self.artist_song_metadata(artist, song)
            })
    }

    pub(crate) fn enqueue_song(
        &mut self,
        id: &str,
        artist_song: Option<&(String, ArtistTopSong)>,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        if !self.playback_pending()
            && let Some(track) = self.queue_song_details(id, artist_song)
        {
            self.enqueue_track(track, placement, cx);
        }
    }

    pub(super) fn replace_queue(&mut self, queue: Vec<QueuedTrack>, source: Option<QueueSource>) {
        self.queue_generation = self.queue_generation.wrapping_add(1);
        self.playback_order = Arc::new(queue);
        self.queue_source = source;
        self.queue_cursor = None;
        self.queue_pins.clear();
        self.playlist_queue_progress = None;
        self.playlist_queue_loaded = 0;
        self.history_cursor = None;
        self.history_pending = false;
        self.autoplay = Autoplay::default();
        self.queue_stopped = false;
    }

    pub(super) fn take_upcoming_manual(&self) -> Vec<QueuedTrack> {
        self.playback_order[self.upcoming_queue_start()..]
            .iter()
            .filter(|entry| entry.placement.is_some())
            .cloned()
            .collect()
    }

    pub(super) fn enqueue_track(
        &mut self,
        track: Track,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        if !self.can_play_song(&track) {
            return;
        }
        let id = if self.library_track(&track.id).is_none() {
            let id = track.id.clone();
            self.queued_track_details.insert(id.clone(), track);
            id
        } else {
            track.id
        };
        self.enqueue_track_ids(vec![id], placement, cx);
    }

    pub(super) fn enqueue_track_ids(
        &mut self,
        mut ids: Vec<String>,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) -> bool {
        ids.retain(|id| self.supports_song_id(id));
        if ids.is_empty() {
            return false;
        }
        let start = self.upcoming_queue_start();
        let upcoming = &self.playback_order[start..];
        let placement = if placement == QueuePlacement::Append && manual_queue_end(upcoming) == 0 {
            QueuePlacement::Next
        } else {
            placement
        };
        let insert_at = match placement {
            QueuePlacement::Next => start,
            QueuePlacement::Append => start + manual_queue_end(upcoming),
            QueuePlacement::AfterSource => {
                start + play_after_insert_at(&self.playback_order[start..])
            }
            QueuePlacement::Last if self.stations.has_queue() => {
                // A generated station never runs out of source tracks by design.
                self.playback_order[start..]
                    .iter()
                    .position(|entry| entry.placement.is_none())
                    .map_or(self.playback_order.len(), |index| start + index)
            }
            QueuePlacement::Last => self.playback_order.len(),
        };
        self.insert_queue_ids(ids, insert_at, placement, cx);
        true
    }

    fn insert_queue_ids(
        &mut self,
        ids: Vec<String>,
        insert_at: usize,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        let before = self.playback_order.clone();
        // Manually queued occurrences have their own IDs, even if the source playlist is still paging.
        let first_id = self
            .playback_order
            .iter()
            .filter(|entry| entry.placement.is_some())
            .map(|entry| entry.source_index)
            .min()
            .map_or(usize::MAX, |id| id - 1);
        Arc::make_mut(&mut self.playback_order).splice(
            insert_at..insert_at,
            ids.into_iter().enumerate().map(|(index, id)| QueuedTrack {
                id,
                source_index: first_id - index,
                placement: Some(placement),
            }),
        );
        self.invalidate_enqueued_recommendations(insert_at);
        self.prepare_autoplay(cx);
        if self.playlist_queue_progress == Some(PlaylistQueueProgress::Waiting) {
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
        }
        self.prefetch_upcoming_track();
        self.record_queue_edit(before, None);
        cx.notify();
    }

    /// Queue songs in the gap above an upcoming occurrence, or at the end.
    pub(super) fn insert_upcoming(
        &mut self,
        generation: u64,
        mut ids: Vec<String>,
        before: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        ids.retain(|id| self.supports_song_id(id));
        if ids.is_empty() || generation != self.queue_generation || !self.can_queue_from_menu() {
            return false;
        }
        let start = self.upcoming_queue_start();
        let Some(gap) = gap_index(&self.playback_order[start..], before) else {
            return false;
        };
        let placement = gap_placement(&self.playback_order[start..], gap);
        self.insert_queue_ids(ids, start + gap, placement, cx);
        true
    }

    /// Gather upcoming occurrences, in queue order, in the gap above another one.
    pub(crate) fn move_upcoming_tracks(
        &mut self,
        generation: u64,
        occurrences: &[usize],
        before: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        if generation != self.queue_generation || self.playback_pending() {
            return false;
        }
        let undo = self.playback_order.clone();
        let start = self.upcoming_queue_start();
        let Some(moved) = move_upcoming_block(&self.playback_order[start..], occurrences, before)
        else {
            return false;
        };
        Arc::make_mut(&mut self.playback_order).splice(start.., moved);
        self.queue_pins.extend(occurrences);
        self.prefetch_upcoming_track();
        self.record_queue_edit(undo, None);
        cx.notify();
        true
    }

    pub(crate) fn remove_upcoming_tracks(
        &mut self,
        generation: u64,
        occurrences: &[usize],
        cx: &mut Context<Self>,
    ) -> bool {
        if generation != self.queue_generation || self.playback_pending() {
            return false;
        }
        let removed: HashSet<_> = occurrences.iter().copied().collect();
        let start = self.upcoming_queue_start();
        if !self.playback_order[start..]
            .iter()
            .any(|entry| removed.contains(&entry.source_index))
        {
            return false;
        }
        let undo = self.playback_order.clone();
        let mut index = 0;
        Arc::make_mut(&mut self.playback_order).retain(|entry| {
            index += 1;
            index <= start || !removed.contains(&entry.source_index)
        });
        self.queue_pins.retain(|pin| !removed.contains(pin));
        self.prefetch_upcoming_track();
        self.record_queue_edit(undo, None);
        cx.notify();
        true
    }

    pub(crate) fn queue_availability(&self) -> QueueAvailability {
        if self.playlist_queue_progress == Some(PlaylistQueueProgress::Waiting) {
            return QueueAvailability::LoadingPlaylist;
        }
        if self.playlist_queue_progress.is_some()
            || self.has_upcoming_tracks()
            || self.queue_repeat_count().is_some()
            || self.stations.has_queue()
            || self.stations.broadcast_track().is_some()
            || self
                .history_cursor
                .is_some_and(|index| index + 1 < self.playback_history.len())
        {
            return QueueAvailability::Available;
        }
        if self.autoplay_is_loading()
            || self.autoplay_tracks().next().is_some()
            || self.autoplay_can_continue()
            || self.live_play_is_pending()
        {
            QueueAvailability::Available
        } else {
            QueueAvailability::Empty
        }
    }

    /// The playback order and the position of its first upcoming entry.
    pub(crate) fn queue_order(&self) -> (&Arc<Vec<QueuedTrack>>, usize) {
        (&self.playback_order, self.upcoming_queue_start())
    }

    /// Changes when a queued song can have lost its details. Songs held
    /// outside library collections keep theirs for as long as they are queued.
    pub(crate) fn queue_details_revision(&self) -> u64 {
        self.library.track_revision()
    }

    pub(crate) fn queue_generation(&self) -> u64 {
        self.queue_generation
    }

    pub(crate) fn move_upcoming_track(
        &mut self,
        generation: u64,
        from: usize,
        to: usize,
        cx: &mut Context<Self>,
    ) {
        if generation != self.queue_generation || self.playback_pending() {
            return;
        }
        let start = self.upcoming_queue_start();
        let undo = self.playback_order.clone();
        if move_upcoming_occurrence(
            &mut Arc::make_mut(&mut self.playback_order)[start..],
            from,
            to,
        ) {
            self.queue_pins.insert(from);
            self.prefetch_upcoming_track();
            self.record_queue_edit(undo, None);
            cx.notify();
        }
    }

    pub(crate) fn has_upcoming_tracks(&self) -> bool {
        self.playback_order[self.upcoming_queue_start()..]
            .iter()
            .any(|entry| !self.skips_song(&entry.id))
    }

    pub(crate) fn has_manual_queue_before_source(&self) -> bool {
        self.playback_order
            .get(self.upcoming_queue_start())
            .is_some_and(|entry| is_front_pick(entry.placement))
    }

    pub(super) fn upcoming_occurrence_position(
        &self,
        generation: u64,
        occurrence: usize,
    ) -> Option<(usize, usize)> {
        if generation != self.queue_generation || self.playback_pending() {
            return None;
        }
        let upcoming = &self.playback_order[self.upcoming_queue_start()..];
        upcoming
            .iter()
            .position(|entry| entry.source_index == occurrence)
            .map(|index| (index, upcoming.len()))
    }

    pub(super) fn can_queue_from_menu(&self) -> bool {
        self.can_play_queue() && !self.playback_pending()
    }

    pub(super) fn current_source_row(&self) -> Option<&QueuedTrack> {
        let row = &self.playback_order[self.queue_index()?];
        (row.placement.is_none() && self.history_cursor.is_none() && self.is_current_track(&row.id))
            .then_some(row)
    }

    pub(crate) fn play_after_source_title(&self) -> Option<&str> {
        let title = self
            .queue_list()
            .map(|list| list.title.as_str())
            .or_else(|| {
                self.queue_collection()
                    .map(|source| self.queue_source_name(source))
            })?;
        let has_source_tracks = self.playback_order[self.upcoming_queue_start()..]
            .iter()
            .any(|entry| entry.placement.is_none());
        let finishing_source = self.has_upcoming_tracks()
            && !self.playback.finished
            && !self.queue_stopped
            && self.current_source_row().is_some();
        if !has_source_tracks && !finishing_source && self.playlist_queue_progress.is_none() {
            return None;
        }
        Some(title)
    }

    pub(super) fn queue_list_cover(&self) -> Option<&Track> {
        self.queue_list()?;
        self.playback_order
            .iter()
            .find(|entry| entry.placement.is_none())
            .and_then(|entry| self.library_track(&entry.id))
    }

    pub(crate) fn queue_panel_source(&self) -> Option<QueuePanelSource<'_>> {
        if let Some(id) = self.stations.queue_id() {
            let source = self.stations.queue_source();
            return Some(QueuePanelSource {
                id,
                title: source.map_or("Radio", |source| source.title.as_str()),
                artwork_url: source.and_then(|source| source.artwork_url.as_deref()),
            });
        }
        if let Some(list) = self.queue_list()
            && (self.playback.repeat != RepeatMode::One || self.current_source_row().is_some())
        {
            let track = self.queue_list_cover()?;
            return Some(QueuePanelSource {
                id: &track.id,
                title: &list.title,
                artwork_url: track.artwork_url.as_deref(),
            });
        }
        let source = if self.playback.repeat == RepeatMode::One {
            self.playing_collection.as_ref().map(|(source, _)| source)
        } else {
            self.queue_collection()
        }?;
        let artwork_url = self
            .library
            .collection(&source.id)
            .and_then(|collection| collection.artwork_url.as_deref())
            .or_else(|| {
                self.queue_source_album_track(source)?
                    .artwork_url
                    .as_deref()
            });
        Some(QueuePanelSource {
            id: &source.id,
            title: self.queue_source_name(source),
            artwork_url,
        })
    }

    fn queue_source_name<'a>(&'a self, source: &PlaybackCollection) -> &'a str {
        self.library
            .collection(&source.id)
            .map(|collection| collection.title.as_str())
            .filter(|title| !title.trim().is_empty())
            .unwrap_or_else(|| match source.kind {
                CollectionKind::Album => self
                    .queue_source_album_track(source)
                    .map(|track| track.album.as_str())
                    .filter(|title| !title.trim().is_empty())
                    .unwrap_or("Current Album"),
                CollectionKind::Playlist => "Current Playlist",
            })
    }

    pub(super) fn queue_source_album_track(&self, source: &PlaybackCollection) -> Option<&Track> {
        self.current_track().filter(|track| {
            source.kind == CollectionKind::Album
                && (track.album_id.as_deref() == Some(source.id.as_str())
                    || self.track_album_id(track) == Some(source.id.as_str()))
        })
    }

    pub(crate) fn move_upcoming_track_to_edge(
        &mut self,
        generation: u64,
        from: usize,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        let Some((index, _)) = self.upcoming_occurrence_position(generation, from) else {
            return;
        };
        let upcoming = &self.playback_order[self.upcoming_queue_start()..];
        let target = match placement {
            QueuePlacement::Next => upcoming.first(),
            QueuePlacement::Append => {
                let boundary = manual_queue_end(upcoming);
                upcoming.get(boundary - usize::from(index < boundary))
            }
            QueuePlacement::AfterSource => {
                if upcoming[index].placement.is_none() || self.play_after_source_title().is_none() {
                    return;
                }
                let boundary = play_after_insert_at(upcoming);
                upcoming.get(boundary - usize::from(index < boundary))
            }
            QueuePlacement::Last => upcoming.last(),
        };
        if let Some(target) = target {
            let target = target.source_index;
            self.move_upcoming_track(generation, from, target, cx);
            if generation == self.queue_generation && !self.playback_pending() {
                let start = self.upcoming_queue_start();
                if let Some(entry) = Arc::make_mut(&mut self.playback_order)[start..]
                    .iter_mut()
                    .find(|entry| entry.source_index == from && entry.placement.is_some())
                {
                    entry.placement = Some(placement);
                    self.prepare_playback_boundary();
                    cx.notify();
                }
            }
        }
    }

    pub(crate) fn has_upcoming_tracks_outside_source(&self) -> bool {
        self.playback_order[self.upcoming_queue_start()..]
            .iter()
            .any(|entry| entry.placement.is_some())
    }

    pub(crate) fn queue_repeat_count(&self) -> Option<usize> {
        if self.playback.current_track_id.is_none() || self.stations.broadcast_track().is_some() {
            return None;
        }
        match self.playback.repeat {
            RepeatMode::One => self.current_track().map(|_| 1),
            RepeatMode::All if !self.stations.has_queue() => {
                let count = self
                    .playback_order
                    .iter()
                    .filter(|entry| entry.placement.is_none())
                    .count();
                (count > 0).then_some(count)
            }
            RepeatMode::All | RepeatMode::Off => None,
        }
    }

    pub(crate) fn clear_queue_section(
        &mut self,
        section: QueueSection,
        generation: u64,
        cx: &mut Context<Self>,
    ) {
        if self.playback_pending() || generation != self.queue_generation {
            return;
        }
        match section {
            QueueSection::History => self.clear_playback_history(None, cx),
            QueueSection::Autoplay => {
                let waiting = self.autoplay_is_waiting();
                let before = self.autoplay_snapshot();
                self.clear_autoplay();
                if waiting {
                    self.clear_finished_track(cx);
                } else {
                    self.record_autoplay_edit(before);
                }
                self.show_edit_notice(
                    crate::labels::AUTOPLAY_CLEARED.text().into(),
                    (!waiting).then_some(song_edits::Direction::Undo),
                    cx,
                );
            }
            _ => {
                let before = self.playback_order.clone();
                let repeat = self.playback.repeat;
                // A playlist that is still loading stops here and cannot resume.
                let reversible =
                    section != QueueSection::Source || self.playlist_queue_progress.is_none();
                let start = self.upcoming_queue_start();
                let mut index = 0;
                Arc::make_mut(&mut self.playback_order).retain(|entry| {
                    let keep =
                        index < start || QueueSection::for_placement(entry.placement) != section;
                    index += 1;
                    if !keep {
                        self.queue_pins.remove(&entry.source_index);
                    }
                    keep
                });
                if section == QueueSection::Source {
                    self.playlist_queue_progress = None;
                    if self.playback.repeat == RepeatMode::All
                        && self.queue_repeat_count().is_some()
                    {
                        self.set_repeat(RepeatMode::Off, cx);
                    }
                }
                self.prefetch_upcoming_track();
                if self.playback_order.len() != before.len() {
                    if reversible {
                        let repeat = (self.playback.repeat != repeat).then_some(repeat);
                        self.record_queue_edit(before, repeat);
                    }
                    self.show_edit_notice(
                        crate::labels::QUEUE_CLEARED.text().into(),
                        reversible.then_some(song_edits::Direction::Undo),
                        cx,
                    );
                }
            }
        }
        self.prepare_playback_boundary();
        cx.notify();
    }

    pub(super) fn clear_playback_history(
        &mut self,
        replay: Option<song_edits::Direction>,
        cx: &mut Context<Self>,
    ) {
        let cleared = std::mem::take(&mut self.playback_history);
        self.history_cursor = None;
        if !cleared.is_empty() {
            self.finish_edit(
                Some(song_edits::EditStep::History(cleared)),
                replay,
                crate::labels::HISTORY_CLEARED.text().into(),
                cx,
            );
        }
    }

    /// Put cleared history back before anything played since.
    pub(super) fn restore_playback_history(&mut self, cleared: &[HistoryEntry]) {
        let recent = &self.playback_history;
        let room = cortland_core::model::HISTORY_LIMIT.saturating_sub(recent.len());
        let kept = &cleared[cleared.len().saturating_sub(room)..];
        self.history_cursor = self.history_cursor.map(|cursor| cursor + kept.len());
        self.playback_history = Arc::new(kept.iter().chain(recent.iter()).cloned().collect());
    }

    pub(super) fn start_queue_playback(
        &mut self,
        id: String,
        source_index: usize,
        collection: Option<PlaybackCollection>,
        location: QueuePlayback,
        cx: &mut Context<Self>,
    ) {
        if self.skips_song(&id) {
            self.report_explicit(cx);
            return;
        }
        if self.live.is_some() {
            self.send_player(
                PlayerCommand::Play {
                    id,
                    broadcast: None,
                    source_index,
                    collection,
                    location,
                },
                cx,
            );
        } else if let Some(track) = self.library_track(&id).cloned() {
            self.start_track(&track);
            self.confirm_queue_play(&id, source_index, collection, location);
            self.load_fullscreen_artwork(cx);
            self.prepare_autoplay(cx);
        }
    }

    /// A new play of the same recording counts separately. A seek does not.
    pub fn playback_occurrence(&self) -> u64 {
        self.playback_occurrence
    }

    pub(super) fn confirm_queue_play(
        &mut self,
        id: &str,
        source_index: usize,
        collection: Option<PlaybackCollection>,
        location: QueuePlayback,
    ) {
        if let QueuePlayback::Entry(generation) = location {
            if self.queue_generation != generation {
                return;
            }
            self.queue_cursor = self
                .playback_order
                .iter()
                .position(|entry| entry.source_index == source_index && entry.id == id);
        }
        self.playback_occurrence = self.playback_occurrence.wrapping_add(1);
        self.playing_collection = collection.map(|source| (source, source_index));
        if self.playlist_queue_progress == Some(PlaylistQueueProgress::Waiting) {
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
        }
        self.queue_stopped = false;
        self.autoplay.waiting = false;
        self.history_cursor = if let QueuePlayback::History(index) = location {
            Some(index)
        } else {
            None
        };
        self.history_pending =
            self.history_cursor.is_none() && location != QueuePlayback::Broadcast;
        self.record_playback_history();
    }

    pub(super) fn record_playback_history(&mut self) {
        if !self.app_settings().integrations.records_local_history() {
            self.history_pending = false;
            return;
        }
        if self.history_pending
            && self.playback.is_playing
            && !self.playback.is_buffering
            && let Some(track) = self.current_track().cloned()
        {
            self.history_pending = false;
            let history = Arc::make_mut(&mut self.playback_history);
            if history.len() >= cortland_core::model::HISTORY_LIMIT {
                history.remove(0);
            }
            history.push(HistoryEntry {
                track,
                collection: self.playing_collection.clone(),
            });
        }
    }

    pub(crate) fn playback_history(&self) -> impl DoubleEndedIterator<Item = (usize, &Track)> {
        self.playback_history
            .iter()
            .map(|entry| &entry.track)
            .enumerate()
    }

    pub(crate) fn history_track(&self, index: usize) -> Option<&Track> {
        self.playback_history.get(index).map(|entry| &entry.track)
    }

    pub(crate) fn play_history_entry(&mut self, index: usize, cx: &mut Context<Self>) {
        if self.playback_pending() {
            return;
        }
        let Some(entry) = self.playback_history.get(index) else {
            return;
        };
        if self.skips_explicit() && entry.track.explicit {
            self.report_explicit(cx);
            return;
        }
        let track = entry.track.clone();
        let (source, occurrence) = entry
            .collection
            .clone()
            .map_or((None, 0), |(source, index)| (Some(source), index));
        self.queued_track_details
            .insert(track.id.clone(), track.clone());
        self.start_queue_playback(
            track.id,
            occurrence,
            source,
            QueuePlayback::History(index),
            cx,
        );
        cx.notify();
    }

    pub(super) fn stop_at_queue_end(&mut self, cx: &mut Context<Self>) {
        self.queue_stopped = true;
        if self.live.is_some() {
            if self.playback.is_playing {
                self.send_player(PlayerCommand::Pause, cx);
            }
        } else {
            self.playback.position = self.playback_playhead();
            self.playback.is_playing = false;
        }
    }

    pub(super) fn next_boundary_track_id(&self) -> Option<&str> {
        let current_id = self.playback.current_track_id.as_deref()?;
        if self.stations.broadcast_track().is_some() {
            return None;
        }
        match self.next_queue_step(self.playback.repeat) {
            Some(QueueStep::RepeatCurrent) => Some(current_id),
            Some(QueueStep::History(index)) => Some(self.playback_history[index].track.id.as_str()),
            Some(QueueStep::Entry(index) | QueueStep::Wrap(index)) => {
                Some(self.playback_order[index].id.as_str())
            }
            None if self.playlist_queue_progress.is_none() => {
                self.autoplay_tracks().next().map(|track| track.id.as_str())
            }
            None => None,
        }
    }

    pub(super) fn restart_repeating_track(&mut self, cx: &mut Context<Self>) {
        if let Some(index) = self.history_cursor {
            self.play_history_entry(index, cx);
        } else if let Some(index) = self.queue_index().filter(|&index| {
            self.playback.current_track_id.as_deref()
                == Some(self.playback_order[index].id.as_str())
        }) {
            self.start_queued_track(index, cx);
        } else if let Some(id) = self.playback.current_track_id.clone() {
            self.start_queue_playback(id, 0, None, QueuePlayback::Autoplay, cx);
        }
    }

    pub(super) fn advance_after_track(&mut self, cx: &mut Context<Self>) {
        if self.stations.broadcast_track().is_some() {
            return;
        }
        if !self.apply_queue_step(self.next_queue_step(self.playback.repeat), cx) {
            self.continue_after_queue(cx);
        }
    }

    pub(super) fn continue_after_queue(&mut self, cx: &mut Context<Self>) {
        if self.stations.has_queue() {
            if let Some(index) = self.queue_index() {
                self.refill_station_queue(index, true, cx);
            }
        } else if self.playlist_queue_progress.is_some() {
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Waiting);
        } else if self.playback.repeat == RepeatMode::Off && self.autoplay_enabled() {
            self.request_autoplay_advance(cx);
        } else {
            self.clear_finished_track(cx);
        }
    }
}

fn gap_index(upcoming: &[QueuedTrack], before: Option<usize>) -> Option<usize> {
    before.map_or(Some(upcoming.len()), |before| {
        upcoming
            .iter()
            .position(|entry| entry.source_index == before)
    })
}

/// A dropped pick joins the manual section it touches. Between source songs it
/// plays once at that spot, like Play Next.
fn gap_placement(upcoming: &[QueuedTrack], gap: usize) -> QueuePlacement {
    let previous = gap.checked_sub(1).map(|index| upcoming[index].placement);
    let next = upcoming.get(gap).map(|entry| entry.placement);
    let touches = |placement| previous == Some(Some(placement)) || next == Some(Some(placement));
    if previous.is_some_and(is_front_pick) || next.is_some_and(is_front_pick) {
        QueuePlacement::Append
    } else if touches(QueuePlacement::AfterSource) || (previous == Some(None) && next.is_none()) {
        QueuePlacement::AfterSource
    } else if touches(QueuePlacement::Last) {
        QueuePlacement::Last
    } else {
        QueuePlacement::Next
    }
}

fn move_upcoming_block(
    upcoming: &[QueuedTrack],
    occurrences: &[usize],
    before: Option<usize>,
) -> Option<Vec<QueuedTrack>> {
    let wanted: HashSet<_> = occurrences.iter().copied().collect();
    let picked: Vec<_> = (0..upcoming.len())
        .filter(|&index| wanted.contains(&upcoming[index].source_index))
        .collect();
    let gap = gap_index(upcoming, before)?;
    let order = cortland_core::move_block(upcoming.len(), &picked, gap)?;
    let rest: Vec<_> = upcoming
        .iter()
        .filter(|entry| !wanted.contains(&entry.source_index))
        .cloned()
        .collect();
    let gap = gap - picked.iter().filter(|&&index| index < gap).count();
    let placement = gap_placement(&rest, gap);
    Some(
        order
            .into_iter()
            .map(|index| {
                let mut entry = upcoming[index].clone();
                // Source songs stay part of their source wherever they move.
                if wanted.contains(&entry.source_index) && entry.placement.is_some() {
                    entry.placement = Some(placement);
                }
                entry
            })
            .collect(),
    )
}

fn move_upcoming_occurrence(queue: &mut [QueuedTrack], from: usize, to: usize) -> bool {
    if from == to {
        return false;
    }
    let Some(from) = queue.iter().position(|entry| entry.source_index == from) else {
        return false;
    };
    let Some(to) = queue.iter().position(|entry| entry.source_index == to) else {
        return false;
    };
    move_queue_item(queue, from, to)
}

pub(super) fn move_queue_item<T>(queue: &mut [T], from: usize, to: usize) -> bool {
    if from == to {
        return false;
    }
    if from < to {
        queue[from..=to].rotate_left(1);
    } else {
        queue[to..=from].rotate_right(1);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::{QueuedTrack, move_upcoming_occurrence};

    #[test]
    fn queued_candidates_match_a_scan_of_the_whole_queue() {
        let template = cortland_core::sample_library().collections()[0].tracks[0].clone();
        let queue = (0..2_000)
            .map(|index| QueuedTrack {
                id: (index * 3).to_string(),
                source_index: index,
                placement: None,
            })
            .collect::<Vec<_>>();
        let tracks = (0..300)
            .map(|index| cortland_core::Track {
                id: (index % 250 * 7).to_string(),
                ..template.clone()
            })
            .collect::<Vec<_>>();
        let expected = tracks
            .iter()
            .map(|track| queue.iter().any(|entry| entry.id == track.id))
            .collect::<Vec<_>>();
        assert_eq!(super::already_queued(&queue, tracks.iter()), expected);
        assert!(super::already_queued(&queue, [].iter()).is_empty());
    }

    #[test]
    fn filtered_steps_preserve_indices_tail_waits_and_source_repeat() {
        use super::{QueueStep, plan_queue_step};
        use cortland_core::{QueuePlacement, RepeatMode};
        let order = [
            None,
            Some(QueuePlacement::Next),
            None,
            Some(QueuePlacement::Last),
        ]
        .into_iter()
        .enumerate()
        .map(|(source_index, placement)| QueuedTrack {
            id: source_index.to_string(),
            placement,
            source_index,
        })
        .collect::<Vec<_>>();
        let plan = |start, loading| {
            plan_queue_step(&order, start, None, RepeatMode::All, loading, |e| {
                e.source_index >= 2
            })
        };
        assert_eq!(plan(0, false), Some(QueueStep::Entry(2)));
        assert_eq!(plan(3, true), None);
        assert_eq!(plan(4, false), Some(QueueStep::Wrap(2)));
        assert_eq!(
            plan_queue_step(&order, 0, None, RepeatMode::All, false, |_| false),
            None
        );
    }

    #[test]
    fn repeat_one_holds_at_eof_and_follows_manual_skip() {
        use super::{QueueStep, plan_queue_step};
        use cortland_core::{QueuePlacement, RepeatMode};

        let order = [None, Some(QueuePlacement::Next), None].map(|placement| QueuedTrack {
            id: String::new(),
            source_index: 0,
            placement,
        });
        assert_eq!(
            plan_queue_step(&order, 1, None, RepeatMode::One, false, |_| true),
            Some(QueueStep::RepeatCurrent)
        );
        assert_eq!(
            plan_queue_step(&order, 1, None, RepeatMode::Off, false, |_| true),
            Some(QueueStep::Entry(1))
        );
        assert_eq!(
            plan_queue_step(&order, 2, None, RepeatMode::One, false, |_| true),
            Some(QueueStep::RepeatCurrent)
        );
        assert_eq!(
            plan_queue_step(&order, 2, None, RepeatMode::Off, false, |_| true),
            Some(QueueStep::Entry(2))
        );
    }

    #[test]
    fn repeat_source_plays_manual_picks_once_and_wraps_to_source_only() {
        use super::{QueueStep, plan_queue_step};
        use cortland_core::{QueuePlacement, RepeatMode};

        let order = [
            Some(QueuePlacement::Next),
            None,
            Some(QueuePlacement::Append),
            None,
            Some(QueuePlacement::AfterSource),
        ]
        .map(|placement| QueuedTrack {
            id: String::new(),
            source_index: 0,
            placement,
        });
        let next = |index, loading| {
            plan_queue_step(&order, index, None, RepeatMode::All, loading, |_| true)
        };
        assert_eq!(next(2, false), Some(QueueStep::Entry(2)));
        assert_eq!(next(3, false), Some(QueueStep::Entry(3)));
        assert_eq!(next(4, true), None);
        assert_eq!(next(4, false), Some(QueueStep::Entry(4)));
        assert_eq!(next(5, false), Some(QueueStep::Wrap(1)));
    }

    #[test]
    fn manual_append_stays_before_the_source_and_play_after_picks() {
        use cortland_core::QueuePlacement::{AfterSource, Append, Last, Next};
        let queue = [
            Some(Next),
            Some(Append),
            None,
            None,
            Some(AfterSource),
            Some(Last),
        ]
        .into_iter()
        .enumerate()
        .map(|(source_index, placement)| QueuedTrack {
            id: source_index.to_string(),
            source_index,
            placement,
        })
        .collect::<Vec<_>>();
        assert_eq!(super::manual_queue_end(&queue), 2);
        assert_eq!(super::manual_queue_end(&queue[2..]), 0);
        assert_eq!(super::collection_tail_start(&queue), 4);
        assert_eq!(super::play_after_insert_at(&queue), 5);
    }

    #[test]
    fn play_after_appends_to_the_collection_tail_before_the_general_queue() {
        use cortland_core::QueuePlacement::{AfterSource, Last, Next};
        let placements = [
            Some(Next),
            None,
            None,
            Some(AfterSource),
            Some(AfterSource),
            Some(Last),
        ];
        let queue = placements
            .into_iter()
            .enumerate()
            .map(|(source_index, placement)| QueuedTrack {
                id: source_index.to_string(),
                source_index,
                placement,
            })
            .collect::<Vec<_>>();
        assert_eq!(super::collection_tail_start(&queue), 3);
        assert_eq!(super::play_after_insert_at(&queue), 5);
        assert_eq!(super::play_after_insert_at(&queue[..3]), 3);
    }

    #[test]
    fn source_change_keeps_next_and_tail_in_their_respective_positions() {
        use cortland_core::QueuePlacement::{AfterSource, Append, Last, Next};
        let entry = |id: &str, source_index, placement| QueuedTrack {
            id: id.into(),
            source_index,
            placement,
        };
        let mut source = vec![
            entry("before", 0, None),
            entry("selected", 1, None),
            entry("after", 2, None),
        ];
        super::merge_manual_picks(
            &mut source,
            1,
            vec![
                entry("newest-next", 99, Some(Next)),
                entry("older-next", 98, Some(Next)),
                entry("tail", 97, Some(Last)),
                entry("append", 95, Some(Append)),
                entry("after-source", 96, Some(AfterSource)),
            ],
        );
        assert_eq!(
            source
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            [
                "before",
                "selected",
                "newest-next",
                "older-next",
                "append",
                "after",
                "after-source",
                "tail"
            ]
        );
    }

    #[test]
    fn shuffle_reuses_ids_and_preserves_fixed_occurrences() {
        for mixed in [false, true] {
            let mut entries = [0, 1, 2, 3, 4, 5].map(|source_index| QueuedTrack {
                id: "duplicate".into(),
                source_index,
                placement: (mixed && source_index == 2)
                    .then_some(cortland_core::QueuePlacement::Next),
            });
            let ids = entries.each_ref().map(|entry| entry.id.as_ptr());
            let pins = mixed.then_some(4).into_iter().collect();
            super::shuffle_upcoming(&mut entries, &pins, true);
            if mixed {
                assert_eq!(entries[2].source_index, 2);
                assert_eq!(entries[4].source_index, 4);
            }
            super::shuffle_upcoming(&mut entries, &pins, false);
            for (i, entry) in entries.iter().enumerate() {
                assert_eq!(entry.source_index, i);
                assert_eq!(entry.id.as_ptr(), ids[i]);
            }
        }
    }

    #[test]
    fn restoring_unshuffled_order_keeps_manual_and_pinned_slots() {
        let mut entries = [6, 3, 100, 2, 4, 1].map(|source_index| QueuedTrack {
            id: source_index.to_string(),
            source_index,
            placement: (source_index == 100).then_some(cortland_core::QueuePlacement::Next),
        });
        super::shuffle_upcoming(&mut entries, &[3, 4].into_iter().collect(), false);
        assert_eq!(
            entries.map(|entry| entry.source_index),
            [1, 3, 100, 2, 4, 6]
        );
    }

    #[test]
    fn dropped_songs_join_the_section_they_touch() {
        use cortland_core::QueuePlacement::{AfterSource, Append, Last, Next};
        let queue = |placements: &[Option<super::QueuePlacement>]| {
            placements
                .iter()
                .enumerate()
                .map(|(source_index, &placement)| QueuedTrack {
                    id: source_index.to_string(),
                    source_index,
                    placement,
                })
                .collect::<Vec<_>>()
        };
        let mixed = queue(&[
            Some(Next),
            None,
            None,
            Some(AfterSource),
            Some(Last),
            Some(Last),
        ]);
        let placements: Vec<_> = (0..=mixed.len())
            .map(|gap| super::gap_placement(&mixed, gap))
            .collect();
        assert_eq!(
            placements,
            [Append, Append, Next, AfterSource, AfterSource, Last, Last]
        );
        assert_eq!(super::gap_placement(&queue(&[None, None]), 2), AfterSource);
        assert_eq!(super::gap_placement(&[], 0), Next);

        let order = |queue: Vec<QueuedTrack>| {
            queue
                .into_iter()
                .map(|entry| (entry.source_index, entry.placement))
                .collect::<Vec<_>>()
        };
        let moved = super::move_upcoming_block(&mixed, &[5, 1], Some(3)).unwrap();
        assert_eq!(
            order(moved),
            [
                (0, Some(Next)),
                (2, None),
                (1, None),
                (5, Some(AfterSource)),
                (3, Some(AfterSource)),
                (4, Some(Last)),
            ]
        );
        assert!(super::move_upcoming_block(&mixed, &[1, 2], Some(3)).is_none());
        assert!(super::move_upcoming_block(&mixed, &[1], Some(99)).is_none());
        assert_eq!(
            order(super::move_upcoming_block(&mixed, &[0], None).unwrap()).last(),
            Some(&(0, Some(Last)))
        );
    }

    #[test]
    fn moves_the_selected_occurrence_and_preserves_the_played_prefix() {
        let mut queue = [0, 1, 2, 3].map(|source_index| QueuedTrack {
            id: "duplicate song".into(),
            source_index,
            placement: None,
        });
        assert!(move_upcoming_occurrence(&mut queue[1..], 3, 1));
        assert_eq!(queue.clone().map(|entry| entry.source_index), [0, 3, 1, 2]);
        assert!(move_upcoming_occurrence(&mut queue[1..], 3, 2));
        assert!(!move_upcoming_occurrence(&mut queue[1..], 0, 2));
        assert_eq!(queue.map(|entry| entry.source_index), [0, 1, 2, 3]);
    }
}
