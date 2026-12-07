use crate::{Artist, Collection, Track};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiscoveryPage {
    Home,
    New,
    Radio,
    MadeForYou,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiscoveryLayout {
    Covers,
    Portrait,
    Feature,
    Stations,
    Rows,
}

#[derive(Debug)]
pub struct DiscoverySection {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub layout: DiscoveryLayout,
    pub url: Option<String>,
    pub items: Vec<DiscoveryItem>,
}

#[derive(Debug)]
pub enum DiscoveryItem {
    Collection {
        collection: Collection,
        personal: bool,
        feature: Option<DiscoveryFeature>,
        mix: Option<DiscoveryMix>,
    },
    Artist(Artist),
    Song(Track),
    MusicVideo(DiscoveryLink),
    External(DiscoveryLink),
}

#[derive(Debug)]
pub struct DiscoveryFeature {
    pub heading: Option<String>,
    pub description: Option<String>,
    pub artwork_url: Option<String>,
}

#[derive(Debug, Default)]
pub struct DiscoveryMix {
    pub description: Option<String>,
    pub artwork_url: Option<String>,
    pub motion_url: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DiscoveryLink {
    pub id: String,
    pub title: String,
    pub subtitle: Option<String>,
    pub artwork_url: Option<String>,
    pub url: String,
}

#[derive(Debug, Default)]
pub struct DiscoveryFeed {
    pub sections: Vec<DiscoverySection>,
    pub account_required: bool,
    pub incomplete: bool,
}
