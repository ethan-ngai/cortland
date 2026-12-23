//! Small updates against a full session snapshot. The snapshot stays readable
//! on its own, and an update applies only to the revision it was built from.
use cortland_core::{PlaybackSession, QueuedTrack, Track, model::HistoryEntry};
use cortland_ui::SavedPage;
use serde::{Deserialize, Serialize};
use std::{ops::Range, sync::Arc};
use uuid::Uuid;

#[derive(Deserialize, Serialize)]
pub(super) struct Changes {
    pub(super) base: Uuid,
    pub(super) revision: Uuid,
    pub(super) page: SavedPage,
    pub(super) playback: Option<PlaybackChanges>,
}

#[derive(Deserialize, Serialize)]
pub(super) struct PlaybackChanges {
    /// Holds everything except the three lists below.
    pub(super) state: PlaybackSession,
    pub(super) queue: Vec<Edit<QueuedTrack>>,
    pub(super) history: Vec<Edit<HistoryEntry>>,
    pub(super) tracks: Vec<Track>,
}

/// Replaces a run of items. Later edits refer to the list after earlier ones.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub(super) struct Edit<T> {
    remove: Range<usize>,
    pub(super) insert: Vec<T>,
}

/// Rejects edits outside the list instead of restoring part of it.
pub(super) fn apply<T: Clone>(edits: &[Edit<T>], list: &mut Vec<T>) -> Option<()> {
    for Edit { remove, insert } in edits {
        list.get(remove.clone())?;
        list.splice(remove.clone(), insert.iter().cloned());
    }
    Some(())
}

pub(super) fn queue_edit<T: Clone + Eq>(old: &Arc<Vec<T>>, new: &Arc<Vec<T>>) -> Option<Edit<T>> {
    let (remove, insert) = changed_rows(old, new);
    (!remove.is_empty() || !insert.is_empty()).then(|| Edit {
        remove,
        insert: new[insert].to_vec(),
    })
}

/// History drops its oldest entries and appends new ones.
pub(super) fn history_edits<T: Clone + Eq>(old: &Arc<Vec<T>>, new: &Arc<Vec<T>>) -> Vec<Edit<T>> {
    if Arc::ptr_eq(old, new) {
        return Vec::new();
    }
    let dropped = (0..old.len())
        .find(|&start| new.starts_with(&old[start..]))
        .unwrap_or(old.len());
    let kept = old.len() - dropped;
    [
        Edit {
            remove: 0..dropped,
            insert: Vec::new(),
        },
        Edit {
            remove: kept..kept,
            insert: new[kept..].to_vec(),
        },
    ]
    .into_iter()
    .filter(|edit| !edit.remove.is_empty() || !edit.insert.is_empty())
    .collect()
}

/// The run of rows that differs, as a range in each list.
pub(super) fn changed_rows<T: Eq>(
    old: &Arc<Vec<T>>,
    new: &Arc<Vec<T>>,
) -> (Range<usize>, Range<usize>) {
    if Arc::ptr_eq(old, new) {
        return (old.len()..old.len(), new.len()..new.len());
    }
    let matching =
        |pairs: &mut dyn Iterator<Item = (&T, &T)>| pairs.take_while(|(a, b)| a == b).count();
    let start = matching(&mut old.iter().zip(new.iter()));
    let end = matching(&mut old[start..].iter().rev().zip(new[start..].iter().rev()));
    (start..old.len() - end, start..new.len() - end)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edits_rebuild_queue_and_history_changes() {
        let lists: [&[u8]; 9] = [
            &[],
            &[1, 2, 3, 4],
            &[1, 2, 9, 3, 4],
            &[1, 4],
            &[2, 3, 4, 5],
            &[3, 4],
            &[4, 3, 2, 1],
            &[1, 1, 1],
            &[1, 1, 1, 1, 1],
        ];
        // Chain every transition to cover edits that follow other edits.
        let (mut queue, mut history) = (Vec::new(), Vec::new());
        let mut old = Arc::new(Vec::new());
        for first in lists {
            for second in lists {
                for next in [first, second] {
                    let new = Arc::new(next.to_vec());
                    queue.extend(queue_edit(&old, &new));
                    history.extend(history_edits(&old, &new));
                    for edits in [&queue, &history] {
                        let mut rebuilt = Vec::new();
                        apply(edits, &mut rebuilt).unwrap();
                        assert_eq!(rebuilt, *new);
                    }
                    old = new;
                }
            }
        }
        let old = Arc::new((0..200).collect::<Vec<u32>>());
        let new = Arc::new((3..203).collect::<Vec<u32>>());
        let edits = history_edits(&old, &new);
        assert_eq!(edits[0].remove, 0..3);
        assert_eq!(edits[1].insert, [200, 201, 202]);
        assert!(queue_edit(&old, &Arc::new(old.to_vec())).is_none());
        assert!(history_edits(&old, &Arc::new(old.to_vec())).is_empty());
    }

    #[test]
    fn an_edit_outside_its_list_is_rejected() {
        let edit = Edit {
            remove: 3..3,
            insert: vec![4],
        };
        assert!(apply(&[edit], &mut vec![1, 2]).is_none());
    }
}
