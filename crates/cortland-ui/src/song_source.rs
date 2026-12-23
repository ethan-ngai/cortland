use super::*;
use cortland_core::PlaybackList;

#[derive(Clone, PartialEq, Eq)]
pub(super) enum QueueSource {
    Collection(PlaybackCollection),
    List(PlaybackList),
}

impl CortlandApp {
    pub(super) fn queue_collection(&self) -> Option<&PlaybackCollection> {
        match &self.queue_source {
            Some(QueueSource::Collection(collection)) => Some(collection),
            _ => None,
        }
    }

    pub(super) fn queue_list(&self) -> Option<&PlaybackList> {
        match &self.queue_source {
            Some(QueueSource::List(list)) => Some(list),
            _ => None,
        }
    }
}

/// Carry the row's actual origin through both activation and the item menu.
/// Search results have no list to play through, and isolated recommendations have
/// no origin at all.
#[derive(Clone)]
pub(crate) enum SongOrigin {
    Artist(String, usize),
    Library,
    Shelf(Rc<SongList>, usize),
    Search,
}

pub(crate) struct SongList {
    pub source: PlaybackList,
    pub queue: Vec<QueuedTrack>,
}

fn artist_queue(songs: &[ArtistTopSong], playable: impl Fn(&str) -> bool) -> Vec<QueuedTrack> {
    songs
        .iter()
        .enumerate()
        .filter(|(_, song)| playable(song.playback_id()))
        .map(|(source_index, song)| QueuedTrack {
            id: song.playback_id().to_owned(),
            source_index,
            placement: None,
        })
        .collect()
}

impl CortlandApp {
    pub(crate) fn play_song_origin(
        &mut self,
        origin: &SongOrigin,
        id: &str,
        toggle: bool,
        cx: &mut Context<Self>,
    ) {
        let single = self.app_settings().playback_behavior.track_click_behavior
            == TrackClickBehavior::PlaySongOnly;
        let (source, index) = match origin {
            SongOrigin::Artist(artist, index) => {
                let Some(row) = self
                    .library
                    .artist(artist)
                    .and_then(|a| a.top_songs.get(*index))
                    .filter(|s| s.playback_id() == id)
                else {
                    return;
                };
                if self.library_track(id).is_none()
                    && let Some(track) = self.artist_song_metadata(artist, row)
                {
                    self.queued_track_details.insert(id.to_owned(), track);
                }
                (format!("artist:{artist}"), Some(*index))
            }
            SongOrigin::Library => (self.library_song_source().id, None),
            SongOrigin::Shelf(list, index) => (list.source.id.clone(), Some(*index)),
            SongOrigin::Search => (String::new(), None),
        };
        if single || matches!(origin, SongOrigin::Search) {
            if toggle {
                self.play_or_toggle_track(id, cx);
            } else {
                self.play_track_by_id(id, cx);
            }
            return;
        }
        if toggle
            && self.queue_list().is_some_and(|list| list.id == source)
            && self.current_source_row().is_some_and(|row| {
                row.id == id && index.is_none_or(|index| index == row.source_index)
            })
        {
            self.toggle_transport(cx);
            return;
        }
        match origin {
            SongOrigin::Artist(artist, index) => self.start_artist_songs(artist, Some(*index), cx),
            SongOrigin::Library => {
                self.start_library_songs(self.playback.shuffle, Some(id.to_owned()), cx)
            }
            SongOrigin::Shelf(list, index) => {
                self.play_list(list.queue.clone(), list.source.clone(), Some(*index), cx)
            }
            SongOrigin::Search => {}
        }
    }

    pub(super) fn play_list(
        &mut self,
        queue: Vec<QueuedTrack>,
        source: PlaybackList,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        self.play_queue(queue, Some(QueueSource::List(source)), current, cx);
    }

    pub fn play_artist_top_songs(&mut self, cx: &mut Context<Self>) {
        if self.artist_songs_complete() {
            self.start_artist_songs(&self.active_artist_id.clone(), None, cx);
        }
    }

    fn start_artist_songs(&mut self, id: &str, current: Option<usize>, cx: &mut Context<Self>) {
        let Some(artist) = self.library.artist(id) else {
            return;
        };
        let source = PlaybackList {
            id: format!("artist:{id}"),
            title: format!("{} · Top Songs", artist.name),
        };
        let missing: Vec<_> = artist
            .top_songs
            .iter()
            .filter(|song| self.library_track(song.playback_id()).is_none())
            .filter_map(|song| self.artist_song_metadata(id, song))
            .collect();
        for track in missing {
            self.queued_track_details.insert(track.id.clone(), track);
        }
        let loaded = artist.top_songs.len();
        let queue = artist_queue(&artist.top_songs, |id| {
            self.library_track(id)
                .is_some_and(|track| self.can_play_song(track))
        });
        let generation = self.queue_generation;
        self.play_list(queue, source, current, cx);
        if generation != self.queue_generation && self.artist_songs_loading(id) {
            self.playlist_queue_loaded = loaded;
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
        }
    }

    pub(super) fn finish_artist_songs(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(progress) = self.playlist_queue_progress else {
            return;
        };
        if self
            .queue_list()
            .and_then(|list| list.id.strip_prefix("artist:"))
            != Some(id)
        {
            return;
        }
        self.playlist_queue_progress = None;
        if let Some(artist) = self.library.artist(id) {
            let mut tail = artist_queue(&artist.top_songs, |id| {
                self.library_track(id)
                    .is_some_and(|track| self.can_play_song(track))
            });
            tail.retain(|row| row.source_index >= self.playlist_queue_loaded);
            let insert =
                queue::collection_tail_start(&self.playback_order).max(self.upcoming_queue_start());
            let start = self.upcoming_queue_start();
            let queue = Arc::make_mut(&mut self.playback_order);
            queue.splice(insert..insert, tail);
            if self.playback.shuffle {
                shuffle_upcoming(&mut queue[start..], &self.queue_pins, true);
            }
        }
        self.source_page_applied(progress, cx);
    }
}

#[cfg(test)]
mod tests {
    use super::{RepeatMode, artist_queue, queue, reorder_playback, sample_library};
    use queue::{QueueStep, plan_queue_step};

    #[test]
    fn top_songs_keep_the_selected_occurrence_and_wrap_to_the_first_playable_row() {
        let library = sample_library();
        let mut songs = library
            .artists()
            .iter()
            .find(|a| !a.top_songs.is_empty())
            .unwrap()
            .top_songs
            .clone();
        songs.truncate(4);
        songs[1].track_id = Some("recording".into());
        songs[3].track_id = Some("recording".into());
        let mut queue = artist_queue(&songs, |id| id != songs[0].playback_id());
        assert_eq!(queue.len(), 3);
        assert_eq!(queue[0].id, "recording");
        assert_eq!(queue[1].id, songs[2].playback_id());
        let selected = reorder_playback(&mut queue, false, Some(3)).unwrap();
        assert_eq!(selected, 2);
        assert_eq!(
            plan_queue_step(&queue, selected + 1, None, RepeatMode::All, true, |_| true),
            None
        );
        assert_eq!(
            plan_queue_step(&queue, selected + 1, None, RepeatMode::All, false, |_| true),
            Some(QueueStep::Wrap(0))
        );
        assert_eq!(reorder_playback(&mut queue, true, Some(3)), Some(0));
        assert_eq!(queue[0].source_index, 3);
    }
}
