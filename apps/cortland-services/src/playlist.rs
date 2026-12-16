//! One pending snapshot per pipe. Clients select occurrences, never supply
//! replacement rows or the playlist identity used for the write.
use cortland_core::{
    CatalogProvider, CoreError, CoreResult, LibraryUpdate, PlaylistChange, PlaylistDraft,
    PlaylistEntry, SearchResultId,
};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Default)]
pub(super) struct Editor {
    pending: Option<Snapshot>,
}

struct Snapshot {
    ticket: String,
    playlist: String,
    entries: Vec<PlaylistEntry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Change {
    Up(usize),
    Down(usize),
    Remove(usize),
    Append {
        tracks: Vec<SearchResultId>,
        #[serde(default, rename = "allowDuplicates")]
        allow_duplicates: bool,
    },
}

impl Editor {
    pub fn begin(&mut self, catalog: &dyn CatalogProvider, playlist: String) -> CoreResult<Value> {
        self.pending = None;
        let entries = catalog.editable_entries(&playlist)?;
        let mut nonce = [0; 16];
        getrandom::fill(&mut nonce).map_err(|_| CoreError::Unavailable("Playlist edit ticket"))?;
        let ticket = format!("{:032x}", u128::from_be_bytes(nonce));
        let result = json!({"ticket":ticket, "entries":entries});
        self.pending = Some(Snapshot {
            ticket,
            playlist,
            entries,
        });
        Ok(result)
    }

    pub fn commit(
        &mut self,
        catalog: &dyn CatalogProvider,
        ticket: &str,
        change: Change,
    ) -> CoreResult<Value> {
        // Consume before I/O. A lost response must never replay an append.
        let snapshot = self
            .pending
            .take_if(|s| s.ticket == ticket)
            .ok_or(CoreError::PlaylistChanged)?;
        let update = snapshot.update(change)?;
        catalog.update_library(update)?;
        Ok(Value::Bool(true))
    }
}

impl Snapshot {
    fn update(self, change: Change) -> CoreResult<LibraryUpdate> {
        let Self {
            playlist, entries, ..
        } = self;
        let (index, action) = match change {
            Change::Up(i) => (i, PlaylistChange::Up),
            Change::Down(i) => (i, PlaylistChange::Down),
            Change::Remove(i) => (i, PlaylistChange::Remove),
            Change::Append {
                tracks,
                allow_duplicates,
            } => {
                if tracks.is_empty() || !tracks.iter().all(|track| matches!(track,
                    SearchResultId::Song(id) | SearchResultId::MusicVideo(id) if !id.trim().is_empty()
                )) {
                    return Err(CoreError::Unavailable("Playlist tracks"));
                }
                if !allow_duplicates
                    && PlaylistEntry::duplicate_count(&entries, tracks.iter().map(|t| (t, None)))
                        != 0
                {
                    return Err(CoreError::Unavailable("Duplicate playlist tracks"));
                }
                return Ok(LibraryUpdate::AppendTracks {
                    playlist,
                    tracks,
                    snapshot: Some(entries),
                });
            }
        };
        let mut draft = PlaylistDraft::new(entries);
        draft.toggle(index);
        draft.apply(action);
        if !draft.changed() {
            return Err(CoreError::Unavailable("Playlist change"));
        }
        Ok(LibraryUpdate::ReviseTracks {
            playlist,
            draft: Box::new(draft),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    #[derive(Default)]
    struct Catalog(Mutex<Vec<LibraryUpdate>>);

    impl CatalogProvider for Catalog {
        fn fetch_collection(&self, _: &str) -> CoreResult<cortland_core::Collection> {
            unreachable!()
        }
        fn editable_entries(&self, id: &str) -> CoreResult<Vec<PlaylistEntry>> {
            assert_eq!(id, "p.list");
            Ok(["1", "2", "1"]
                .map(|id| PlaylistEntry {
                    id: format!("i.{id}"),
                    kind: "library-songs".into(),
                    catalog_id: Some(id.into()),
                    title: String::new(),
                    artist: String::new(),
                    isrc: None,
                })
                .into())
        }
        fn update_library(&self, update: LibraryUpdate) -> CoreResult<()> {
            self.0.lock().unwrap().push(update);
            Err(CoreError::Network("lost response".into()))
        }
    }

    fn begin(editor: &mut Editor, catalog: &Catalog) -> String {
        let result = editor.begin(catalog, "p.list".into()).unwrap();
        assert_eq!(result["entries"].as_array().unwrap().len(), 3);
        result["ticket"].as_str().unwrap().to_owned()
    }

    #[test]
    fn stale_and_replayed_edits_never_write() {
        let catalog = Catalog::default();
        let mut editor = Editor::default();
        let old = begin(&mut editor, &catalog);
        let ticket = begin(&mut editor, &catalog);
        assert!(matches!(
            editor.commit(&catalog, &old, Change::Remove(0)),
            Err(CoreError::PlaylistChanged)
        ));
        assert!(matches!(
            editor.commit(&catalog, &ticket, Change::Remove(2)),
            Err(CoreError::Network(_))
        ));
        assert!(matches!(
            editor.commit(&catalog, &ticket, Change::Remove(2)),
            Err(CoreError::PlaylistChanged)
        ));
        let calls = catalog.0.lock().unwrap();
        let [LibraryUpdate::ReviseTracks { playlist, draft }] = calls.as_slice() else {
            panic!("expected exactly one revision")
        };
        assert_eq!(playlist, "p.list");
        assert_eq!(
            draft.rows().map(|(index, _)| index).collect::<Vec<_>>(),
            [0, 1]
        );
        assert!(matches!(
            draft.validate(&draft.original()[..2]),
            Err(CoreError::PlaylistChanged)
        ));
    }

    #[test]
    fn duplicate_append_requires_explicit_consent_and_keeps_snapshot() {
        let catalog = Catalog::default();
        let mut editor = Editor::default();
        for allow_duplicates in [false, true] {
            let ticket = begin(&mut editor, &catalog);
            let change = serde_json::from_value(
                json!({"append":{"tracks":[{"song":"1"}],"allowDuplicates":allow_duplicates}}),
            )
            .unwrap();
            let result = editor.commit(&catalog, &ticket, change);
            if allow_duplicates {
                assert!(matches!(result, Err(CoreError::Network(_))));
            } else {
                assert!(matches!(result, Err(CoreError::Unavailable(_))));
            }
        }
        let calls = catalog.0.lock().unwrap();
        let [
            LibraryUpdate::AppendTracks {
                snapshot: Some(entries),
                ..
            },
        ] = calls.as_slice()
        else {
            panic!("expected exactly one append")
        };
        assert_eq!(entries.len(), 3);
    }
}
