//! Cloud Library snapshots. The DAAP item ID, global playlist ID and cloud
//! recording ID have distinct namespaces. Never substitute one for another.
use super::{Fields, HEADERS, LIMIT, LibrarySync, StoreSession, envelope, invalid};
use cortland_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};

const PAGE_SIZE: u32 = 100;
const SONG_FIELDS: &str = concat!(
    "dmap.itemid,dmap.itemname,com.apple.itunes.cloud-id,daap.songartist,daap.songalbum,",
    "daap.songalbumartist,daap.songcomposer,daap.songgenre,daap.songcomment,daap.songgrouping,",
    "daap.songtime,daap.songyear,daap.songdateadded,daap.songdatemodified,daap.songdatereleased,",
    "daap.songuserplaycount,daap.songuserskipcount,",
    "daap.songdateplayed,daap.songuserrating,daap.songbitrate,daap.songsamplerate,daap.songformat,",
    "daap.songtracknumber,daap.songtrackcount,daap.songdiscnumber,daap.songdisccount"
);
const PLAYLIST_FIELDS: &str = concat!(
    "dmap.itemid,dmap.itemname,dmap.itemcount,com.apple.itunes.cloud-id,",
    "com.apple.itunes.store.playlist-global-id,com.apple.itunes.store.cover-artwork-recipe"
);

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CloudCursor {
    revision: u32,
    offset: u32,
    source: Source,
}

#[derive(Clone, Copy, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Source {
    Playlists,
    Songs,
    Playlist(u32),
}

#[derive(Serialize)]
pub struct CloudPage<T> {
    pub items: Vec<T>,
    pub next: Option<CloudCursor>,
    pub total: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudPlaylist {
    pub item_id: u32,
    pub cloud_id: Option<u64>,
    pub global_id: Option<String>,
    pub name: Option<String>,
    pub item_count: Option<u32>,
    pub has_cover_recipe: bool,
}

#[derive(Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudSong {
    pub item_id: u32,
    pub cloud_id: Option<u64>,
    pub title: Option<String>,
    pub artist: Option<String>,
    pub album: Option<String>,
    pub album_artist: Option<String>,
    pub composer: Option<String>,
    pub genre: Option<String>,
    pub comment: Option<String>,
    pub grouping: Option<String>,
    pub format: Option<String>,
    pub duration_ms: Option<u32>,
    pub year: Option<u16>,
    pub added_at: Option<u32>,
    pub modified_at: Option<u32>,
    pub released_at: Option<u32>,
    pub last_played_at: Option<u32>,
    pub play_count: Option<u32>,
    pub skip_count: Option<u32>,
    pub rating: Option<u8>,
    pub bit_rate: Option<u16>,
    pub sample_rate: Option<u32>,
    pub track_number: Option<u16>,
    pub track_count: Option<u16>,
    pub disc_number: Option<u16>,
    pub disc_count: Option<u16>,
}

impl CloudSong {
    /// Only fields with matching semantics in the local tag model. Keep the
    /// Store's numeric rating and play history available on the raw song too.
    pub fn tags(&self) -> cortland_core::UploadMetadata {
        let positive = |n: Option<u16>| n.filter(|&v| v != 0).map(|v| v.to_string());
        cortland_core::UploadMetadata {
            album_artist: self.album_artist.clone(),
            composer: self.composer.clone(),
            comment: self.comment.clone(),
            grouping: self.grouping.clone(),
            genre: self.genre.clone(),
            release_date: positive(self.year),
            track_number: positive(self.track_number),
            disc_number: positive(self.disc_number),
            rating: self.rating.filter(|&v| v <= 100).map(|v| v.to_string()),
            ..Default::default()
        }
    }
}

impl Fields<'_> {
    fn text(&self, key: &[u8; 4]) -> Option<String> {
        let value = std::str::from_utf8(self.bytes(key).ok()?).ok()?;
        (!value.trim().is_empty()).then(|| value.to_owned())
    }

    fn integer<T: TryFrom<u64>>(&self, key: &[u8; 4]) -> Option<T> {
        let bytes = self.bytes(key).ok()?;
        if !matches!(bytes.len(), 1 | 2 | 4 | 8) {
            return None;
        }
        let mut buf = [0; 8];
        buf[8 - bytes.len()..].copy_from_slice(bytes);
        u64::from_be_bytes(buf).try_into().ok()
    }

    fn cloud_id(&self) -> CoreResult<Option<u64>> {
        if !self.0.iter().any(|(tag, _)| *tag == b"aeCI") {
            return Ok(None);
        }
        let id = match self.bytes(b"aeCI")?.len() {
            4 | 8 => self.integer::<u64>(b"aeCI").ok_or_else(invalid)?,
            _ => return Err(invalid()),
        };
        Ok((id != 0).then_some(id))
    }
}

impl<S: StoreSession> LibrarySync<S> {
    pub fn playlists(&self, cursor: Option<CloudCursor>) -> CoreResult<CloudPage<CloudPlaylist>> {
        self.page(Source::Playlists, cursor, |f| {
            Ok(CloudPlaylist {
                item_id: f.number(b"miid")?,
                cloud_id: f.cloud_id()?,
                global_id: f.text(b"aePG"),
                name: f.text(b"minm"),
                item_count: f.integer(b"mimc"),
                has_cover_recipe: f.text(b"ajAR").is_some_and(|s| {
                    serde_json::from_str::<serde_json::Value>(&s).map_or(true, |v| {
                        v.get("expressionId").is_some_and(|id| !id.is_null())
                    })
                }),
            })
        })
    }

    pub fn songs(
        &self,
        playlist: Option<u32>,
        cursor: Option<CloudCursor>,
    ) -> CoreResult<CloudPage<CloudSong>> {
        self.page(
            playlist.map_or(Source::Songs, Source::Playlist),
            cursor,
            |f| {
                Ok(CloudSong {
                    item_id: f.number(b"miid")?,
                    cloud_id: f.cloud_id()?,
                    title: f.text(b"minm"),
                    artist: f.text(b"asar"),
                    album: f.text(b"asal"),
                    album_artist: f.text(b"asaa"),
                    composer: f.text(b"ascp"),
                    genre: f.text(b"asgn"),
                    comment: f.text(b"ascm"),
                    grouping: f.text(b"agrp"),
                    format: f.text(b"asfm"),
                    duration_ms: f.integer(b"astm"),
                    year: f.integer(b"asyr"),
                    added_at: f.integer(b"asda"),
                    modified_at: f.integer(b"asdm"),
                    released_at: f.integer(b"asdr"),
                    last_played_at: f.integer(b"aspl"),
                    play_count: f.integer(b"aspc"),
                    skip_count: f.integer(b"askp"),
                    rating: f.integer(b"asur"),
                    bit_rate: f.integer(b"asbr"),
                    sample_rate: f.integer(b"assr"),
                    track_number: f.integer(b"astn"),
                    track_count: f.integer(b"astc"),
                    disc_number: f.integer(b"asdn"),
                    disc_count: f.integer(b"asdc"),
                })
            },
        )
    }

    // Reject a client cursor before allowing a server-side revision change
    // to invalidate the shared reader for other callers.
    pub(crate) fn check_playlist_cursor(&self, cursor: Option<CloudCursor>) -> CoreResult<()> {
        self.offset(Source::Playlists, cursor).map(drop)
    }

    pub(crate) fn check_song_cursor(
        &self,
        playlist: Option<u32>,
        cursor: Option<CloudCursor>,
    ) -> CoreResult<()> {
        self.offset(playlist.map_or(Source::Songs, Source::Playlist), cursor)
            .map(drop)
    }

    fn offset(&self, source: Source, cursor: Option<CloudCursor>) -> CoreResult<u32> {
        match cursor {
            Some(c) if c.revision == self.revision && c.source == source => Ok(c.offset),
            Some(_) => Err(CoreError::LibraryChanged),
            None => Ok(0),
        }
    }

    fn page<T>(
        &self,
        source: Source,
        cursor: Option<CloudCursor>,
        item: impl Fn(Fields<'_>) -> CoreResult<T>,
    ) -> CoreResult<CloudPage<T>> {
        let offset = self.offset(source, cursor)?;
        let (resource, root, meta) = match source {
            Source::Playlists => ("containers".to_owned(), b"aply", PLAYLIST_FIELDS),
            Source::Songs => ("items".to_owned(), b"adbs", SONG_FIELDS),
            Source::Playlist(0) => return Err(invalid()),
            Source::Playlist(id) => (format!("containers/{id}/items"), b"apso", SONG_FIELDS),
        };
        let end = offset.checked_add(PAGE_SIZE - 1).ok_or_else(invalid)?;
        let path = format!(
            "databases/{}/{resource}?session-id={}&revision-number={}&delta=0&index={offset}-{end}&meta={meta}",
            self.database, self.session, self.revision
        );
        let bytes = self.store.get(&path, HEADERS, LIMIT)?;
        let data = envelope(&bytes, root)?;
        let optional = |key: &[u8; 4]| {
            data.0
                .iter()
                .any(|(tag, _)| *tag == key)
                .then(|| data.number(key))
                .transpose()
        };
        if optional(b"musr")?.is_some_and(|revision| revision != self.revision) {
            return Err(CoreError::LibraryChanged);
        }
        let total = optional(b"mtco")?;
        let mut items = Vec::new();
        for (tag, raw) in data.one(b"mlcl")?.0 {
            if tag == b"mlit" {
                if items.len() >= PAGE_SIZE as usize {
                    return Err(invalid());
                }
                items.push(item(Fields::parse(raw)?)?);
            }
        }
        let count = items.len() as u32;
        let offset = offset.checked_add(count).ok_or_else(invalid)?;
        if optional(b"mrco")?.is_some_and(|n| n != count)
            || total.is_some_and(|n| offset > n || (count == 0 && offset < n))
        {
            return Err(invalid());
        }
        let next = total
            .map_or(count == PAGE_SIZE, |n| offset < n)
            .then_some(CloudCursor {
                revision: self.revision,
                offset,
                source,
            });
        Ok(CloudPage { items, next, total })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::daap::tests::field;

    struct Fixture;
    impl StoreSession for Fixture {
        fn get(&self, path: &str, headers: &[(&str, &str)], limit: usize) -> CoreResult<Vec<u8>> {
            assert_eq!(headers, HEADERS);
            assert_eq!(limit, LIMIT);
            assert!(path.contains("?session-id=1&revision-number=12&delta=0&index="));
            let (root, fields) = if path.starts_with("databases/9/containers?") {
                (
                    b"aply",
                    vec![
                        field(b"aePG", b"p.Example"),
                        field(b"ajAR", br#"{"expressionId":1}"#),
                        field(b"aeCI", &5u32.to_be_bytes()),
                    ],
                )
            } else if path.starts_with("databases/9/containers/7/items?") {
                (b"apso", vec![field(b"minm", b"Second")])
            } else {
                assert!(path.starts_with("databases/9/items?"));
                if path.contains("index=0-99&") {
                    (
                        b"adbs",
                        vec![
                            field(b"aeCI", &u64::MAX.to_be_bytes()),
                            field(b"ascp", b"Composer"),
                            field(b"ascm", b"Comment"),
                            field(b"agrp", b"Group"),
                            field(b"aspc", &70000u32.to_be_bytes()),
                            field(b"askp", &0u32.to_be_bytes()),
                            field(b"asur", &[80]),
                            field(b"astm", &1234u32.to_be_bytes()),
                            field(b"asyr", &2024u16.to_be_bytes()),
                        ],
                    )
                } else {
                    assert!(path.contains("index=1-100&"));
                    (b"adbs", vec![field(b"minm", b"Other")])
                }
            };
            let item = [field(b"miid", &7u32.to_be_bytes()), fields.concat()].concat();
            Ok(field(
                root,
                &[
                    field(b"mtco", &2u32.to_be_bytes()),
                    field(b"mrco", &1u32.to_be_bytes()),
                    field(b"mlcl", &field(b"mlit", &item)),
                ]
                .concat(),
            ))
        }
    }

    #[test]
    fn scopes_page_cursors_and_preserves_distinct_ids() {
        let mut sync = LibrarySync {
            store: Fixture,
            database: 9,
            revision: 12,
            session: 1,
        };
        let lists = sync.playlists(None).unwrap();
        let list = &lists.items[0];
        assert_eq!(list.item_id, 7);
        assert_eq!(list.cloud_id, Some(5));
        assert_eq!(list.global_id.as_deref(), Some("p.Example"));
        assert!(list.has_cover_recipe);
        assert!(matches!(
            sync.songs(None, lists.next),
            Err(CoreError::LibraryChanged)
        ));
        let tracks = sync.songs(Some(list.item_id), None).unwrap();
        assert_eq!(tracks.items[0].title.as_deref(), Some("Second"));
        assert!(tracks.items[0].cloud_id.is_none());
        let page = sync.songs(None, None).unwrap();
        let song = &page.items[0];
        assert_eq!(song.cloud_id, Some(u64::MAX));
        assert_eq!(song.composer.as_deref(), Some("Composer"));
        assert_eq!(song.duration_ms, Some(1234));
        assert_eq!(song.year, Some(2024));
        assert_eq!(song.play_count, Some(70000));
        assert_eq!(song.skip_count, Some(0));
        let tags = song.tags();
        assert_eq!(tags.comment.as_deref(), Some("Comment"));
        assert_eq!(tags.grouping.as_deref(), Some("Group"));
        assert_eq!(tags.rating.as_deref(), Some("80"));
        let cursor = serde_json::to_string(&page.next).unwrap();
        let second = sync
            .songs(None, serde_json::from_str(&cursor).unwrap())
            .unwrap();
        assert!(second.next.is_none());
        assert!(second.items[0].play_count.is_none());
        assert_eq!(second.items[0].title.as_deref(), Some("Other"));
        sync.revision += 1;
        assert!(matches!(
            sync.songs(None, page.next),
            Err(CoreError::LibraryChanged)
        ));
    }

    #[test]
    fn refuses_duplicate_cloud_identity_and_partial_integer_fields() {
        let id = field(b"aeCI", &3u32.to_be_bytes());
        let duplicated = [id.clone(), id].concat();
        assert!(Fields::parse(&duplicated).unwrap().cloud_id().is_err());
        assert!(
            Fields::parse(&field(b"aeCI", &[0, 1]))
                .unwrap()
                .cloud_id()
                .is_err()
        );
        assert_eq!(
            Fields::parse(&field(b"asyr", &[0, 1, 2]))
                .unwrap()
                .integer::<u16>(b"asyr"),
            None
        );
    }
}
