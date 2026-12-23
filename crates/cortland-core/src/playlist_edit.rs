//! In-place playlist edits. Lists show only songs, while a library playlist can
//! also hold videos and entries without playable media. An edit names the rows
//! the listener saw, and every hidden entry keeps its place.
use crate::{CatalogProvider, CoreError, CoreResult, LibraryUpdate, PlaylistEntry, SearchResultId};

/// Both sides of a saved edit. Swapping them describes its undo.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistRevision {
    pub before: Vec<PlaylistEntry>,
    pub after: Vec<PlaylistEntry>,
}

impl PlaylistRevision {
    pub fn inverse(self) -> Self {
        Self {
            before: self.after,
            after: self.before,
        }
    }
}

pub struct IncomingTrack {
    pub item: SearchResultId,
    pub isrc: Option<String>,
}

/// The gap above row `before` in a list of visible song IDs.
pub struct PlaylistGap {
    pub visible: Vec<String>,
    pub before: usize,
}

pub enum TrackEdit {
    /// Keep the listed visible rows, in this order.
    Arrange {
        visible: Vec<String>,
        order: Vec<usize>,
    },
    Insert {
        tracks: Vec<IncomingTrack>,
        /// Appends when absent.
        gap: Option<PlaylistGap>,
        /// The playlist for which the listener accepted duplicates.
        accepted: Option<Vec<PlaylistEntry>>,
    },
    Restore(PlaylistRevision),
}

pub enum TrackEditOutcome {
    /// The revision is absent when a saved edit could not be read back.
    Saved(Option<PlaylistRevision>),
    Duplicates {
        count: usize,
        playlist: Vec<PlaylistEntry>,
        /// The unsaved edit, ready to submit if the listener accepts.
        accepted: TrackEdit,
    },
}

impl TrackEdit {
    pub fn submit(
        self,
        provider: &dyn CatalogProvider,
        playlist: &str,
    ) -> CoreResult<TrackEditOutcome> {
        let revision = match self {
            Self::Arrange { visible, order } => {
                let before = provider.editable_entries(playlist)?;
                let after = arrange(&before, &visible, &order)?;
                PlaylistRevision { before, after }
            }
            Self::Restore(revision) => revision.inverse(),
            Self::Insert {
                tracks,
                gap,
                accepted,
            } => return insert(provider, playlist, tracks, gap, accepted),
        };
        replace(provider, playlist, revision.clone())?;
        Ok(TrackEditOutcome::Saved(Some(revision)))
    }
}

fn replace(
    provider: &dyn CatalogProvider,
    playlist: &str,
    PlaylistRevision { before, after }: PlaylistRevision,
) -> CoreResult<()> {
    if PlaylistEntry::same_order(&before, &after) {
        return Ok(());
    }
    provider.update_library(LibraryUpdate::ReplaceTracks {
        playlist: playlist.to_owned(),
        expected: before,
        entries: after,
    })
}

fn insert(
    provider: &dyn CatalogProvider,
    playlist: &str,
    tracks: Vec<IncomingTrack>,
    gap: Option<PlaylistGap>,
    accepted: Option<Vec<PlaylistEntry>>,
) -> CoreResult<TrackEditOutcome> {
    let before = provider.editable_entries(playlist)?;
    let slot = gap
        .as_ref()
        .map(|gap| gap_slot(&before, gap))
        .transpose()?
        .unwrap_or(before.len());
    let accepted = accepted.is_some_and(|seen| PlaylistEntry::same_order(&seen, &before));
    let count = PlaylistEntry::duplicate_count(
        &before,
        tracks
            .iter()
            .map(|track| (&track.item, track.isrc.as_deref())),
    );
    if count > 0 && !accepted {
        return Ok(TrackEditOutcome::Duplicates {
            count,
            accepted: TrackEdit::Insert {
                tracks,
                gap,
                accepted: Some(before.clone()),
            },
            playlist: before,
        });
    }
    // Apple assigns library IDs on append, so a positioned insert has to append
    // and then move the new entries.
    provider.update_library(LibraryUpdate::AppendTracks {
        snapshot: Some(before.clone()),
        playlist: playlist.to_owned(),
        tracks: tracks.into_iter().map(|track| track.item).collect(),
    })?;
    let appended = match provider.editable_entries(playlist) {
        Ok(entries) => entries,
        Err(_) if slot == before.len() => return Ok(TrackEditOutcome::Saved(None)),
        Err(error) => return Err(error),
    };
    if appended.len() < before.len()
        || !PlaylistEntry::same_order(&before, &appended[..before.len()])
    {
        return Err(CoreError::PlaylistChanged);
    }
    let mut after = appended.clone();
    after[slot..].rotate_right(appended.len() - before.len());
    let placed = PlaylistRevision {
        before: appended,
        after,
    };
    replace(provider, playlist, placed.clone())?;
    Ok(TrackEditOutcome::Saved(Some(PlaylistRevision {
        before,
        after: placed.after,
    })))
}

/// Entry positions of the visible songs, once they match what the listener saw.
fn song_slots(entries: &[PlaylistEntry], visible: &[String]) -> CoreResult<Vec<usize>> {
    let (slots, ids): (Vec<_>, Vec<_>) = entries
        .iter()
        .enumerate()
        .filter_map(|(slot, entry)| Some((slot, entry.track_id()?)))
        .unzip();
    if ids.iter().eq(visible) {
        Ok(slots)
    } else {
        Err(CoreError::PlaylistChanged)
    }
}

fn gap_slot(entries: &[PlaylistEntry], gap: &PlaylistGap) -> CoreResult<usize> {
    let slots = song_slots(entries, &gap.visible)?;
    Ok(slots.get(gap.before).copied().unwrap_or(entries.len()))
}

fn arrange(
    entries: &[PlaylistEntry],
    visible: &[String],
    order: &[usize],
) -> CoreResult<Vec<PlaylistEntry>> {
    let slots = song_slots(entries, visible)?;
    let mut kept = vec![false; slots.len()];
    for &row in order {
        // A repeated or unknown row would silently duplicate or lose a song.
        match kept.get_mut(row) {
            Some(kept) if !*kept => *kept = true,
            _ => return Err(CoreError::PlaylistChanged),
        }
    }
    let mut next = order.iter().map(|&row| &entries[slots[row]]);
    let mut row = 0;
    Ok(entries
        .iter()
        .enumerate()
        .filter_map(|(slot, entry)| {
            if slots.get(row) != Some(&slot) {
                return Some(entry.clone());
            }
            row += 1;
            kept[row - 1].then(|| next.next().unwrap().clone())
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct Playlist(Mutex<Vec<PlaylistEntry>>);

    impl CatalogProvider for Playlist {
        fn fetch_collection(&self, _: &str) -> CoreResult<crate::Collection> {
            unreachable!()
        }

        fn editable_entries(&self, _: &str) -> CoreResult<Vec<PlaylistEntry>> {
            Ok(self.0.lock().unwrap().clone())
        }

        fn update_library(&self, update: LibraryUpdate) -> CoreResult<()> {
            let mut current = self.0.lock().unwrap();
            match update {
                LibraryUpdate::AppendTracks {
                    snapshot, tracks, ..
                } => {
                    assert!(PlaylistEntry::same_order(&snapshot.unwrap(), &current));
                    current.extend(tracks.iter().map(|item| match item {
                        SearchResultId::Song(id) => entry("library-songs", id),
                        SearchResultId::MusicVideo(id) => entry("library-music-videos", id),
                        _ => unreachable!(),
                    }));
                }
                LibraryUpdate::ReplaceTracks {
                    expected, entries, ..
                } => {
                    if !PlaylistEntry::same_order(&expected, &current) {
                        return Err(CoreError::PlaylistChanged);
                    }
                    *current = entries;
                }
                _ => unreachable!(),
            }
            Ok(())
        }
    }

    fn entry(kind: &str, id: &str) -> PlaylistEntry {
        PlaylistEntry {
            kind: kind.into(),
            id: format!("i.{id}"),
            catalog_id: Some(id.into()),
            title: String::new(),
            artist: String::new(),
            isrc: None,
        }
    }

    fn playlist() -> Playlist {
        Playlist(Mutex::new(vec![
            entry("library-songs", "1"),
            entry("library-music-videos", "v"),
            entry("library-songs", "2"),
            entry("library-songs", "1"),
        ]))
    }

    fn visible() -> Vec<String> {
        ["1", "2", "1"].map(str::to_owned).into()
    }

    fn ids(playlist: &Playlist) -> Vec<String> {
        let entries = playlist.0.lock().unwrap();
        entries
            .iter()
            .map(|entry| entry.catalog_id.clone().unwrap())
            .collect()
    }

    fn saved(outcome: TrackEditOutcome) -> PlaylistRevision {
        match outcome {
            TrackEditOutcome::Saved(revision) => revision.unwrap(),
            TrackEditOutcome::Duplicates { .. } => panic!("unexpected duplicates"),
        }
    }

    #[test]
    fn arranging_keeps_hidden_slots_and_undo_restores_removed_occurrences() {
        for (order, expected) in [
            (vec![2, 0, 1], vec!["1", "v", "1", "2"]),
            (vec![1, 2, 0], vec!["2", "v", "1", "1"]),
            (vec![0, 1], vec!["1", "v", "2"]),
            (vec![], vec!["v"]),
        ] {
            let playlist = playlist();
            let edit = TrackEdit::Arrange {
                visible: visible(),
                order,
            };
            let revision = saved(edit.submit(&playlist, "p").unwrap());
            assert_eq!(ids(&playlist), expected);
            let redo = saved(TrackEdit::Restore(revision).submit(&playlist, "p").unwrap());
            assert_eq!(ids(&playlist), ["1", "v", "2", "1"]);
            saved(TrackEdit::Restore(redo).submit(&playlist, "p").unwrap());
            assert_eq!(ids(&playlist), expected);
        }
    }

    #[test]
    fn stale_or_malformed_arrangements_write_nothing() {
        for (visible, order) in [
            (vec!["2".into(), "1".into(), "1".into()], vec![0, 1, 2]),
            (visible(), vec![0, 0, 1]),
            (visible(), vec![3]),
        ] {
            let playlist = playlist();
            assert!(matches!(
                TrackEdit::Arrange { visible, order }.submit(&playlist, "p"),
                Err(CoreError::PlaylistChanged)
            ));
            assert_eq!(ids(&playlist), ["1", "v", "2", "1"]);
        }
    }

    #[test]
    fn inserts_land_in_the_gap_after_duplicates_are_accepted() {
        let playlist = playlist();
        let song = |id: &str| IncomingTrack {
            item: SearchResultId::Song(id.into()),
            isrc: None,
        };
        let insert = |tracks| TrackEdit::Insert {
            tracks,
            gap: Some(PlaylistGap {
                visible: visible(),
                before: 1,
            }),
            accepted: None,
        };
        let TrackEditOutcome::Duplicates {
            count, accepted, ..
        } = insert(vec![song("2"), song("3")])
            .submit(&playlist, "p")
            .unwrap()
        else {
            panic!("duplicates need confirmation");
        };
        assert_eq!(count, 1);
        assert_eq!(ids(&playlist).len(), 4);
        let revision = saved(accepted.submit(&playlist, "p").unwrap());
        assert_eq!(ids(&playlist), ["1", "v", "2", "3", "2", "1"]);
        saved(TrackEdit::Restore(revision).submit(&playlist, "p").unwrap());
        assert_eq!(ids(&playlist), ["1", "v", "2", "1"]);
    }
}
