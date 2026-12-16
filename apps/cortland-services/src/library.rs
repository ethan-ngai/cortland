//! Explicit library writes never grant permission to edit playlist contents.
use cortland_core::{LibraryUpdate, MusicLink, SearchResultId, Track, traits::LibraryRating};
use serde::Deserialize;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) enum Change {
    Add(SearchResultId),
    Rate {
        item: SearchResultId,
        rating: Feedback,
    },
    Pin {
        id: String,
        pinned: bool,
    },
}

// Clearing feedback must be intentional. An omitted or null field is invalid.
#[derive(Clone, Copy, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(super) enum Feedback {
    Like,
    Dislike,
    Clear,
}

impl Change {
    pub fn valid(&self) -> bool {
        match self {
            Self::Add(item) => catalog_id(item),
            Self::Rate {
                item: SearchResultId::Artist(id),
                rating,
            } => matches!(rating, Feedback::Like) && numeric(id),
            Self::Rate { item, .. } => {
                catalog_id(item)
                    || match item {
                        SearchResultId::Song(id) | SearchResultId::MusicVideo(id) => {
                            Track::is_cloud_id(id)
                        }
                        SearchResultId::Album(id) => library_key(id, "l."),
                        SearchResultId::Playlist(id) => library_key(id, "p."),
                        SearchResultId::Artist(_) => false,
                    }
            }
            Self::Pin { id, .. } => library_key(id, "p."),
        }
    }

    pub fn update(self) -> LibraryUpdate {
        match self {
            Self::Add(item) => LibraryUpdate::Add(item),
            Self::Rate { item, rating } => LibraryUpdate::feedback(
                item,
                match rating {
                    Feedback::Like => Some(LibraryRating::Like),
                    Feedback::Dislike => Some(LibraryRating::Dislike),
                    Feedback::Clear => None,
                },
            ),
            Self::Pin { id, pinned } => LibraryUpdate::SetPlaylistPin { id, pinned },
        }
    }
}

pub(super) fn numeric(id: &str) -> bool {
    !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit())
}

pub(super) fn library_key(id: &str, prefix: &str) -> bool {
    id.strip_prefix(prefix)
        .is_some_and(|key| !key.is_empty() && key.bytes().all(|b| b.is_ascii_alphanumeric()))
}

pub(super) fn catalog_id(item: &SearchResultId) -> bool {
    match item {
        SearchResultId::Playlist(id) => MusicLink::is_playlist_id(id),
        SearchResultId::Artist(id)
        | SearchResultId::Album(id)
        | SearchResultId::Song(id)
        | SearchResultId::MusicVideo(id) => numeric(id),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn routes_catalog_favorites_and_exact_library_feedback() {
        let change = |value| {
            let change: Change = serde_json::from_value(value).unwrap();
            assert!(change.valid());
            change.update()
        };
        assert!(
            matches!(change(json!({"add":{"album":"123"}})), LibraryUpdate::Add(SearchResultId::Album(id)) if id=="123")
        );
        assert!(
            matches!(change(json!({"rate":{"item":{"artist":"42"},"rating":"like"}})), LibraryUpdate::Favorite(SearchResultId::Artist(id)) if id=="42")
        );
        for (rating, expected) in [
            ("like", Some(LibraryRating::Like)),
            ("dislike", Some(LibraryRating::Dislike)),
            ("clear", None),
        ] {
            assert!(
                matches!(change(json!({"rate":{"item":{"song":"i.track"},"rating":rating}})), LibraryUpdate::SetRating(SearchResultId::Song(id), value) if id=="i.track" && value==expected)
            );
        }
        assert!(
            matches!(change(json!({"pin":{"id":"p.list","pinned":false}})), LibraryUpdate::SetPlaylistPin{id,pinned:false} if id=="p.list")
        );
    }

    #[test]
    fn rejects_ambiguous_or_unsupported_writes() {
        for value in [
            json!({"add":{"song":"i.track"}}),
            json!({"add":{"song":"1,2"}}),
            json!({"add":{"playlist":"pl.one,two"}}),
            json!({"pin":{"id":"pl.catalog","pinned":true}}),
            json!({"pin":{"id":"p.list","pinned":true,"delete":true}}),
            json!({"rate":{"item":{"song":"i."},"rating":"like"}}),
            json!({"rate":{"item":{"album":"i.wrong"},"rating":"like"}}),
            json!({"rate":{"item":{"artist":"1"},"rating":"dislike"}}),
            json!({"rate":{"item":{"song":"1"}}}),
            json!({"rate":{"item":{"song":"1"},"rating":null}}),
            json!({"delete":{"playlist":"p.test"}}),
        ] {
            assert!(!serde_json::from_value::<Change>(value).is_ok_and(|c| c.valid()));
        }
    }
}
