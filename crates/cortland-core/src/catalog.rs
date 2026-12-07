use crate::{Artist, Collection, DiscoveryLink, LyricLine, Track};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Default)]
pub struct AccountProfile {
    pub name: String,
    pub avatar: Option<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct AlbumListing {
    pub album: Collection,
    pub explicit: bool,
}

#[derive(Debug, Default)]
pub struct AlbumDiscovery {
    pub other_versions: Vec<AlbumListing>,
    pub related_albums: Vec<AlbumListing>,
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
    Artist(Artist),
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
    pub collections: Vec<Collection>,
    pub artists: Vec<Artist>,
    pub lyrics_by_track: HashMap<String, Vec<LyricLine>>,
}

impl CatalogCache {
    pub fn collection(&self, id: &str) -> Option<&Collection> {
        self.collections
            .iter()
            .find(|collection| collection.id == id)
    }

    pub fn artist(&self, id: &str) -> Option<&Artist> {
        self.artists.iter().find(|artist| artist.id == id)
    }

    pub fn artist_by_name(&self, name: &str) -> Option<&Artist> {
        self.artists
            .iter()
            .find(|artist| artist.name.eq_ignore_ascii_case(name))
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
