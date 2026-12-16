//! Playlist creation, metadata patches and track edits. For track edits the
//! pipe owns one pending snapshot and clients select occurrences by index.
use cortland_core::{
    CatalogProvider, CoreError, CoreResult, LibraryUpdate, PlaylistChange, PlaylistDetails,
    PlaylistDraft, PlaylistEntry, SearchResultId, Track,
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

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Create {
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    is_public: bool,
    #[serde(default)]
    tracks: Vec<SearchResultId>,
    #[serde(default)]
    allow_duplicates: bool,
}

impl Create {
    pub fn valid(&self) -> bool {
        !self.name.trim().is_empty() && self.tracks.iter().all(valid_track)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Edit {
    id: String,
    previous: PlaylistDetails,
    details: PlaylistDetails,
}

impl Edit {
    pub fn valid(&self) -> bool {
        super::library::library_key(&self.id, "p.")
            && !self.details.name.trim().is_empty()
            && (self.details.is_public.is_none() || self.previous.is_public.is_some())
    }
}

fn valid_track(track: &SearchResultId) -> bool {
    matches!(track, SearchResultId::Song(id) | SearchResultId::MusicVideo(id)
        if super::library::catalog_id(track) || Track::is_cloud_id(id))
}

fn validate_tracks(
    entries: &[PlaylistEntry],
    tracks: &[SearchResultId],
    allow_duplicates: bool,
) -> CoreResult<()> {
    if !tracks.iter().all(valid_track) {
        return Err(CoreError::Unavailable("Playlist tracks"));
    }
    if !allow_duplicates
        && PlaylistEntry::duplicate_count(entries, tracks.iter().map(|t| (t, None))) != 0
    {
        return Err(CoreError::Unavailable("Duplicate playlist tracks"));
    }
    Ok(())
}

impl Editor {
    pub fn create(&self, catalog: &dyn CatalogProvider, request: Create) -> CoreResult<Value> {
        validate_tracks(&[], &request.tracks, request.allow_duplicates)?;
        let details = PlaylistDetails {
            name: request.name.trim().to_owned(),
            description: request.description,
            is_public: Some(request.is_public),
        };
        Ok(json!(catalog.create_playlist(details, request.tracks)?))
    }

    pub fn edit(&self, catalog: &dyn CatalogProvider, mut request: Edit) -> CoreResult<Value> {
        request.details.name = request.details.name.trim().to_owned();
        if let Some(edits) = request.details.changes_since(&request.previous) {
            catalog.update_library(LibraryUpdate::EditPlaylist {
                playlist: request.id,
                previous: request.previous,
                edits,
            })?;
        }
        Ok(Value::Bool(true))
    }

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
                if tracks.is_empty() {
                    return Err(CoreError::Unavailable("Playlist tracks"));
                }
                validate_tracks(&entries, &tracks, allow_duplicates)?;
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
        fn create_playlist(
            &self,
            details: PlaylistDetails,
            tracks: Vec<SearchResultId>,
        ) -> CoreResult<cortland_core::Collection> {
            assert_eq!(details.name, "Mix");
            assert_eq!(details.description, "");
            assert_eq!(details.is_public, Some(false));
            assert_eq!(
                tracks,
                [
                    SearchResultId::Song("i.upload".into()),
                    SearchResultId::MusicVideo("123".into()),
                    SearchResultId::Song("i.upload".into()),
                ]
            );
            Err(CoreError::Network("lost response".into()))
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

    #[test]
    fn creation_preserves_order_and_requires_duplicate_consent() {
        let editor = Editor::default();
        let catalog = Catalog::default();
        let mut params = json!({"name":" Mix ","tracks":[{"song":"i.upload"},{"musicVideo":"123"},{"song":"i.upload"}]});
        let create = |params| {
            let request: Create = serde_json::from_value(params).unwrap();
            assert!(request.valid());
            editor.create(&catalog, request)
        };
        assert!(matches!(
            create(params.clone()),
            Err(CoreError::Unavailable(_))
        ));
        params["allowDuplicates"] = json!(true);
        assert!(matches!(create(params), Err(CoreError::Network(_))));
        for params in [
            json!({"name":"  "}),
            json!({"name":"Mix","tracks":[{"album":"123"}]}),
            json!({"name":"Mix","tracks":[{"song":"i."}]}),
            json!({"name":"Mix","tracks":[{"musicVideo":"1,2"}]}),
            json!({"name":"Mix","public":true}),
        ] {
            assert!(!serde_json::from_value::<Create>(params).is_ok_and(|c| c.valid()));
        }
    }

    #[test]
    fn details_only_write_changed_fields_and_keep_the_original_snapshot() {
        let editor = Editor::default();
        let catalog = Catalog::default();
        let mut params = json!({"id":"p.list","previous":{"name":"Mix","description":"Original","isPublic":true},"details":{"name":" Mix ","description":"Original"}});
        let edit = |params| {
            let request: Edit = serde_json::from_value(params).unwrap();
            assert!(request.valid());
            editor.edit(&catalog, request)
        };
        assert_eq!(edit(params.clone()).unwrap(), json!(true));
        params["details"]["description"] = json!("");
        assert!(matches!(edit(params), Err(CoreError::Network(_))));
        let calls = catalog.0.lock().unwrap();
        let [
            LibraryUpdate::EditPlaylist {
                playlist,
                previous,
                edits,
            },
        ] = calls.as_slice()
        else {
            panic!("expected exactly one change")
        };
        assert_eq!(playlist, "p.list");
        assert_eq!(previous.description, "Original");
        assert_eq!(previous.is_public, Some(true));
        assert_eq!(json!(edits), json!({"description":""}));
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
