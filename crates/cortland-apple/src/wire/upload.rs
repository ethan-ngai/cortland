use super::{Page, Resource};
use cortland_core::{CoreError, CoreResult, Track, UploadMetadata};
use serde::Serialize;

/// One page of the songs collection, filtered after validating the raw
/// boundary. An empty page can still have a continuation.
#[derive(Serialize)]
pub struct LibraryUploads {
    pub items: Vec<LibraryUpload>,
    pub next: Option<String>,
    pub scanned: usize,
    pub total: Option<u64>,
}

/// Library-only evidence, before any local, playback or attachment lookup.
/// The library availability flag cannot establish whether an attachment exists.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryUpload {
    pub track: Track,
    pub date_added: Option<String>,
    pub content_rating: Option<String>,
    pub album_artist: Option<String>,
    pub album_track_count: Option<u32>,
    pub album_date_added: Option<String>,
    pub album_genres: Vec<String>,
    pub album_in_favorites: Option<bool>,
    pub library_has_lyrics: Option<bool>,
    pub genres: Vec<String>,
    pub release_date: Option<String>,
    pub copyright: Option<String>,
    pub in_favorites: Option<bool>,
}

impl LibraryUpload {
    /// Preserve the raw library result separately. Only real tag values
    /// participate in the merge. In particular, hasLyrics is never text.
    pub fn tags(&self) -> UploadMetadata {
        let track = &self.track;
        UploadMetadata {
            album_artist: self.album_artist.clone(),
            composer: track.writers.first().cloned(),
            release_date: self.release_date.clone(),
            copyright: self.copyright.clone(),
            genre: self.genres.first().cloned(),
            isrc: track.isrc.clone(),
            track_number: (track.number > 0).then(|| track.number.to_string()),
            disc_number: track.disc_number.map(|n| n.to_string()),
            ..Default::default()
        }
    }
}

pub(crate) fn exact_library_song(page: Page, id: &str) -> CoreResult<Resource> {
    let mut songs = page.data.into_iter();
    let song = songs.next().ok_or_else(|| CoreError::NotFound(id.into()))?;
    if songs.next().is_some() || song.kind != "library-songs" || song.id != id {
        return Err(CoreError::Unavailable("Unique library song"));
    }
    Ok(song)
}

impl TryFrom<Resource> for LibraryUpload {
    type Error = CoreError;

    fn try_from(song: Resource) -> CoreResult<Self> {
        let track = song.library_song();
        if !track.cloud_upload || track.id != song.id {
            return Err(CoreError::Unavailable("Personal upload"));
        }
        // Use the library relationship already requested with this song.
        // A compilation's track artist does not establish the album artist.
        let album = song.relationships.get("albums").and_then(|page| {
            let [album] = page.data.as_slice() else {
                return None;
            };
            (page.next.is_none()
                && album.kind == "library-albums"
                && track.album_id.as_ref() == Some(&album.id))
            .then_some(&album.attributes)
        });
        let album_artist = album
            .map(|a| a.artist_name.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let album_track_count = album.map(|a| a.track_count).filter(|&n| n > 0);
        let attributes = song.attributes;
        Ok(Self {
            track,
            date_added: attributes.date_added.filter(|s| !s.trim().is_empty()),
            content_rating: (!attributes.content_rating.trim().is_empty())
                .then_some(attributes.content_rating),
            album_artist,
            album_track_count,
            album_date_added: album
                .and_then(|a| a.date_added.clone())
                .filter(|s| !s.trim().is_empty()),
            album_genres: album.map(|a| a.genre_names.clone()).unwrap_or_default(),
            album_in_favorites: album.and_then(|a| a.in_favorites),
            library_has_lyrics: attributes.has_lyrics,
            genres: attributes.genre_names,
            release_date: attributes.release_date,
            copyright: attributes.copyright,
            in_favorites: attributes.in_favorites,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn keeps_library_dates_and_ratings_separate_and_requires_one_linked_album() {
        let album = json!({"type":"library-albums","id":"l.one",
            "attributes":{"artistName":"Various Artists","trackCount":12,"dateAdded":"2024-04-02T00:00:00Z","genreNames":["Rock"],"inFavorites":false}});
        let mut song = json!({"type":"library-songs","id":"i.test","attributes":{
            "playParams":{"id":"i.test","kind":"song","isLibrary":true},
            "artistName":"Guest","dateAdded":"2025-02-01T00:00:00Z",
            "releaseDate":"2001-04-02","contentRating":"clean"
        },"relationships":{"albums":{"data":[album]}}});
        let read = |value: &serde_json::Value| {
            let resource: Resource = serde_json::from_value(value.clone()).unwrap();
            LibraryUpload::try_from(resource).unwrap()
        };
        let upload = read(&song);
        assert_eq!(upload.track.artist, "Guest");
        assert_eq!(
            upload.tags().album_artist.as_deref(),
            Some("Various Artists")
        );
        assert_eq!(upload.album_track_count, Some(12));
        assert_eq!(
            upload.album_date_added.as_deref(),
            Some("2024-04-02T00:00:00Z")
        );
        assert_eq!(upload.album_genres, ["Rock"]);
        assert_eq!(upload.album_in_favorites, Some(false));
        assert!(upload.in_favorites.is_none());
        assert!(upload.tags().genre.is_none());
        assert_eq!(upload.tags().release_date.as_deref(), Some("2001-04-02"));
        assert_eq!(upload.date_added.as_deref(), Some("2025-02-01T00:00:00Z"));
        assert_eq!(upload.content_rating.as_deref(), Some("clean"));
        assert!(!upload.track.explicit);
        assert!(upload.tags().rating.is_none());

        for relation in [
            json!({"data":[album,album]}),
            json!({"data":[album],"next":"more"}),
            json!({"data":[{"type":"albums","id":"1","attributes":{"artistName":"Other"}}]}),
            json!({"data":[]}),
        ] {
            song["relationships"]["albums"] = relation;
            let upload = read(&song);
            assert!(upload.album_artist.is_none());
            assert!(upload.album_track_count.is_none());
            assert!(upload.album_date_added.is_none());
            assert!(upload.album_genres.is_empty());
            assert!(upload.album_in_favorites.is_none());
        }
    }

    #[test]
    fn requires_exact_upload_and_distinguishes_missing_from_false() {
        let mut item = json!({"type":"library-songs","id":"i.test","attributes":{
            "playParams":{"id":"i.test","kind":"song","isLibrary":true},
            "genreNames":["Soul"],"releaseDate":"2008-01-02"
        }});
        let read = |item: &serde_json::Value, id: &str| {
            let page = serde_json::from_value(json!({"data":[item]})).unwrap();
            LibraryUpload::try_from(exact_library_song(page, id)?)
        };
        assert!(read(&item, "i.other").is_err());
        assert_eq!(read(&item, "i.test").unwrap().library_has_lyrics, None);
        assert_eq!(read(&item, "i.test").unwrap().in_favorites, None);
        item["attributes"]["inFavorites"] = json!(true);
        item["attributes"]["hasLyrics"] = json!(false);
        let upload = read(&item, "i.test").unwrap();
        assert_eq!(upload.library_has_lyrics, Some(false));
        assert!(upload.content_rating.is_none());
        assert!(upload.date_added.is_none());
        assert_eq!(upload.in_favorites, Some(true));
        item["attributes"]["inFavorites"] = json!(false);
        assert_eq!(read(&item, "i.test").unwrap().in_favorites, Some(false));
        let tags = upload.tags();
        assert!(tags.lyrics.is_none());
        assert!(tags.track_number.is_none());
        assert_eq!(tags.genre.as_deref(), Some("Soul"));
        assert_eq!(upload.genres, ["Soul"]);
        assert_eq!(upload.release_date.as_deref(), Some("2008-01-02"));
        item["attributes"]["playParams"]["catalogId"] = json!("123");
        assert!(read(&item, "i.test").is_err());
    }
}
