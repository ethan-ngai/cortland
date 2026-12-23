//! Order edits address occurrences in one library snapshot. Catalog IDs alone
//! cannot distinguish duplicates or preserve entries without playable media.
use crate::{CoreError, CoreResult, SearchResultId};
use std::collections::HashSet;

#[derive(Clone, Debug, PartialEq, Eq, serde::Serialize)]
pub struct PlaylistEntry {
    pub kind: String,
    pub id: String,
    pub catalog_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub isrc: Option<String>,
}

impl From<&crate::Track> for PlaylistEntry {
    fn from(track: &crate::Track) -> Self {
        Self {
            kind: "songs".into(),
            id: track.id.clone(),
            catalog_id: Some(track.id.clone()),
            title: track.title.clone(),
            artist: track.artist.clone(),
            isrc: track.isrc.clone(),
        }
    }
}

impl PlaylistEntry {
    pub fn is_video(&self) -> bool {
        matches!(self.kind.as_str(), "music-videos" | "library-music-videos")
    }

    pub fn movable(&self) -> bool {
        self.catalog_id.as_ref().is_some_and(|id| !id.is_empty())
            && (self.is_video() || matches!(self.kind.as_str(), "songs" | "library-songs"))
    }

    /// The song ID a track list shows for this entry. Videos have no row.
    pub fn track_id(&self) -> Option<&str> {
        let catalog = self.catalog_id.as_deref().filter(|id| !id.is_empty());
        match self.kind.as_str() {
            "songs" => Some(&self.id),
            "library-songs" => Some(catalog.unwrap_or(&self.id)),
            _ => None,
        }
    }

    /// Reject a full replacement if another client changed the playlist, or if
    /// the write would drop an entry Apple described incompletely.
    pub fn validate_snapshot(expected: &[Self], current: &[Self]) -> CoreResult<()> {
        if !Self::same_order(expected, current) {
            return Err(CoreError::PlaylistChanged);
        }
        if current
            .iter()
            .any(|entry| entry.kind.is_empty() || entry.id.is_empty())
        {
            return Err(CoreError::Unavailable("Complete playlist metadata"));
        }
        Ok(())
    }

    pub fn same_order(left: &[Self], right: &[Self]) -> bool {
        left.len() == right.len()
            && left
                .iter()
                .zip(right)
                .all(|(a, b)| a.kind == b.kind && a.id == b.id && a.catalog_id == b.catalog_id)
    }

    pub fn duplicate_count<'a>(
        existing: &'a [Self],
        incoming: impl IntoIterator<Item = (&'a SearchResultId, Option<&'a str>)>,
    ) -> usize {
        let mut ids = HashSet::new();
        let mut recordings = HashSet::new();
        for item in existing {
            let video = item.is_video();
            ids.insert((video, item.id.as_str()));
            if let Some(id) = &item.catalog_id {
                ids.insert((video, id.as_str()));
            }
            if !video && let Some(code) = item.isrc.as_deref().filter(|c| !c.is_empty()) {
                recordings.insert(code);
            }
        }
        let mut count = 0;
        for (item, code) in incoming {
            let (video, id) = match item {
                SearchResultId::Song(id) => (false, id),
                SearchResultId::MusicVideo(id) => (true, id),
                _ => continue,
            };
            let repeated_id = !ids.insert((video, id.as_str()));
            let repeated_recording =
                !video && code.is_some_and(|code| !code.is_empty() && !recordings.insert(code));
            count += usize::from(repeated_id || repeated_recording);
        }
        count
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlaylistChange {
    Up,
    Down,
    Remove,
}

#[derive(Clone, Default)]
struct Sequence {
    slots: Vec<Option<usize>>,
    selected: HashSet<usize>,
}

pub struct PlaylistDraft {
    entries: Vec<PlaylistEntry>,
    sequence: Sequence,
    undo: Vec<Sequence>,
}

impl PlaylistDraft {
    pub fn new(entries: Vec<PlaylistEntry>) -> Self {
        Self {
            sequence: Sequence {
                slots: (0..entries.len()).map(Some).collect(),
                ..Sequence::default()
            },
            entries,
            undo: Vec::new(),
        }
    }

    pub fn original(&self) -> &[PlaylistEntry] {
        &self.entries
    }

    pub fn rows(&self) -> impl Iterator<Item = (usize, &PlaylistEntry)> {
        self.sequence
            .slots
            .iter()
            .flatten()
            .map(|&index| (index, &self.entries[index]))
    }

    pub fn selected(&self, index: usize) -> bool {
        self.sequence.selected.contains(&index)
    }
    pub fn selection_count(&self) -> usize {
        self.sequence.selected.len()
    }
    pub fn toggle(&mut self, index: usize) {
        if self.entries.get(index).is_some_and(PlaylistEntry::movable)
            && self.sequence.slots.contains(&Some(index))
            && !self.sequence.selected.remove(&index)
        {
            self.sequence.selected.insert(index);
        }
    }

    pub fn changed(&self) -> bool {
        self.sequence
            .slots
            .iter()
            .enumerate()
            .any(|(index, &value)| value != Some(index))
    }
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }
    pub fn undo(&mut self) {
        if let Some(previous) = self.undo.pop() {
            self.sequence = previous;
        }
    }

    pub fn apply(&mut self, action: PlaylistChange) {
        if self.sequence.selected.is_empty() {
            return;
        }
        let before = self.sequence.clone();
        let slots = &mut self.sequence.slots;
        let selected = &mut self.sequence.selected;
        if action == PlaylistChange::Remove {
            for slot in slots.iter_mut() {
                if slot.is_some_and(|i| selected.contains(&i)) {
                    *slot = None;
                }
            }
            selected.clear();
        } else {
            let mut previous: Option<usize> = None;
            for step in 0..slots.len() {
                let index = if action == PlaylistChange::Up {
                    step
                } else {
                    slots.len() - 1 - step
                };
                let Some(item) = slots[index] else { continue };
                if !self.entries[item].movable() {
                    continue;
                }
                if selected.contains(&item)
                    && let Some(position) = previous
                    && !selected.contains(&slots[position].unwrap())
                {
                    slots.swap(position, index);
                }
                previous = Some(index);
            }
        }
        if before.slots != self.sequence.slots {
            if self.undo.len() == 32 {
                self.undo.remove(0);
            }
            self.undo.push(before);
        }
    }

    pub fn validate(&self, current: &[PlaylistEntry]) -> CoreResult<()> {
        PlaylistEntry::validate_snapshot(self.original(), current)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn song(id: &str) -> PlaylistEntry {
        PlaylistEntry {
            kind: "library-songs".into(),
            id: format!("i.{id}"),
            catalog_id: Some(id.to_owned()),
            title: String::new(),
            artist: String::new(),
            isrc: None,
        }
    }
    #[test]
    fn batch_edits_preserve_hidden_slots_duplicates_and_undo() {
        let mut hidden = song("hidden");
        hidden.catalog_id = None;
        let mut draft =
            PlaylistDraft::new(vec![song("1"), hidden, song("2"), song("1"), song("3")]);
        for index in [1, 2, 3] {
            draft.toggle(index);
        }
        assert_eq!(draft.selection_count(), 2);
        let order = |draft: &PlaylistDraft| draft.rows().map(|(i, _)| i).collect::<Vec<_>>();
        draft.apply(PlaylistChange::Up);
        assert_eq!(order(&draft), [2, 1, 3, 0, 4]);
        draft.apply(PlaylistChange::Down);
        assert!(!draft.changed());
        draft.apply(PlaylistChange::Remove);
        assert_eq!(order(&draft), [0, 1, 4]);
        draft.undo();
        assert_eq!(order(&draft), [0, 1, 2, 3, 4]);
        assert_eq!(draft.selection_count(), 2);
        let mut remote = draft.original().to_vec();
        remote[1].id = "i.other".into();
        assert!(matches!(
            draft.validate(&remote),
            Err(CoreError::PlaylistChanged)
        ));
    }

    #[test]
    fn aliases_and_video_duplicates_keep_distinct_media_types() {
        use SearchResultId::{MusicVideo, Song};
        let mut recording = song("1");
        recording.isrc = Some("ISRC".into());
        let mut video = song("2");
        video.kind = "library-music-videos".into();
        let incoming = [
            (Song("i.1".into()), None),
            (Song("1".into()), None),
            (Song("20".into()), Some("ISRC")),
            (MusicVideo("1".into()), None),
            (MusicVideo("1".into()), None),
            (MusicVideo("2".into()), None),
            (Song("2".into()), None),
        ];
        assert_eq!(
            PlaylistEntry::duplicate_count(
                &[recording, video],
                incoming.iter().map(|(i, c)| (i, *c))
            ),
            5
        );
    }
}
