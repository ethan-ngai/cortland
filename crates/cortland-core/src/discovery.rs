use crate::{Artist, Collection, Track};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum DiscoveryPage {
    Home,
    New,
    Radio,
    MadeForYou,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum DiscoveryLayout {
    Covers,
    Portrait,
    Feature,
    Stations,
    Rows,
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoverySection {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub recommendation: Option<RecommendationSubject>,
    pub layout: DiscoveryLayout,
    pub url: Option<String>,
    pub items: Vec<DiscoveryItem>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub enum RecommendationKind {
    Album,
    Artist,
}

#[derive(Debug, Clone, Serialize)]
pub struct RecommendationSubject {
    pub kind: RecommendationKind,
    pub id: String,
    pub artwork_id: String,
    pub name: String,
    pub artwork_url: Option<String>,
}

impl From<&Collection> for RecommendationSubject {
    fn from(album: &Collection) -> Self {
        Self {
            kind: RecommendationKind::Album,
            id: album.id.clone(),
            artwork_id: album.id.clone(),
            name: album.title.clone(),
            artwork_url: album.artwork_url.clone(),
        }
    }
}

impl From<&Artist> for RecommendationSubject {
    fn from(artist: &Artist) -> Self {
        Self {
            kind: RecommendationKind::Artist,
            id: artist.id.clone(),
            artwork_id: artist.portrait_id.clone(),
            name: artist.name.clone(),
            artwork_url: artist.artwork_url.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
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
    Station {
        link: DiscoveryLink,
        feature: Option<DiscoveryFeature>,
    },
    External {
        link: DiscoveryLink,
        feature: Option<DiscoveryFeature>,
    },
}

#[derive(Debug, Clone, Serialize)]
pub struct DiscoveryFeature {
    pub heading: Option<String>,
    pub description: Option<String>,
    pub artwork_url: Option<String>,
}

#[derive(Debug, Default, Clone, Serialize)]
pub struct DiscoveryMix {
    pub description: Option<String>,
    pub artwork_url: Option<String>,
    #[serde(skip_serializing)]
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

pub enum StationStart {
    Tracks(Vec<crate::Track>),
    Broadcast(String),
    ProtectedStream,
}

#[derive(Debug, Default, Serialize)]
pub struct DiscoveryFeed {
    pub sections: Vec<DiscoverySection>,
    pub account_required: bool,
    pub incomplete: bool,
}
