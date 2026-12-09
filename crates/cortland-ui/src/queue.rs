use super::*;

#[derive(Default)]
pub(super) enum Autoplay {
    #[default]
    Ready,
    Loading(Rc<()>),
    Exhausted,
    Unavailable,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum QueueEnding {
    Stop,
    Song,
    Album,
    Playlist,
    Queue,
    Autoplay,
    FindingSongs,
    NoRelatedSongs,
    AutoplayUnavailable,
}

impl QueueEnding {
    pub(crate) const ALL: [Self; 9] = [
        Self::Stop,
        Self::Song,
        Self::Album,
        Self::Playlist,
        Self::Queue,
        Self::Autoplay,
        Self::FindingSongs,
        Self::NoRelatedSongs,
        Self::AutoplayUnavailable,
    ];

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Stop => "Playback ends here",
            Self::Song => "Repeats song",
            Self::Album => "Repeats album",
            Self::Playlist => "Repeats playlist",
            Self::Queue => "Repeats queue",
            Self::Autoplay => "Autoplays related songs",
            Self::FindingSongs => "Finding related songs",
            Self::NoRelatedSongs => "No related songs found",
            Self::AutoplayUnavailable => "Autoplay unavailable",
        }
    }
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
            self.enqueue_item_tracks(vec![track], placement, cx);
        }
    }

    pub(crate) fn contextual_queue_placement(&self) -> QueuePlacement {
        if self
            .queue_index()
            .is_some_and(|index| index + 1 < self.playback_order.len())
            || self.playlist_queue_progress.is_some()
        {
            QueuePlacement::Next
        } else {
            QueuePlacement::Last
        }
    }

    pub(super) fn enqueue_item_tracks(
        &mut self,
        tracks: Vec<Track>,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        if tracks.is_empty() {
            return;
        }
        for track in &tracks {
            if self.library_track(&track.id).is_none() {
                self.queued_track_details
                    .insert(track.id.clone(), track.clone());
            }
        }
        let Some(current) = self.queue_index() else {
            self.play_queue(collect_queue(&tracks), None, None, cx);
            return;
        };
        let insert_at = match placement {
            QueuePlacement::Next => current + 1,
            QueuePlacement::Last => self.playback_order.len(),
        };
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
            tracks
                .into_iter()
                .enumerate()
                .map(|(index, track)| QueuedTrack {
                    id: track.id,
                    source_index: first_id - index,
                    placement: Some(placement),
                }),
        );
        if self.playback.finished {
            self.step_queue(true, false, cx);
        }
        cx.notify();
    }

    pub(crate) fn queue_ending(&self) -> QueueEnding {
        if self.playback.current_track_id.is_none() {
            return QueueEnding::Stop;
        }
        match self.playback.repeat {
            RepeatMode::One => QueueEnding::Song,
            RepeatMode::All
                if self.playback_order.len() == 1 && self.playlist_queue_progress.is_none() =>
            {
                QueueEnding::Song
            }
            RepeatMode::All
                if self
                    .playback_order
                    .iter()
                    .any(|entry| entry.placement.is_some()) =>
            {
                QueueEnding::Queue
            }
            RepeatMode::All => match self.queue_collection.as_ref().map(|source| source.kind) {
                Some(CollectionKind::Album) => QueueEnding::Album,
                Some(CollectionKind::Playlist) => QueueEnding::Playlist,
                _ => QueueEnding::Queue,
            },
            RepeatMode::Off if self.autoplay_enabled() => match self.autoplay {
                Autoplay::Ready => QueueEnding::Autoplay,
                Autoplay::Loading(_) => QueueEnding::FindingSongs,
                Autoplay::Exhausted => QueueEnding::NoRelatedSongs,
                Autoplay::Unavailable => QueueEnding::AutoplayUnavailable,
            },
            RepeatMode::Off => QueueEnding::Stop,
        }
    }

    pub(crate) fn queue_waiting_on_playlist(&self) -> bool {
        self.playlist_queue_progress == Some(PlaylistQueueProgress::Waiting)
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
        if generation != self.queue_generation {
            return;
        }
        let start = self.upcoming_queue_start();
        if move_upcoming_occurrence(
            &mut Arc::make_mut(&mut self.playback_order)[start..],
            from,
            to,
        ) {
            cx.notify();
        }
    }

    pub(crate) fn has_upcoming_tracks(&self) -> bool {
        self.upcoming_queue_start() < self.playback_order.len()
    }

    pub(crate) fn move_upcoming_track_to_edge(
        &mut self,
        generation: u64,
        from: usize,
        placement: QueuePlacement,
        cx: &mut Context<Self>,
    ) {
        let upcoming = &self.playback_order[self.upcoming_queue_start()..];
        let target = match placement {
            QueuePlacement::Next => upcoming.first(),
            QueuePlacement::Last => upcoming.last(),
        };
        if let Some(target) = target {
            self.move_upcoming_track(generation, from, target.source_index, cx);
        }
    }

    pub(super) fn advance_after_track(&mut self, cx: &mut Context<Self>) {
        if self.stations.broadcast_track().is_some() {
            return;
        }
        if self.stations.has_queue() {
            if !self.step_queue(true, false, cx)
                && let Some(index) = self.queue_index()
            {
                self.refill_station_queue(index, true, cx);
            }
        } else if self.playback.repeat == RepeatMode::One {
            if let Some(index) = self.queue_index() {
                self.start_queued_track(index, cx);
            }
        } else if !self.step_queue(true, self.playback.repeat == RepeatMode::All, cx) {
            if self.playlist_queue_progress.is_some() {
                self.playlist_queue_progress = Some(PlaylistQueueProgress::Waiting);
            } else if self.playback.repeat == RepeatMode::Off {
                self.continue_with_autoplay(cx);
            }
        }
    }

    fn autoplay_enabled(&self) -> bool {
        self.app_settings().playback_behavior.autoplay_similar
            && (self.live.is_none() || self.live_player.is_some())
            && self
                .current_track()
                .is_some_and(|track| !track.artist.trim().is_empty())
    }

    fn continue_with_autoplay(&mut self, cx: &mut Context<Self>) {
        if !self.autoplay_enabled() || !matches!(self.autoplay, Autoplay::Ready) {
            return;
        }
        let Some(seed) = self.current_track().cloned() else {
            return;
        };
        if self.live.is_none() {
            let tracks = self
                .library
                .collections()
                .iter()
                .flat_map(|collection| &collection.tracks);
            if let Some(track) = self.autoplay_candidate(&seed, tracks).cloned() {
                self.enqueue_item_tracks(vec![track], QueuePlacement::Last, cx);
            } else {
                self.autoplay = Autoplay::Exhausted;
            }
            return;
        }

        let token = Rc::new(());
        self.autoplay = Autoplay::Loading(token.clone());
        let query = seed.artist.clone();
        self.catalog_request(
            cx,
            move |provider| provider.search(&query),
            move |app, result, cx| {
                if !matches!(&app.autoplay, Autoplay::Loading(active) if Rc::ptr_eq(active, &token))
                {
                    return;
                }
                app.autoplay = Autoplay::Ready;
                if !app.autoplay_enabled()
                    || app.playback.repeat != RepeatMode::Off
                    || !app.playback.finished
                    || app.playback_pending()
                {
                    return;
                }
                let Ok(results) = result else {
                    app.autoplay = Autoplay::Unavailable;
                    return;
                };
                let track = app.autoplay_candidate(&seed, &results.tracks).cloned();
                if let Some(track) = track {
                    app.enqueue_item_tracks(vec![track], QueuePlacement::Last, cx);
                } else {
                    app.autoplay = Autoplay::Exhausted;
                }
            },
        );
    }

    fn autoplay_candidate<'a>(
        &self,
        seed: &Track,
        tracks: impl IntoIterator<Item = &'a Track>,
    ) -> Option<&'a Track> {
        tracks.into_iter().find(|track| {
            let same_artist = match (&seed.artist_id, &track.artist_id) {
                (Some(seed), Some(candidate)) => seed == candidate,
                _ => seed.artist.eq_ignore_ascii_case(&track.artist),
            };
            same_artist
                && !seed.same_recording(track)
                && !self.playback_order.iter().any(|entry| entry.id == track.id)
        })
    }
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
