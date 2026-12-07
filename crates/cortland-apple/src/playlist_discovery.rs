use super::{AppleCatalog, PLAYLIST_TRACK_OPTIONS, Page, Resource, Response};
use crate::wire::Chart;
use cortland_core::{Artist, CoreResult, Track};
use std::collections::{HashMap, HashSet};

impl AppleCatalog {
    pub(super) fn featured_playlist_artists(
        &self,
        catalog_playlist: Option<&str>,
        artist_ids: &[String],
    ) -> CoreResult<Vec<Artist>> {
        if let Some(id) = catalog_playlist {
            let url = self.catalog_url(&["playlists", id, "view", "featured-artists"])?;
            let token = if id.starts_with("pl.pm-") {
                self.tokens.media_user_token()?
            } else {
                None
            };
            if let Ok(page) = self.request::<Page>(&url, token.as_deref()) {
                let featured: Vec<_> = page
                    .resolve_resources()
                    .data
                    .iter()
                    .filter(|artist| artist.kind == "artists" && !artist.attributes.name.is_empty())
                    .map(Resource::artist)
                    .collect();
                if !featured.is_empty() {
                    return Ok(featured);
                }
            }
        }
        Ok(self
            .playlist_artists(artist_ids, "")?
            .iter()
            .map(Resource::artist)
            .collect())
    }

    pub(super) fn playlist_candidates(&self, artist_ids: &[String]) -> CoreResult<Vec<Track>> {
        let seeds: Vec<_> = artist_ids.iter().take(3).cloned().collect();
        let mut artists = self.playlist_artists(&seeds, "top-songs,similar-artists")?;
        let mut seen: HashSet<_> = artist_ids.iter().cloned().collect();
        let related: Vec<_> = artists
            .iter()
            .flat_map(|artist| {
                artist
                    .views
                    .get("similar-artists")
                    .into_iter()
                    .flat_map(|view| &view.data)
            })
            .filter(|artist| artist.kind == "artists" && seen.insert(artist.id.clone()))
            .take(3)
            .map(|artist| artist.id.clone())
            .collect();
        artists.extend(
            self.playlist_artists(&related, "top-songs")
                .unwrap_or_default(),
        );
        let mut songs: Vec<_> = artists
            .iter_mut()
            .filter_map(|artist| artist.views.remove("top-songs"))
            .map(|page| page.resolve_resources().data.into_iter())
            .collect();
        // Alternate artists so one artist's top songs don't fill the first page.
        let mut candidates = Vec::new();
        while songs.iter().any(|songs| songs.len() > 0) {
            candidates.extend(
                songs
                    .iter_mut()
                    .filter_map(Iterator::next)
                    .filter_map(suggestion),
            );
        }
        if !candidates.is_empty() {
            return Ok(candidates);
        }
        let mut url = self.catalog_url(&["charts"])?;
        url.query_pairs_mut()
            .append_pair("types", "songs")
            .append_pair("limit", "24")
            .extend_pairs(PLAYLIST_TRACK_OPTIONS.iter().copied());
        let response: Response<HashMap<String, Vec<Chart>>> = self.request(&url, None)?;
        Ok(response
            .results
            .into_values()
            .flatten()
            .flat_map(|chart| chart.data)
            .filter_map(suggestion)
            .collect())
    }

    fn playlist_artists(&self, ids: &[String], views: &str) -> CoreResult<Vec<Resource>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let mut url = self.catalog_url(&["artists"])?;
        url.query_pairs_mut().append_pair("ids", &ids.join(","));
        if !views.is_empty() {
            url.query_pairs_mut()
                .append_pair("views", views)
                .extend_pairs(PLAYLIST_TRACK_OPTIONS.iter().copied());
        }
        let page: Page = self.request(&url, None)?;
        let mut artists: HashMap<_, _> = page
            .resolve_resources()
            .data
            .into_iter()
            .filter(|artist| !artist.attributes.name.is_empty())
            .map(|artist| (artist.id.clone(), artist))
            .collect();
        Ok(ids.iter().filter_map(|id| artists.remove(id)).collect())
    }
}

fn suggestion(resource: Resource) -> Option<Track> {
    (resource.kind == "songs" && !resource.id.is_empty() && !resource.attributes.name.is_empty())
        .then(|| resource.track())
}
