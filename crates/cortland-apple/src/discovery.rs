use crate::{
    AppleCatalog,
    catalog::API,
    wire::{Chart, Page, Resource, Response},
};
use cortland_core::{
    CoreError, CoreResult, DiscoveryFeed, DiscoveryItem, DiscoveryLayout, DiscoveryPage,
    DiscoverySection,
};
use std::collections::{HashMap, HashSet};
use url::Url;

#[path = "discovery_web.rs"]
mod web;

type Sections = CoreResult<Vec<DiscoverySection>>;
const RECENTLY_PLAYED_SECTION: &str = "recent";

impl AppleCatalog {
    pub(crate) fn discovery_feed(&self, page: DiscoveryPage) -> CoreResult<DiscoveryFeed> {
        let mut account_required = false;
        let token = if page == DiscoveryPage::New {
            None
        } else {
            self.tokens.media_user_token()?
        };
        let requests = std::thread::scope(|scope| match page {
            DiscoveryPage::Home => {
                let popular = scope.spawn(|| self.discovery_charts(false));
                let Some(token) = token.as_deref() else {
                    account_required = true;
                    return vec![popular.join().unwrap()];
                };
                let recommendations = scope.spawn(|| self.recommendations(token, false));
                let recent = scope.spawn(|| {
                    self.history_shelf(
                        token,
                        &["recent", "played"],
                        &[
                            ("types", "albums,library-albums,playlists,library-playlists,artists,curators,stations"),
                            ("include[library-albums]", "catalog"),
                        ],
                        (RECENTLY_PLAYED_SECTION, "Recently Played", DiscoveryLayout::Covers),
                    )
                });
                let songs = scope.spawn(|| {
                    self.history_shelf(
                        token,
                        &["recent", "played", "tracks"],
                        &[
                            (
                                "types",
                                "songs,library-songs,music-videos,library-music-videos",
                            ),
                            ("include[library-songs]", "catalog"),
                            ("include[library-music-videos]", "catalog"),
                        ],
                        (
                            "recent-songs",
                            "Recently Played Songs",
                            DiscoveryLayout::Covers,
                        ),
                    )
                });
                let heavy = self.history_shelf(
                    token,
                    &["history", "heavy-rotation"],
                    &[("limit", "16")],
                    ("rotation", "Heavy Rotation", DiscoveryLayout::Covers),
                );
                vec![
                    recommendations.join().unwrap(),
                    recent.join().unwrap(),
                    songs.join().unwrap(),
                    heavy,
                    popular.join().unwrap(),
                ]
            }
            DiscoveryPage::New => {
                let editorial = scope.spawn(|| self.discovery_web("new"));
                let charts = self.discovery_charts(true);
                let editorial = editorial.join().unwrap();
                if editorial
                    .as_ref()
                    .is_ok_and(|sections| !sections.is_empty())
                {
                    vec![
                        editorial,
                        charts.map(|mut sections| {
                            sections.retain(|section| section.layout != DiscoveryLayout::Feature);
                            sections
                        }),
                    ]
                } else {
                    vec![charts]
                }
            }
            DiscoveryPage::Radio => {
                let live = scope.spawn(|| {
                    self.discovery_web("radio")
                        .or_else(|_| self.live_stations())
                });
                let genres = scope.spawn(|| self.station_genres());
                let mut personal = Vec::new();
                if let Some(token) = token.as_deref() {
                    let recent = scope.spawn(|| {
                        self.history_shelf(
                            token,
                            &["recent", "radio-stations"],
                            &[("limit", "10")],
                            (
                                "recent-stations",
                                "Recently Played Stations",
                                DiscoveryLayout::Rows,
                            ),
                        )
                    });
                    personal.push(self.personal_station(token));
                    personal.push(recent.join().unwrap());
                }
                let mut requests = vec![live.join().unwrap()];
                requests.append(&mut personal);
                requests.push(genres.join().unwrap());
                requests
            }
            DiscoveryPage::MadeForYou => {
                let Some(token) = token.as_deref() else {
                    account_required = true;
                    return Vec::new();
                };
                let personal = scope.spawn(|| self.personal_station(token));
                vec![self.recommendations(token, true), personal.join().unwrap()]
            }
        });
        let mut feed = DiscoveryFeed {
            account_required,
            ..DiscoveryFeed::default()
        };
        let mut failure = None;
        for request in requests {
            match request {
                Ok(sections) => feed.sections.extend(sections),
                Err(error) => {
                    feed.account_required |=
                        page != DiscoveryPage::New && matches!(&error, CoreError::AuthRequired(_));
                    failure.get_or_insert(error);
                }
            };
        }
        if page == DiscoveryPage::Home
            && let Some(lead) = feed
                .sections
                .iter()
                .position(|section| section.layout == DiscoveryLayout::Portrait)
            && let Some(recent) = feed
                .sections
                .iter()
                .position(|section| section.id == "recent")
            && recent > lead + 1
        {
            let section = feed.sections.remove(recent);
            feed.sections.insert(lead + 1, section);
        }
        if feed.sections.is_empty()
            && let Some(error) = failure
        {
            return Err(error);
        }
        feed.incomplete = failure.is_some();
        if page == DiscoveryPage::Home
            && let Some(index) = feed
                .sections
                .iter()
                .position(|section| section.id == RECENTLY_PLAYED_SECTION)
            && index > 1
        {
            let recent = feed.sections.remove(index);
            feed.sections.insert(1, recent);
        }
        Ok(feed)
    }

    fn discovery_catalog(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        token: Option<&str>,
    ) -> CoreResult<Page> {
        let mut url = self.catalog_url(path)?;
        url.query_pairs_mut().extend_pairs(query.iter().copied());
        self.request(&url, token)
    }

    fn discovery_account(
        &self,
        path: &[&str],
        query: &[(&str, &str)],
        token: &str,
    ) -> CoreResult<Page> {
        let mut url = Url::parse(API).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["v1", "me"])
            .extend(path);
        url.query_pairs_mut().extend_pairs(query.iter().copied());
        self.request(&url, Some(token))
    }

    fn recommendations(&self, token: &str, mixes_only: bool) -> Sections {
        let page = self.discovery_account(&["recommendations"], &[], token)?;
        Ok(recommendation_sections(page, mixes_only))
    }

    fn history_shelf(
        &self,
        token: &str,
        path: &[&str],
        query: &[(&str, &str)],
        (id, title, layout): (&str, &str, DiscoveryLayout),
    ) -> Sections {
        let page = self.discovery_account(path, query, token)?;
        Ok(section(id, title, None, layout, page.data.iter())
            .into_iter()
            .collect())
    }

    fn discovery_charts(&self, feature: bool) -> Sections {
        let mut url = self.catalog_url(&["charts"])?;
        url.query_pairs_mut()
            .append_pair(
                "types",
                if feature {
                    "albums,songs,playlists,music-videos"
                } else {
                    "albums"
                },
            )
            .append_pair("limit", "20")
            .append_pair("relate[songs]", "albums,artists");
        let response: Response<HashMap<String, Vec<Chart>>> = self.request(&url, None)?;
        let mut sections = Vec::new();
        if feature && let Some(albums) = response.results.get("albums") {
            // Chart releases with Apple editorial notes supply Cortland's spotlight.
            let mut editorial: Vec<_> = albums
                .iter()
                .flat_map(|chart| &chart.data)
                .filter(|item| item.attributes.editorial_summary().is_some())
                .map(|item| (item.collection(Vec::new()).release_date, item))
                .collect();
            editorial.sort_by(|left, right| right.0.cmp(&left.0));
            sections.extend(section(
                "spotlight",
                "From the Charts",
                None,
                DiscoveryLayout::Feature,
                editorial.into_iter().take(4).map(|(_, item)| item),
            ));
        }
        for kind in ["albums", "songs", "playlists", "music-videos"] {
            if let Some(charts) = response.results.get(kind) {
                for chart in charts {
                    sections.extend(section(
                        format!("{kind}-{}", chart.chart),
                        chart.name.clone(),
                        None,
                        if feature {
                            DiscoveryLayout::Covers
                        } else {
                            DiscoveryLayout::Portrait
                        },
                        chart.data.iter(),
                    ));
                }
            }
        }
        Ok(sections)
    }

    fn live_stations(&self) -> Sections {
        let page = self.discovery_catalog(
            &["stations"],
            &[("filter[featured]", "apple-music-live-radio")],
            None,
        )?;
        Ok(section(
            "live",
            "Live Radio",
            None,
            DiscoveryLayout::Stations,
            page.data.iter(),
        )
        .into_iter()
        .collect())
    }

    fn personal_station(&self, token: &str) -> Sections {
        let page = self.discovery_catalog(
            &["stations"],
            &[("filter[identity]", "personal")],
            Some(token),
        )?;
        Ok(section(
            "personal-station",
            "Your Station",
            None,
            DiscoveryLayout::Stations,
            page.data.iter(),
        )
        .into_iter()
        .collect())
    }

    fn station_genres(&self) -> Sections {
        let page = self.discovery_catalog(&["station-genres"], &[("include", "stations")], None)?;
        Ok(page
            .data
            .iter()
            .filter_map(|genre| {
                section(
                    format!("stations-{}", genre.id),
                    genre.attributes.name.clone(),
                    None,
                    DiscoveryLayout::Stations,
                    genre.related("stations"),
                )
            })
            .collect())
    }
}

fn recommendation_sections(page: Page, mixes_only: bool) -> Vec<DiscoverySection> {
    let mut sections = Vec::new();
    let mut mixes = Vec::new();
    let mut portrait = true;
    for recommendation in &page.data {
        let contents = recommendation.related("contents");
        if mixes_only {
            mixes.extend(
                contents.filter(|resource| resource.attributes.playlist_type == "personal-mix"),
            );
        } else if recommendation.attributes.kind != "recently-played" {
            let attributes = &recommendation.attributes;
            let title = attributes
                .title
                .as_ref()
                .filter(|title| !title.string.is_empty())
                .map_or_else(
                    || "Recommended for You".into(),
                    |title| title.string.clone(),
                );
            if let Some(section) = section(
                format!("recommendation-{}", recommendation.id),
                title,
                attributes
                    .reason
                    .as_ref()
                    .map(|reason| reason.string.clone()),
                if portrait {
                    DiscoveryLayout::Portrait
                } else {
                    DiscoveryLayout::Covers
                },
                contents,
            ) {
                portrait = false;
                sections.push(section);
            }
        }
    }
    if mixes_only {
        sections.extend(section(
            "mixes",
            "Personal Mixes",
            None,
            DiscoveryLayout::Portrait,
            mixes,
        ));
    }
    sections
}

fn section<'a>(
    id: impl Into<String>,
    title: impl Into<String>,
    detail: Option<String>,
    layout: DiscoveryLayout,
    resources: impl IntoIterator<Item = &'a Resource>,
) -> Option<DiscoverySection> {
    let mut seen = HashSet::new();
    let items: Vec<_> = resources
        .into_iter()
        .filter(|resource| seen.insert((&resource.kind, &resource.id)))
        .filter_map(discovery_item)
        .collect();
    (!items.is_empty()).then(|| DiscoverySection {
        id: id.into(),
        title: title.into(),
        detail: detail.filter(|text| !text.trim().is_empty()),
        layout,
        url: None,
        items,
    })
}

fn discovery_item(resource: &Resource) -> Option<DiscoveryItem> {
    let attributes = &resource.attributes;
    if attributes.name.trim().is_empty() {
        return None;
    }
    Some(match resource.kind.as_str() {
        "albums" | "library-albums" | "playlists" | "library-playlists" => {
            DiscoveryItem::Collection {
                collection: resource.collection(Vec::new()),
                personal: resource.kind == "library-playlists",
                feature: None,
            }
        }
        "artists" => DiscoveryItem::Artist(resource.artist()),
        "songs" | "library-songs" => DiscoveryItem::Song(resource.playable_track()?),
        "music-videos" | "library-music-videos" => {
            DiscoveryItem::MusicVideo(resource.music_video_link()?)
        }
        "stations" | "curators" | "radio-shows" => {
            DiscoveryItem::External(resource.apple_music_link()?)
        }
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn history_keeps_songs_and_landscape_music_videos_in_order() {
        let video = serde_json::json!({
            "id": "42", "type": "music-videos", "attributes": {
                "name": "Video", "artistName": "Artist",
                "url": "https://music.apple.com/us/music-video/video/42",
                "artwork": { "url": "https://images.example/{w}x{h}mv.jpg" }
            }
        });
        let history: crate::wire::Page = serde_json::from_value(serde_json::json!({
            "data": [
                { "id": "41", "type": "songs", "attributes": { "name": "Song" } },
                video.clone(),
                {
                    "id": "i.video", "type": "library-music-videos",
                    "attributes": { "name": "Video" },
                    "relationships": { "catalog": { "data": [video] } }
                }
            ]
        }))
        .unwrap();
        let shelf = section(
            "recent",
            "Recent",
            None,
            DiscoveryLayout::Covers,
            &history.data,
        )
        .unwrap();
        let [
            DiscoveryItem::Song(_),
            DiscoveryItem::MusicVideo(video),
            DiscoveryItem::MusicVideo(library_video),
        ] = shelf.items.as_slice()
        else {
            panic!("expected a song and two video appearances");
        };
        assert_eq!(video, library_video);
        assert_eq!(
            video.artwork_url.as_deref(),
            Some("https://images.example/576x324mv.jpg")
        );
    }

    #[test]
    fn recommendations_keep_localized_titles_and_catalog_mix_identity() {
        let page = || {
            serde_json::from_value(serde_json::json!({
            "data": [{
                "id": "recommendation",
                "type": "personal-recommendation",
                "attributes": {
                    "title": { "stringForDisplay": "Made for You" },
                    "kind": "music-recommendations"
                },
                "relationships": {
                    "contents": { "data": [
                        { "id": "pl.pm-mix", "type": "playlists", "attributes": {
                            "name": "Your Mix", "playlistType": "personal-mix"
                        } },
                        { "id": "album", "type": "albums", "attributes": { "name": "An Album" } }
                    ] }
                }
            }]
        })).unwrap()
        };
        let home = recommendation_sections(page(), false);
        assert_eq!(home[0].title, "Made for You");
        assert_eq!(home[0].items.len(), 2);
        let personal = recommendation_sections(page(), true);
        assert_eq!(personal[0].items.len(), 1);
        assert!(matches!(&personal[0].items[0], DiscoveryItem::Collection {
            personal: false, collection, ..
        } if collection.id == "pl.pm-mix"));
    }
}
