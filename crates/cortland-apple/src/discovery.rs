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

type Preview<'a> = Option<&'a mut dyn FnMut(Vec<DiscoverySection>)>;

fn publish_prefix(preview: &mut Preview<'_>, sections: &[DiscoverySection]) {
    if !sections.is_empty()
        && let Some(publish) = preview.take()
    {
        publish(sections.to_vec());
    }
}

impl AppleCatalog {
    pub(crate) fn warm_discovery(&self, page: DiscoveryPage) -> CoreResult<()> {
        match page {
            DiscoveryPage::Home | DiscoveryPage::MadeForYou => {
                if let Some(token) = self.tokens.media_user_token()? {
                    self.recommendation_page(&token)?;
                }
            }
            DiscoveryPage::New => {
                self.editorial_document("new")?;
            }
            DiscoveryPage::Radio => {
                self.editorial_document("radio")?;
            }
        }
        Ok(())
    }

    fn recommendation_page(&self, token: &str) -> CoreResult<Page> {
        self.discovery_account(&["recommendations"], &[], token)
    }

    pub(crate) fn discovery_feed(
        &self,
        page: DiscoveryPage,
        mut preview: Preview<'_>,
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
                let songs = scope.spawn(|| {
                    self.history_shelf(
                        token,
                        &["recent", "played", "tracks"],
                        &[
                            (
                                "types",
                                "songs,library-songs,music-videos,library-music-videos",
                            ),
                            ("include[library-songs]", crate::catalog::LIBRARY_SONG_LINKS),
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
                let recent = scope.spawn(|| {
                    self.history_shelf(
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
                    )
                });
                let recommendations = self.recommendations(token, false, &mut preview);
                let recent = recent.join().unwrap();
                if let Ok(sections) = &recent {
                    publish_prefix(&mut preview, sections);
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
                let charts = scope.spawn(|| self.discovery_charts(true));
                let editorial = self.discovery_web("new");
                if !charts.is_finished()
                    && let Ok(sections) = &editorial
                {
                    publish_prefix(&mut preview, sections);
                }
                let charts = charts.join().unwrap();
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
                let genres = scope.spawn(|| self.station_genres());
                let personal = token.as_deref().map(|token| {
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
                    (scope.spawn(|| self.personal_station(token)), recent)
                });
                let live = self
                    .discovery_web("radio")
                    .or_else(|_| self.live_stations());
                if (!genres.is_finished()
                    || personal.as_ref().is_some_and(|(station, recent)| {
                        !station.is_finished() || !recent.is_finished()
                    }))
                    && let Ok(sections) = &live
                {
                    publish_prefix(&mut preview, sections);
                }
                let mut requests = vec![live];
                if let Some((station, recent)) = personal {
                    requests.push(station.join().unwrap());
                    requests.push(recent.join().unwrap());
                }
                requests.push(genres.join().unwrap());
                requests
            }
            DiscoveryPage::MadeForYou => {
                let Some(token) = token.as_deref() else {
                    account_required = true;
                    return Vec::new();
                };
                let personal = scope.spawn(|| self.personal_station(token));
                let replay = scope.spawn(|| {
                    let result = self.discovery_account(
                        &["music-summaries"],
                        &[
                            ("filter[year]", "latest"),
                            ("views", "top-songs,top-albums,top-artists"),
                        ],
                        token,
                    );
                    match result {
                        Ok(mut page) => {
                            resolve_replay_songs(&mut page, |ids| {
                                self.discovery_catalog(&["songs"], &[("ids", ids)], None)
                            })?;
                            Ok(replay_sections(&page))
                        }
                        // Replay eligibility and access are independent of recommendations.
                        Err(error) if !error.can_retry_read() => Ok(Vec::new()),
                        Err(error) => Err(error),
                    }
                });
                vec![
                    self.recommendations(token, true, &mut preview),
                    personal.join().unwrap(),
                    replay.join().unwrap(),
                ]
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

    fn recommendations(
        &self,
        token: &str,
        mixes_only: bool,
        preview: &mut Preview<'_>,
    ) -> Sections {
        let page = self.recommendation_page(token)?;
        // Only the first shelf is guaranteed to precede Recently Played. Its
        // items are actionable before the optional title links and mix art arrive.
        if preview.is_some() {
            let first = recommendation_sections(&page, mixes_only, &HashMap::new(), 1);
            if !first.is_empty()
                && let Some(publish) = preview.take()
            {
                publish(first);
            }
        }
        let mix_ids: HashSet<String> = page
            .data
            .iter()
            .flat_map(|rec| rec.related("contents"))
            .filter(|item| {
                item.kind == "playlists" && item.attributes.playlist_type == "personal-mix"
            })
            .map(|item| item.id.clone())
            .collect();
        let (subjects, mix_page) = std::thread::scope(|scope| {
            let mix_worker = (!mix_ids.is_empty()).then(|| {
                let ids = mix_ids.iter().cloned().collect::<Vec<_>>().join(",");
                scope.spawn(move || self.mix_card_resources(token, &ids).ok())
            });
            let subjects = if mixes_only {
                HashMap::new()
            } else {
                self.recommendation_subjects(&page)
            };
            let mix_page = mix_worker.and_then(|worker| worker.join().ok().flatten());
            (subjects, mix_page)
        });
        let mut sections = recommendation_sections(&page, mixes_only, &subjects, usize::MAX);
        if let Some(page) = mix_page {
            apply_mix_card_resources(&mut sections, page);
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
        if ids.is_empty() {
            return HashMap::new();
        }
        let Ok(catalog) = self.catalog_url(&[]) else {
            return HashMap::new();
        };
        let batches: Vec<String> = ids.chunks(10).map(|batch| batch.join(",")).collect();
        let fetch_batch = |ids: &str| {
            // Titles provide a catalog ID without its resource type.
            let mut url = catalog.clone();
            url.query_pairs_mut()
                .extend_pairs([("ids[albums]", ids), ("ids[artists]", ids)]);
            self.request_with_timeout::<Page>(&url, None, Some(Duration::from_secs(2)))
                .ok()
                .map(|page| {
                    page.resolve_resources()
                        .data
                        .into_iter()
                        .map(|resource| (resource.id.clone(), resource))
                        .collect::<Vec<_>>()
                })
                .unwrap_or_default()
        };
        if batches.len() == 1 {
            return fetch_batch(&batches[0]).into_iter().collect();
        }
        std::thread::scope(|scope| {
            let workers: Vec<_> = batches
                .iter()
                .map(|ids| scope.spawn(|| fetch_batch(ids)))
                .collect();
            let mut subjects = HashMap::new();
            for worker in workers {
                if let Ok(entries) = worker.join() {
                    subjects.extend(entries);
                }
            }
            subjects
        })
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
    page: &Page,
    mixes_only: bool,
    subjects: &HashMap<String, Resource>,
    limit: usize,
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
                if sections.len() == limit {
                    break;
                }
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

// Song summaries may contain only an ID and href. Keep the original rank
// even when the storefront omits a song or returns a different order.
fn resolve_replay_songs(
    page: &mut Page,
    mut fetch: impl FnMut(&str) -> CoreResult<Page>,
) -> CoreResult<()> {
    let Some(view) = page
        .data
        .first_mut()
        .and_then(|s| s.views.get_mut("top-songs"))
    else {
        return Ok(());
    };
    for batch in view.data.chunks_mut(25) {
        let missing: Vec<_> = batch
            .iter_mut()
            .filter_map(|rank| rank.relationships.get_mut("song")?.data.first_mut())
            .filter(|song| {
                song.kind == "songs"
                    && song.attributes.name.is_empty()
                    && !song.id.is_empty()
                    && song.id.bytes().all(|b| b.is_ascii_digit())
            })
            .collect();
        if missing.is_empty() {
            continue;
        }
        let ids = missing
            .iter()
            .map(|s| s.id.as_str())
            .collect::<Vec<_>>()
            .join(",");
        let mut songs: HashMap<_, _> = fetch(&ids)?
            .resolve_resources()
            .data
            .into_iter()
            .filter(|s| s.kind == "songs")
            .map(|s| (s.id.clone(), s))
            .collect();
        for song in missing {
            if let Some(full) = songs.remove(&song.id) {
                *song = full;
            }
        }
    }
    Ok(())
}

fn replay_sections(page: &Page) -> Vec<DiscoverySection> {
    let Some(summary) = page.data.first() else {
        return Vec::new();
    };
    [
        (
            "top-songs",
            "song",
            "Replay • Top Songs",
            DiscoveryLayout::Covers,
        ),
        (
            "top-albums",
            "album",
            "Replay • Top Albums",
            DiscoveryLayout::Covers,
        ),
        (
            "top-artists",
            "artist",
            "Replay • Top Artists",
            DiscoveryLayout::Portrait,
        ),
    ]
    .into_iter()
    .filter_map(|(key, relation, title, layout)| {
        let view = summary.views.get(key)?;
        let ranked = view
            .data
            .iter()
            .filter_map(|period| period.relationships.get(relation)?.data.first());
        section(format!("replay-{key}"), title, None, layout, ranked)
    })
    .collect()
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
    fn replay_keeps_rank_order_and_omits_missing_or_empty_views() {
        assert!(replay_sections(&Page::default()).is_empty());
        let mut page: Page = serde_json::from_value(serde_json::json!({
            "data": [{"id": "latest", "type": "music-summaries", "views": {
                "top-songs": {"data": [
                    {"id": "rank", "type": "song-period-summaries", "relationships": {"song": {"data": [{"id": "99", "type": "songs"}]}}},
                    {"id": "rank", "type": "song-period-summaries", "relationships": {"song": {"data": [{"id": "2", "type": "songs"}]}}},
                    {"id": "rank", "type": "song-period-summaries", "relationships": {"song": {"data": [{"id": "99", "type": "songs"}]}}}
                ]},
                "top-artists": {"data": []}
            }}]
        }))
        .unwrap();
        resolve_replay_songs(&mut page, |ids| {
            assert_eq!(ids, "99,2,99");
            Ok(serde_json::from_value(serde_json::json!({"data": [
                {"id": "2", "type": "songs", "attributes": {"name": "Second"}},
                {"id": "99", "type": "songs", "attributes": {"name": "First"}}
            ]}))
            .unwrap())
        })
        .unwrap();
        let sections = replay_sections(&page);
        assert_eq!(sections.len(), 1);
        assert_eq!(sections[0].id, "replay-top-songs");
        assert!(
            matches!(&sections[0].items[..], [DiscoveryItem::Song(a), DiscoveryItem::Song(b)] if a.id == "99" && b.id == "2")
        );
    }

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
    fn home_preview_keeps_the_first_playable_shelf_ahead_of_recent_history() {
        let page = |ids: &[&str]| -> Page {
            serde_json::from_value(serde_json::json!({
                "data": ids.iter().map(|id| serde_json::json!({
                    "id": id, "type": "personal-recommendation",
                    "relationships": { "contents": { "data": [{
                        "id": id, "type": "albums", "attributes": { "name": id }
                    }] } }
                })).collect::<Vec<_>>()
            }))
            .unwrap()
        };
        let recommendations = page(&["", "first", "second"]);
        let early = recommendation_sections(&recommendations, false, &HashMap::new(), 1);
        let mut final_sections =
            recommendation_sections(&recommendations, false, &HashMap::new(), usize::MAX);
        let mut recent = final_sections[0].clone();
        recent.id = RECENTLY_PLAYED_SECTION.into();
        final_sections.push(recent);
        order_home(&mut final_sections);
        assert_eq!(early.len(), 1);
        assert_eq!(early[0].id, "recommendation-first");
        assert_eq!(final_sections[0].id, early[0].id);
        assert_eq!(final_sections[1].id, RECENTLY_PLAYED_SECTION);
        assert_eq!(final_sections[2].id, "recommendation-second");
        let mut deliveries = Vec::new();
        let mut record = |sections| deliveries.push(sections);
        let mut preview: Preview<'_> = Some(&mut record);
        publish_prefix(&mut preview, &[]);
        publish_prefix(&mut preview, &early);
        publish_prefix(&mut preview, &final_sections);
        assert_eq!(deliveries.len(), 1);
        assert_eq!(deliveries[0].len(), 1);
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
        let sections = recommendation_sections(
            &page(),
            false,
            &HashMap::from([("42".into(), catalog)]),
            usize::MAX,
        );
        let subject = sections[0].recommendation.as_ref().unwrap();
        assert_eq!(subject.kind, RecommendationKind::Album);
        assert_eq!(subject.name, "The Seed");
        assert_eq!(subject.artwork_id, "42");
        assert!(subject.artwork_url.is_some());
        assert!(
            matches!(&sections[0].items[0], DiscoveryItem::Collection { collection, .. }
            if collection.id == "43")
        );
        let fallback = recommendation_sections(&page(), false, &HashMap::new(), usize::MAX);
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
        let home = recommendation_sections(&page(), false, &HashMap::new(), usize::MAX);
        assert_eq!(home[0].title, "Made for You");
        assert_eq!(home[0].items.len(), 2);
        let personal = recommendation_sections(&page(), true, &HashMap::new(), usize::MAX);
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
