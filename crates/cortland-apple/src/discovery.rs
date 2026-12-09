use crate::{
    AppleCatalog,
    catalog::{API, WEB_API_HOST},
    wire::{Chart, Page, Resource, Response},
};
use cortland_core::{
    CoreError, CoreResult, DiscoveryFeed, DiscoveryItem, DiscoveryLayout, DiscoveryMix,
    DiscoveryPage, DiscoverySection, RecommendationKind, RecommendationSubject,
};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    time::Duration,
};
use url::Url;

#[path = "discovery_web.rs"]
mod web;

type Sections = CoreResult<Vec<DiscoverySection>>;
const RECENTLY_PLAYED_SECTION: &str = "recent";

fn order_home(sections: &mut Vec<DiscoverySection>) {
    if let Some(index) = sections
        .iter()
        .position(|section| section.id == RECENTLY_PLAYED_SECTION)
        && index > 1
    {
        let recent = sections.remove(index);
        sections.insert(1, recent);
    }
}

impl AppleCatalog {
    pub(crate) fn discovery_feed(
        &self,
        page: DiscoveryPage,
        preview: Option<&mut dyn FnMut(Vec<DiscoverySection>)>,
    ) -> CoreResult<DiscoveryFeed> {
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
                let heavy = scope.spawn(|| {
                    self.history_shelf(
                        token,
                        &["history", "heavy-rotation"],
                        &[],
                        ("rotation", "Heavy Rotation", DiscoveryLayout::Covers),
                    )
                });
                let recent = self.history_shelf(
                    token,
                    &["recent", "played"],
                    &[
                        // Apple rejects the documented curators type on this endpoint.
                        (
                            "types",
                            "albums,library-albums,playlists,library-playlists,artists,stations",
                        ),
                        ("include[library-albums]", "catalog"),
                    ],
                    (
                        RECENTLY_PLAYED_SECTION,
                        "Recently Played",
                        DiscoveryLayout::Covers,
                    ),
                );
                let recommendations = recommendations.join().unwrap();
                if let Some(preview) = preview
                    && !(songs.is_finished() && heavy.is_finished() && popular.is_finished())
                {
                    // Later shelves cannot precede either of these responses.
                    let mut sections = [&recommendations, &recent]
                        .into_iter()
                        .filter_map(|result| result.as_ref().ok())
                        .flatten()
                        .cloned()
                        .collect::<Vec<_>>();
                    order_home(&mut sections);
                    if !sections.is_empty() {
                        preview(sections);
                    }
                }
                vec![
                    recommendations,
                    recent,
                    songs.join().unwrap(),
                    heavy.join().unwrap(),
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
        if feed.sections.is_empty()
            && let Some(error) = failure
        {
            return Err(error);
        }
        feed.incomplete = failure.is_some();
        if page == DiscoveryPage::Home {
            order_home(&mut feed.sections);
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
        let subjects = if mixes_only {
            HashMap::new()
        } else {
            self.recommendation_subjects(&page)
        };
        let mut sections = recommendation_sections(page, mixes_only, &subjects);
        let mixes: HashSet<_> = sections
            .iter()
            .flat_map(|section| &section.items)
            .filter_map(|item| match item {
                DiscoveryItem::Collection {
                    collection,
                    mix: Some(_),
                    ..
                } => Some(collection.id.as_str()),
                _ => None,
            })
            .collect();
        if !mixes.is_empty() {
            let ids = mixes.into_iter().collect::<Vec<_>>().join(",");
            if let Ok(page) = self.mix_card_resources(token, &ids) {
                apply_mix_card_resources(&mut sections, page);
            }
        }
        Ok(sections)
    }

    fn recommendation_subjects(&self, page: &Page) -> HashMap<String, Resource> {
        let ids: Vec<_> = page
            .data
            .iter()
            .filter_map(recommendation_subject_id)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
        let mut subjects = HashMap::new();
        let Ok(catalog) = self.catalog_url(&[]) else {
            return subjects;
        };
        for batch in ids.chunks(10) {
            let ids = batch.join(",");
            // Titles provide a catalog ID without its resource type.
            let mut url = catalog.clone();
            url.query_pairs_mut()
                .extend_pairs([("ids[albums]", &ids), ("ids[artists]", &ids)]);
            if let Ok(page) =
                self.request_with_timeout::<Page>(&url, None, Some(Duration::from_secs(2)))
            {
                subjects.extend(
                    page.resolve_resources()
                        .data
                        .into_iter()
                        .map(|resource| (resource.id.clone(), resource)),
                );
            }
        }
        subjects
    }

    fn mix_card_resources(&self, token: &str, ids: &str) -> CoreResult<Page> {
        let mut url = self.catalog_url(&["playlists"])?;
        // AMP supplies the portrait motion variants for personalized mixes.
        url.set_host(Some(WEB_API_HOST)).unwrap();
        url.query_pairs_mut().extend_pairs([
            ("ids", ids),
            ("extend", "editorialVideo"),
            ("views", "featured-artists"),
            ("omit[relationship]", "tracks"),
        ]);
        self.request_with_timeout(&url, Some(token), Some(Duration::from_secs(2)))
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
            .append_pair("relate[songs]", "albums")
            .append_pair("include[songs]", "artists");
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

fn apply_mix_card_resources(sections: &mut [DiscoverySection], page: Page) {
    let mixes: HashMap<_, _> = page
        .resolve_resources()
        .data
        .into_iter()
        .map(|mut playlist| {
            let motion = playlist
                .attributes
                .editorial_video
                .as_ref()
                .and_then(|video| video.portrait());
            let mix = DiscoveryMix {
                motion_url: motion.and_then(|motion| motion.url()),
                artwork_url: motion
                    .and_then(|motion| motion.preview_frame.as_ref())
                    .and_then(|photo| photo.rendition(480, Some("bb"))),
                description: playlist
                    .views
                    .remove("featured-artists")
                    .and_then(featured_artist_caption),
            };
            (playlist.id, mix)
        })
        .collect();
    for item in sections.iter_mut().flat_map(|section| &mut section.items) {
        if let DiscoveryItem::Collection {
            collection,
            mix: Some(mix),
            ..
        } = item
            && let Some(details) = mixes.get(&collection.id)
        {
            mix.description.clone_from(&details.description);
            mix.artwork_url.clone_from(&details.artwork_url);
            mix.motion_url.clone_from(&details.motion_url);
        }
    }
}

fn featured_artist_caption(page: Page) -> Option<String> {
    const LIMIT: usize = 6;
    let has_next = page.next.is_some();
    let page = page.resolve_resources();
    let mut seen = HashSet::new();
    let mut names: Vec<_> = page
        .data
        .iter()
        .filter_map(|artist| {
            let name = artist.attributes.name.trim();
            (!name.is_empty() && seen.insert(name)).then_some(name)
        })
        .take(LIMIT + 1)
        .collect();
    if names.is_empty() {
        return None;
    }
    if has_next || names.len() > LIMIT {
        names.truncate(LIMIT);
        Some(format!("{}, and more", names.join(", ")))
    } else {
        Some(names.join(", "))
    }
}

fn recommendation_subject_id(recommendation: &Resource) -> Option<&str> {
    let [id] = recommendation
        .attributes
        .title
        .as_ref()?
        .content_ids
        .as_slice()
    else {
        return None;
    };
    (recommendation.attributes.kind != "recently-played" && !id.is_empty()).then_some(id.as_str())
}

fn recommendation_subject(resource: &Resource) -> Option<RecommendationSubject> {
    let kind = match resource.kind.as_str() {
        "albums" => RecommendationKind::Album,
        "artists" => RecommendationKind::Artist,
        _ => return None,
    };
    let name = resource.attributes.name.trim();
    (!name.is_empty()).then(|| RecommendationSubject {
        kind,
        id: resource.id.clone(),
        artwork_id: resource.id.clone(),
        name: name.into(),
        artwork_url: resource.attributes.artwork_url(480),
    })
}

fn recommendation_sections(
    page: Page,
    mixes_only: bool,
    subjects: &HashMap<String, Resource>,
) -> Vec<DiscoverySection> {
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
            if let Some(mut section) = section(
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
                section.recommendation = recommendation_subject_id(recommendation)
                    .and_then(|id| subjects.get(id))
                    .and_then(recommendation_subject);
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
        recommendation: None,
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
                mix: (attributes.playlist_type == "personal-mix").then(DiscoveryMix::default),
            }
        }
        "artists" => DiscoveryItem::Artist(resource.artist()),
        "songs" | "library-songs" => DiscoveryItem::Song(resource.playable_track()?),
        "music-videos" | "library-music-videos" => {
            DiscoveryItem::MusicVideo(resource.music_video_link()?)
        }
        "stations" | "radio-shows" => DiscoveryItem::Station {
            link: resource.apple_music_link()?,
            feature: None,
        },
        "curators" => DiscoveryItem::External {
            link: resource.apple_music_link()?,
            feature: None,
        },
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
    fn recommendations_use_the_title_subject_instead_of_the_first_shelf_item() {
        let page = || {
            serde_json::from_value(serde_json::json!({
                "data": [{
                    "id": "recommendation",
                    "type": "personal-recommendation",
                    "attributes": {
                        "title": {
                            "contentIds": ["42"],
                            "stringForDisplay": "More Like The Seed"
                        }
                    },
                    "relationships": { "contents": { "data": [
                        { "id": "43", "type": "albums", "attributes": { "name": "Related Album" } }
                    ] } }
                }]
            }))
            .unwrap()
        };
        let catalog = serde_json::from_value(serde_json::json!({
            "id": "42",
            "type": "albums",
            "attributes": {
                "name": "The Seed",
                "artwork": { "url": "https://images.example/{w}x{h}bb.jpg" }
            }
        }))
        .unwrap();
        let sections =
            recommendation_sections(page(), false, &HashMap::from([("42".into(), catalog)]));
        let subject = sections[0].recommendation.as_ref().unwrap();
        assert_eq!(subject.kind, RecommendationKind::Album);
        assert_eq!(subject.name, "The Seed");
        assert_eq!(subject.artwork_id, "42");
        assert!(subject.artwork_url.is_some());
        assert!(
            matches!(&sections[0].items[0], DiscoveryItem::Collection { collection, .. }
            if collection.id == "43")
        );
        let fallback = recommendation_sections(page(), false, &HashMap::new());
        assert_eq!(fallback[0].title, "More Like The Seed");
        assert!(fallback[0].recommendation.is_none());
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
        let home = recommendation_sections(page(), false, &HashMap::new());
        assert_eq!(home[0].title, "Made for You");
        assert_eq!(home[0].items.len(), 2);
        let personal = recommendation_sections(page(), true, &HashMap::new());
        assert_eq!(personal[0].items.len(), 1);
        assert!(matches!(&personal[0].items[0], DiscoveryItem::Collection {
            personal: false, collection, mix: Some(_), ..
        } if collection.id == "pl.pm-mix"));

        let mut home = home;
        let details = serde_json::from_value(serde_json::json!({
            "data": [{
                "id": "pl.pm-mix",
                "type": "playlists",
                "attributes": {
                    "editorialVideo": {
                        "motionTallVideo3x4": {
                            "video": "https://mvod.itunes.apple.com/mix.m3u8",
                            "previewFrame": {
                                "url": "https://example.mzstatic.com/{w}x{h}bb.jpg",
                                "width": 2048,
                                "height": 2732
                            }
                        }
                    }
                },
                "views": {
                    "featured-artists": {
                        "data": [{
                            "id": "artist",
                            "type": "artists",
                            "attributes": { "name": "Featured Performer" }
                        }],
                        "next": "/more"
                    }
                }
            }]
        }))
        .unwrap();
        apply_mix_card_resources(&mut home, details);
        let DiscoveryItem::Collection { mix: Some(mix), .. } = &home[0].items[0] else {
            panic!("expected personal mix");
        };
        assert_eq!(
            mix.description.as_deref(),
            Some("Featured Performer, and more")
        );
        assert_eq!(
            mix.artwork_url.as_deref(),
            Some("https://example.mzstatic.com/480x640bb.jpg")
        );
        assert_eq!(
            mix.motion_url.as_deref(),
            Some("https://mvod.itunes.apple.com/mix.m3u8")
        );
    }
}
