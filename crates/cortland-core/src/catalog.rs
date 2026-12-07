use crate::{Artist, ArtworkPalette, Collection, LyricLine};
use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq)]
pub struct SidebarPin {
    pub collection_id: String,
    pub label: String,
    pub palette: ArtworkPalette,
}

#[derive(Debug, Clone, Default)]
pub struct CatalogCache {
    pub collections: Vec<Collection>,
    pub artists: Vec<Artist>,
    pub pins: Vec<SidebarPin>,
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
