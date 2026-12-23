use crate::{Artist, Collection, CollectionKind, DiscoveryLink, LyricLine, Track};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::OnceLock;

#[derive(Default)]
pub struct AccountProfile {
    pub name: String,
    pub avatar: Option<Vec<u8>>,
}

#[derive(Debug, Default, Serialize)]
pub struct AlbumDiscovery {
    pub other_versions: Vec<Collection>,
    pub related_albums: Vec<Collection>,
    pub playlists: Vec<Collection>,
    pub music_videos: Vec<DiscoveryLink>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySection {
    RecentlyAdded,
    Artists,
    Albums,
    Songs,
}

impl LibrarySection {
    pub const fn title(self) -> &'static str {
        match self {
            Self::RecentlyAdded => "Recently Added",
            Self::Artists => "Artists",
            Self::Albums => "Albums",
            Self::Songs => "Songs",
        }
    }
}

#[derive(Debug, Clone)]
pub enum LibraryItem {
    Collection(Collection),
    Artist { artist: Artist, favorite: bool },
    Song(Track),
}

#[derive(Debug)]
pub struct LibraryPage {
    pub items: Vec<LibraryItem>,
    pub next: Option<String>,
}

#[derive(Debug, Clone)]
pub struct PlaylistFolder {
    pub id: String,
    pub title: String,
}

#[derive(Debug, Default)]
pub struct PlaylistPage {
    pub folder_title: Option<String>,
    pub folders: Vec<PlaylistFolder>,
    pub playlists: Vec<Collection>,
    pub favorite_songs_id: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CatalogCache {
    collections: Vec<Collection>,
    artists: Vec<Artist>,
    collection_indices: HashMap<String, usize>,
    collection_track_revisions: Vec<u64>,
    artist_indices: HashMap<String, usize>,
    artist_names: OnceLock<HashMap<String, usize>>,
    track_indices: OnceLock<TrackIndices>,
    album_tracks: OnceLock<AlbumTrackIndex>,
    pub lyrics_by_track: HashMap<String, Vec<LyricLine>>,
}

type TrackIndices = HashMap<String, (usize, usize)>;

#[derive(Debug, Clone, Default)]
struct AlbumTrackIndex {
    by_track_id: HashMap<String, usize>,
    by_album_title: HashMap<String, Vec<usize>>,
}

impl AlbumTrackIndex {
    fn new(collections: &[Collection]) -> Self {
        let mut index = Self::default();
        for (position, album) in collections.iter().enumerate() {
            index.insert(position, album, &album.tracks);
        }
        index
    }

    fn insert(&mut self, position: usize, album: &Collection, tracks: &[Track]) {
        if album.kind != CollectionKind::Album || tracks.is_empty() {
            return;
        }
        // A previously empty earlier edition can receive its first page late.
        let editions = self.by_album_title.entry(album.title.clone()).or_default();
        if let Err(slot) = editions.binary_search(&position) {
            editions.insert(slot, position);
        }
        for track in tracks {
            if let Some(first) = self.by_track_id.get_mut(track.id.as_str()) {
                *first = (*first).min(position);
            } else {
                self.by_track_id.insert(track.id.clone(), position);
            }
        }
    }
}

impl CatalogCache {
    pub fn new(
        collections: Vec<Collection>,
        artists: Vec<Artist>,
        lyrics_by_track: HashMap<String, Vec<LyricLine>>,
    ) -> Self {
        Self {
            collection_indices: first_indices(&collections, |item| &item.id),
            collection_track_revisions: vec![0; collections.len()],
            artist_indices: first_indices(&artists, |item| &item.id),
            artist_names: OnceLock::new(),
            track_indices: OnceLock::new(),
            album_tracks: OnceLock::new(),
            collections,
            artists,
            lyrics_by_track,
        }
    }

    pub fn collections(&self) -> &[Collection] {
        &self.collections
    }

    pub fn artists(&self) -> &[Artist] {
        &self.artists
    }

    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collection_indices
            .get(id)
            .map(|&index| &self.collections[index])
    }

    /// Changes when the collection's tracks can have changed.
    pub fn collection_track_revision(&self, id: &str) -> Option<u64> {
        let &position = self.collection_indices.get(id)?;
        Some(self.collection_track_revisions[position])
    }

    /// Changes when a listed collection's tracks can have changed.
    pub fn track_revision(&self) -> u64 {
        self.collection_track_revisions.iter().sum()
    }

    pub fn artist(&self, id: &str) -> Option<&Artist> {
        self.artist_indices
            .get(id)
            .map(|&index| &self.artists[index])
    }

    pub fn track(&self, id: &str) -> Option<&Track> {
        let indices = self.track_indices.get_or_init(|| {
            let mut indices = TrackIndices::new();
            for (position, collection) in self.collections.iter().enumerate() {
                index_tracks(&mut indices, position, 0, &collection.tracks);
            }
            indices
        });
        let &(collection, track) = indices.get(id)?;
        Some(&self.collections[collection].tracks[track])
    }

    pub fn album_for_track(&self, track: &Track) -> Option<&Collection> {
        if let Some(album) = track
            .album_id
            .as_deref()
            .and_then(|id| self.collection(id))
            .filter(|album| album.kind == CollectionKind::Album)
        {
            return Some(album);
        }

        let index = self
            .album_tracks
            .get_or_init(|| AlbumTrackIndex::new(&self.collections));
        let by_id = index.by_track_id.get(track.id.as_str()).copied();
        // A title match in an earlier edition takes precedence over a later track ID.
        let by_title = index
            .by_album_title
            .get(track.album.as_str())
            .into_iter()
            .flatten()
            .copied()
            .take_while(|&position| by_id.is_none_or(|id_position| position < id_position))
            .find(|&position| {
                self.collections[position]
                    .tracks
                    .iter()
                    .any(|song| song.artist == track.artist && song.title == track.title)
            });
        by_title
            .or(by_id)
            .map(|position| &self.collections[position])
    }

    pub fn upsert_collection(&mut self, mut collection: Collection, replace: bool) {
        let position = self.collection_indices.get(&collection.id).copied();
        if self.album_tracks.get().is_some() || self.track_indices.get().is_some() {
            match position.map(|position| &self.collections[position]) {
                Some(previous) if replace => {
                    let changes_tracks = self.track_indices.get().is_some()
                        && !previous
                            .tracks
                            .iter()
                            .map(|track| &track.id)
                            .eq(collection.tracks.iter().map(|track| &track.id));
                    let was_album = previous.kind == CollectionKind::Album;
                    let is_album = collection.kind == CollectionKind::Album;
                    let changes_albums = self.album_tracks.get().is_some()
                        && (was_album != is_album
                            || (is_album
                                && (previous.title != collection.title
                                    || previous.tracks != collection.tracks)));
                    if changes_tracks {
                        self.track_indices.take();
                    }
                    if changes_albums {
                        self.album_tracks.take();
                    }
                }
                Some(_) => {}
                None => {
                    if let Some(indices) = self.track_indices.get_mut() {
                        index_tracks(indices, self.collections.len(), 0, &collection.tracks);
                    }
                    if let Some(index) = self.album_tracks.get_mut() {
                        index.insert(self.collections.len(), &collection, &collection.tracks);
                    }
                }
            }
        }
        match position {
            Some(position) => {
                let previous = &mut self.collections[position];
                if previous.kind == CollectionKind::Album
                    && collection.kind == CollectionKind::Album
                {
                    let rating = collection.explicit_rating.or(previous.explicit_rating);
                    collection.explicit_rating = rating;
                    previous.explicit_rating = rating;
                }
                if previous.kind == CollectionKind::Playlist
                    && collection.kind == CollectionKind::Playlist
                {
                    collection.playlist_editable =
                        collection.playlist_editable.or(previous.playlist_editable);
                    if replace {
                        collection.playlist_catalog_id = collection
                            .playlist_catalog_id
                            .or_else(|| previous.playlist_catalog_id.clone());
                    } else {
                        previous.playlist_editable = collection.playlist_editable;
                        if collection.playlist_catalog_id.is_some() {
                            previous.playlist_catalog_id = collection.playlist_catalog_id.take();
                        }
                    }
                }
                if replace {
                    self.collection_track_revisions[position] += 1;
                    *previous = collection;
                }
            }
            None => {
                self.collection_indices
                    .insert(collection.id.clone(), self.collections.len());
                self.collections.push(collection);
                self.collection_track_revisions.push(0);
            }
        }
    }

    pub fn upsert_artist(&mut self, artist: Artist, replace: bool) {
        match self.artist_indices.get(&artist.id).copied() {
            Some(index) if replace => {
                if !self.artists[index].name.eq_ignore_ascii_case(&artist.name) {
                    self.artist_names.take();
                }
                self.artists[index] = artist;
            }
            Some(index) => {
                let stored = &mut self.artists[index];
                if stored.artwork_url.is_none() && artist.artwork_url.is_some() {
                    stored.portrait_id = artist.portrait_id;
                    stored.artwork_url = artist.artwork_url;
                }
                if stored.web_url.is_none() {
                    stored.web_url = artist.web_url;
                }
            }
            None => {
                self.artist_indices
                    .insert(artist.id.clone(), self.artists.len());
                if let Some(names) = self.artist_names.get_mut() {
                    names
                        .entry(artist.name.to_ascii_lowercase())
                        .or_insert(self.artists.len());
                }
                self.artists.push(artist);
            }
        }
    }

    pub fn collection_tracks_mut(&mut self, id: &str) -> Option<&mut Vec<Track>> {
        let index = *self.collection_indices.get(id)?;
        Some(self.tracks_mut(index))
    }

    pub fn append_collection_tracks(
        &mut self,
        id: &str,
        tracks: Vec<Track>,
    ) -> Option<&Collection> {
        let position = *self.collection_indices.get(id)?;
        let collection = &mut self.collections[position];
        if !tracks.is_empty() {
            self.collection_track_revisions[position] += 1;
            if let Some(indices) = self.track_indices.get_mut() {
                index_tracks(indices, position, collection.tracks.len(), &tracks);
            }
            if let Some(index) = self.album_tracks.get_mut() {
                index.insert(position, collection, &tracks);
            }
            collection.tracks.extend(tracks);
        }
        Some(collection)
    }

    /// Edit the tracks in the first matching edition without changing indexed IDs.
    pub fn matching_collection_tracks_mut(
        &mut self,
        matches: impl FnMut(&Collection) -> bool,
    ) -> Option<&mut Vec<Track>> {
        let index = self.collections.iter().position(matches)?;
        Some(self.tracks_mut(index))
    }

    fn tracks_mut(&mut self, index: usize) -> &mut Vec<Track> {
        self.collection_track_revisions[index] += 1;
        self.track_indices.take();
        let collection = &mut self.collections[index];
        if collection.kind == CollectionKind::Album {
            self.album_tracks.take();
        }
        &mut collection.tracks
    }

    pub fn artist_by_name(&self, name: &str) -> Option<&Artist> {
        let names = self.artist_names.get_or_init(|| {
            let mut names = HashMap::with_capacity(self.artists.len());
            for (position, artist) in self.artists.iter().enumerate() {
                names
                    .entry(artist.name.to_ascii_lowercase())
                    .or_insert(position);
            }
            names
        });
        names
            .get(&name.to_ascii_lowercase())
            .map(|&index| &self.artists[index])
    }

    /// Returns the first artist. The library must contain at least one.
    pub fn default_artist(&self) -> &Artist {
        &self.artists[0]
    }

    pub fn lyrics_for(&self, track_id: &str) -> &[LyricLine] {
        self.lyrics_by_track
            .get(track_id)
            .map_or(&[], Vec::as_slice)
    }

    /// Returns the first collection. The library must contain at least one.
    pub fn default_collection(&self) -> &Collection {
        &self.collections[0]
    }
}

fn index_tracks(indices: &mut TrackIndices, collection: usize, start: usize, tracks: &[Track]) {
    for (offset, track) in tracks.iter().enumerate() {
        let position = (collection, start + offset);
        if let Some(earliest) = indices.get_mut(track.id.as_str()) {
            // An appended occurrence in an earlier collection can become the first match.
            *earliest = (*earliest).min(position);
        } else {
            indices.insert(track.id.clone(), position);
        }
    }
}

fn first_indices<T>(items: &[T], id: impl Fn(&T) -> &String) -> HashMap<String, usize> {
    let mut indices = HashMap::with_capacity(items.len());
    for (index, item) in items.iter().enumerate() {
        indices.entry(id(item).clone()).or_insert(index);
    }
    indices
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn artist_summary_fills_missing_artwork_and_page_urls() {
        let sample = crate::sample_library();
        let mut artist = sample.default_artist().clone();
        artist.artwork_url = None;
        artist.web_url = None;
        let mut summary = artist.clone();
        summary.name = "Search result".into();
        summary.portrait_id = "catalog-portrait".into();
        summary.artwork_url = Some("https://example.test/portrait".into());
        summary.web_url = Some("https://example.test/artist".into());
        let mut cache = CatalogCache::new(vec![], vec![artist.clone()], HashMap::new());
        cache.upsert_artist(summary.clone(), false);
        cache.upsert_artist(artist.clone(), false);
        let stored = cache.artist(&artist.id).unwrap();
        assert_eq!(stored.name, artist.name);
        assert_eq!(stored.portrait_id, summary.portrait_id);
        assert_eq!(stored.artwork_url, summary.artwork_url);
        assert_eq!(stored.web_url, summary.web_url);
    }

    #[test]
    fn playlist_catalog_identity_survives_partial_and_full_refreshes() {
        let sample = crate::sample_library();
        let mut playlist = sample
            .collections()
            .iter()
            .find(|collection| collection.kind == CollectionKind::Playlist)
            .unwrap()
            .clone();
        playlist.playlist_editable = None;
        let mut cache = CatalogCache::default();
        cache.upsert_collection(playlist.clone(), true);

        let mut summary = playlist.clone();
        summary.tracks.clear();
        summary.playlist_editable = Some(true);
        summary.playlist_catalog_id = Some("pl.u-owned".to_owned());
        cache.upsert_collection(summary, false);
        let stored = cache.collection(&playlist.id).unwrap();
        assert_eq!(stored.playlist_catalog_id.as_deref(), Some("pl.u-owned"));
        assert_eq!(stored.tracks.len(), playlist.tracks.len());
        assert!(stored.can_edit_playlist());

        let id = playlist.id.clone();
        cache.upsert_collection(playlist, true);
        assert_eq!(
            cache
                .collection(&id)
                .unwrap()
                .playlist_catalog_id
                .as_deref(),
            Some("pl.u-owned")
        );
        assert!(cache.collection(&id).unwrap().can_edit_playlist());
    }

    #[test]
    fn track_index_preserves_first_occurrences_across_collection_updates() {
        let sample = crate::sample_library();
        let mut earlier = sample.default_collection().clone();
        let mut later = earlier.clone();
        later.id.push_str("-later");
        later.tracks.truncate(1);
        earlier.tracks.clear();
        let mut duplicate = later.tracks[0].clone();
        let id = duplicate.id.clone();
        duplicate.title.push_str(" - earlier");
        let mut cache = CatalogCache::new(vec![earlier.clone(), later], vec![], HashMap::new());

        assert_eq!(cache.track(&id).unwrap().id, id);
        assert_ne!(cache.track(&id).unwrap().title, duplicate.title);
        cache.append_collection_tracks(&earlier.id, vec![duplicate.clone(), duplicate.clone()]);
        assert!(cache.track_indices.get().is_some());
        assert!(std::ptr::eq(
            cache.track(&id).unwrap(),
            &cache.collections()[0].tracks[0]
        ));

        earlier.tracks = vec![duplicate];
        cache.upsert_collection(earlier.clone(), true);
        assert!(cache.track_indices.get().is_none());
        assert!(std::ptr::eq(
            cache.track(&id).unwrap(),
            &cache.collections()[0].tracks[0]
        ));
        earlier.tracks[0].title.push('!');
        cache.upsert_collection(earlier.clone(), true);
        assert!(cache.track_indices.get().is_some());
        assert_eq!(cache.track(&id).unwrap().title, earlier.tracks[0].title);

        cache.collection_tracks_mut(&earlier.id).unwrap().clear();
        assert!(std::ptr::eq(
            cache.track(&id).unwrap(),
            &cache.collections()[1].tracks[0]
        ));
        assert!(cache.track("missing track").is_none());
    }

    #[test]
    fn catalog_keeps_known_album_ratings_and_accepts_clean_ratings() {
        let mut album = crate::sample_library().default_collection().clone();
        let id = album.id.clone();
        album.explicit_rating = None;
        let mut cache = CatalogCache::new(vec![album.clone()], Vec::new(), HashMap::new());

        let mut summary = album.clone();
        summary.tracks.clear();
        summary.explicit_rating = Some(true);
        cache.upsert_collection(summary.clone(), false);
        let cached = cache.collection(&id).unwrap();
        assert!(cached.is_explicit());
        assert_eq!(cached.tracks, album.tracks);

        cache.upsert_collection(album, true);
        assert!(cache.collection(&id).unwrap().is_explicit());

        summary.explicit_rating = Some(false);
        cache.upsert_collection(summary, false);
        assert_eq!(cache.collection(&id).unwrap().explicit_rating, Some(false));
    }

    #[test]
    fn indexed_catalog_keeps_first_matches_and_display_order() {
        let sample = crate::sample_library();
        let first = sample.default_collection().clone();
        let mut duplicate = first.clone();
        duplicate.title = "Duplicate".into();
        let artist = sample.default_artist().clone();
        let mut alias = artist.clone();
        alias.id = "artist-alias".into();
        let mut cache = CatalogCache::new(
            vec![first.clone(), duplicate],
            vec![artist.clone(), alias],
            HashMap::new(),
        );

        let mut updated = first;
        updated.title = "Updated".into();
        cache.upsert_collection(updated.clone(), false);
        assert_ne!(cache.collection(&updated.id).unwrap().title, updated.title);
        cache.upsert_collection(updated.clone(), true);
        cache.upsert_collection(sample.collections()[1].clone(), false);
        assert_eq!(cache.collection(&updated.id).unwrap().title, updated.title);
        assert_eq!(cache.collections()[1].title, "Duplicate");
        assert_eq!(cache.collections()[2].id, sample.collections()[1].id);

        assert_eq!(
            cache
                .artist_by_name(&artist.name.to_ascii_uppercase())
                .unwrap()
                .id,
            artist.id
        );
        let mut renamed = artist.clone();
        renamed.name = "Updated artist".into();
        cache.upsert_artist(renamed.clone(), false);
        assert_eq!(cache.artist(&artist.id).unwrap().name, artist.name);
        cache.upsert_artist(renamed.clone(), true);
        assert_eq!(cache.artist(&artist.id).unwrap().name, renamed.name);
        assert_eq!(
            cache.artist_by_name(&artist.name).unwrap().id,
            "artist-alias"
        );
        assert_eq!(cache.artists()[0].id, artist.id);

        cache
            .matching_collection_tracks_mut(|collection| collection.title == "Duplicate")
            .unwrap()
            .clear();
        assert!(cache.collections()[1].tracks.is_empty());
        assert!(!cache.collection(&updated.id).unwrap().tracks.is_empty());
        cache.collection_tracks_mut(&updated.id).unwrap().clear();
        assert!(cache.collection(&updated.id).unwrap().tracks.is_empty());
        assert!(cache.collection("missing").is_none());
        assert!(cache.artist("missing").is_none());
    }

    #[test]
    fn artist_name_index_follows_appends_and_preserves_ascii_matching() {
        let mut cache = CatalogCache::default();
        assert!(cache.artist_by_name("Écho").is_none());
        let mut artist = crate::sample_library().default_artist().clone();
        artist.name = "ÉCHO".into();
        cache.upsert_artist(artist.clone(), false);
        let mut alias = artist.clone();
        alias.id.push('!');
        cache.upsert_artist(alias, false);
        assert_eq!(cache.artist_by_name("Écho").unwrap().id, artist.id);
        assert!(cache.artist_by_name("écho").is_none());
    }

    #[test]
    fn late_album_pages_keep_first_edition_precedence() {
        let mut album = crate::sample_library().default_collection().clone();
        album.kind = CollectionKind::Album;
        let mut track = album.tracks.remove(0);
        track.album_id = None;
        track.album = album.title.clone();
        album.tracks.clear();
        let mut cache = CatalogCache::default();
        cache.upsert_collection(album.clone(), false);
        assert!(cache.album_for_track(&track).is_none());
        let mut later = album.clone();
        later.id.push('!');
        later.tracks.push(track.clone());
        cache.upsert_collection(later.clone(), false);
        assert!(cache.album_tracks.get().is_some());
        assert_eq!(cache.album_for_track(&track).unwrap().id, later.id);
        let mut alternate = track.clone();
        alternate.id.push('!');
        cache.append_collection_tracks(&album.id, vec![alternate]);
        assert_eq!(cache.album_for_track(&track).unwrap().id, album.id);
        cache.append_collection_tracks(&album.id, vec![track.clone()]);
        track.album.clear();
        assert_eq!(cache.album_for_track(&track).unwrap().id, album.id);
        assert_eq!(
            cache.album_tracks.get().unwrap().by_album_title[&album.title],
            [0, 1]
        );
    }

    #[test]
    fn album_lookup_preserves_explicit_and_first_fallback_matches() {
        let sample = crate::sample_library();
        let mut album = sample.default_collection().clone();
        album.kind = CollectionKind::Album;
        album.title = "Album".into();
        album.tracks.truncate(1);
        let mut track = album.tracks[0].clone();
        track.album = album.title.clone();
        track.album_id = Some("explicit".into());

        let mut earlier = album.clone();
        earlier.id = "earlier".into();
        earlier.tracks[0].id = "other song ID".into();
        let mut explicit = album.clone();
        explicit.id = "explicit".into();
        explicit.tracks.clear();
        let mut playlist = album.clone();
        playlist.kind = CollectionKind::Playlist;
        playlist.id = "playlist".into();
        let mut cache = CatalogCache::new(
            vec![
                playlist,
                earlier.clone(),
                album.clone(),
                album.clone(),
                explicit,
            ],
            vec![],
            HashMap::new(),
        );

        assert_eq!(cache.album_for_track(&track).unwrap().id, "explicit");
        assert!(cache.album_tracks.get().is_none());
        track.album_id = Some("playlist".into());
        assert_eq!(cache.album_for_track(&track).unwrap().id, "earlier");
        track.artist.push('!');
        assert!(std::ptr::eq(
            cache.album_for_track(&track).unwrap(),
            &cache.collections()[2]
        ));
        track.artist.pop();
        track.album.make_ascii_lowercase();
        assert_eq!(cache.album_for_track(&track).unwrap().id, album.id);
        track.album = earlier.title.clone();

        cache.upsert_collection(earlier.clone(), false);
        cache.collection_tracks_mut("playlist").unwrap().clear();
        assert!(cache.album_tracks.get().is_some());
        earlier.title = "Renamed".into();
        cache.upsert_collection(earlier, true);
        assert!(cache.album_tracks.get().is_none());
        assert_eq!(cache.album_for_track(&track).unwrap().id, album.id);
        cache.collection_tracks_mut(&album.id).unwrap().clear();
        assert!(std::ptr::eq(
            cache.album_for_track(&track).unwrap(),
            &cache.collections()[3]
        ));
        cache
            .matching_collection_tracks_mut(|item| item.id == album.id && !item.tracks.is_empty())
            .unwrap()
            .clear();
        assert!(cache.album_for_track(&track).is_none());
        album.id = "appended".into();
        cache.upsert_collection(album.clone(), false);
        assert_eq!(cache.album_for_track(&track).unwrap().id, "appended");
        album.subtitle = "Updated album credit".into();
        cache.upsert_collection(album.clone(), true);
        assert!(cache.album_tracks.get().is_some());
        album.kind = CollectionKind::Playlist;
        cache.upsert_collection(album.clone(), true);
        assert!(cache.album_for_track(&track).is_none());
        album.kind = CollectionKind::Album;
        cache.upsert_collection(album, true);
        assert_eq!(cache.album_for_track(&track).unwrap().id, "appended");
    }
}
