use super::{Page, Resource};
use cortland_core::{CoreError, CoreResult, Track, UploadMetadata};
use serde::Serialize;

/// Library-only evidence, before any local, playback or attachment lookup.
/// The library availability flag cannot establish whether an attachment exists.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LibraryUpload {
    pub track: Track,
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
        let attributes = song.attributes;
        Ok(Self {
            track,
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
