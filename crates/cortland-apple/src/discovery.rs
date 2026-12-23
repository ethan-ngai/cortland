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
    sync::mpsc,
    time::Duration,
};
use url::Url;

#[path = "discovery_web.rs"]
mod web;

type Sections = CoreResult<Vec<DiscoverySection>>;

type Preview<'a> = Option<&'a mut dyn FnMut(Vec<DiscoverySection>)>;

/// Reports the first shelf of a request before the rest of its answer is ready.
type Lead<'a> = &'a dyn Fn(Vec<DiscoverySection>);
type Load<'a> = Box<dyn FnOnce(Lead<'_>) -> Sections + Send + 'a>;

enum Arrival {
    Lead(Vec<DiscoverySection>),
    Answer(usize, Sections),
}

/// Runs a page's requests together. Shelves publish as soon as everything before
/// them has settled, so a slow request holds back only the shelves that follow it.
fn load_sections(
    page: DiscoveryPage,
    loads: Vec<Load<'_>>,
    mut preview: Preview<'_>,
) -> Vec<Sections> {
    std::thread::scope(|scope| {
        let (sender, arrivals) = mpsc::channel();
        let mut answers: Vec<_> = loads.iter().map(|_| None).collect();
        for (index, load) in loads.into_iter().enumerate() {
            let sender = sender.clone();
            scope.spawn(move || {
                let answer = load(&|lead| {
                    let _ = sender.send(Arrival::Lead(lead));
                });
                let _ = sender.send(Arrival::Answer(index, answer));
            });
        }
        drop(sender);
        let mut lead = Vec::new();
        let mut published = 0;
        for arrival in arrivals {
            match arrival {
                Arrival::Lead(sections) => lead = sections,
                Arrival::Answer(index, answer) => answers[index] = Some(answer),
            }
            if answers.iter().all(Option::is_some) {
                break;
            }
            if let Some(publish) = &mut preview {
                let settled = settled_sections(page, &lead, &answers);
                if settled.len() > published {
                    published = settled.len();
                    publish(settled.into_iter().cloned().collect());
                }
            }
        }
        answers
            .into_iter()
            .map(|answer| answer.expect("discovery request panicked"))
            .collect()
    })
}

/// The longest prefix of the finished page that pending answers cannot change.
/// `lead` stands in for the first shelf of the first request.
fn settled_sections<'a>(
    page: DiscoveryPage,
    lead: &'a [DiscoverySection],
    answers: &'a [Option<Sections>],
) -> Vec<&'a DiscoverySection> {
    // A failed request contributes no shelves.
    let settled = |answer: &'a Option<Sections>| {
        answer
            .as_ref()
            .map(|sections| sections.as_deref().unwrap_or_default())
    };
    let Some((first, rest)) = answers.split_first() else {
        return Vec::new();
    };
    let first_answer = settled(first);
    let mut sections: Vec<_> = first_answer.unwrap_or(lead).iter().collect();
    let mut rest = rest.iter();
    if page == DiscoveryPage::Home && !sections.is_empty() {
        // Recently Played follows the first recommendation.
        let remaining = sections.split_off(1);
        let Some(recent) = rest.next().map_or(Some(&[][..]), settled) else {
            return sections;
        };
        sections.extend(recent);
        sections.extend(remaining);
    }
    if first_answer.is_none() {
        return sections;
    }
    let editorial = page == DiscoveryPage::New && !sections.is_empty();
    for answer in rest {
        let Some(answer) = settled(answer) else {
            break;
        };
        sections.extend(
            answer
                .iter()
                .filter(|section| !editorial || section.layout != DiscoveryLayout::Feature),
        );
    }
    sections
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
        preview: Preview<'_>,
    ) -> CoreResult<DiscoveryFeed> {
        let mut account_required = false;
        let token = if page == DiscoveryPage::New {
            None
        } else {
            self.tokens.media_user_token()?
        };
        let token = token.as_deref();
        let mut loads: Vec<Load<'_>> = Vec::new();
        match page {
            DiscoveryPage::Home => {
                if let Some(token) = token {
                    loads.push(Box::new(move |lead| {
                        self.recommendations(token, false, lead)
                    }));
                    loads.push(Box::new(move |_| {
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
                            ("recent", "Recently Played", DiscoveryLayout::Covers),
                        )
                    }));
                    loads.push(Box::new(move |_| {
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
                    }));
                    loads.push(Box::new(move |_| {
                        self.history_shelf(
                            token,
                            &["history", "heavy-rotation"],
                            &[],
                            ("rotation", "Heavy Rotation", DiscoveryLayout::Covers),
                        )
                    }));
                } else {
                    account_required = true;
                }
                loads.push(Box::new(|_| self.discovery_charts(false)));
            }
            DiscoveryPage::New => {
                loads.push(Box::new(|_| self.discovery_web("new")));
                loads.push(Box::new(|_| self.discovery_charts(true)));
            }
            DiscoveryPage::Radio => {
                loads.push(Box::new(|_| {
                    self.discovery_web("radio")
                        .or_else(|_| self.live_stations())
                }));
                if let Some(token) = token {
                    loads.push(Box::new(move |_| self.personal_station(token)));
                    loads.push(Box::new(move |_| {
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
                    }));
                }
                loads.push(Box::new(|_| self.station_genres()));
            }
            DiscoveryPage::MadeForYou => {
                if let Some(token) = token {
                    loads.push(Box::new(move |lead| {
                        self.recommendations(token, true, lead)
                    }));
                    loads.push(Box::new(move |_| self.personal_station(token)));
                    loads.push(Box::new(move |_| self.replay(token)));
                } else {
                    account_required = true;
                }
            }
        }
        let mut answers: Vec<_> = load_sections(page, loads, preview)
            .into_iter()
            .map(Some)
            .collect();
        if page == DiscoveryPage::New
            && !matches!(&answers[0], Some(Ok(sections)) if !sections.is_empty())
        {
            // Charts stand in for the editorial page, including its failure.
            answers.remove(0);
        }
        let mut feed = DiscoveryFeed {
            account_required,
            sections: settled_sections(page, &[], &answers)
                .into_iter()
                .cloned()
                .collect(),
            ..DiscoveryFeed::default()
        };
        let mut failure = None;
        for error in answers.into_iter().flatten().filter_map(Result::err) {
            feed.account_required |=
                page != DiscoveryPage::New && matches!(&error, CoreError::AuthRequired(_));
            failure.get_or_insert(error);
        }
        if feed.sections.is_empty()
            && let Some(error) = failure
        {
            return Err(error);
        }
        feed.incomplete = failure.is_some();
        Ok(feed)
    }

    fn replay(&self, token: &str) -> Sections {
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

    fn recommendations(&self, token: &str, mixes_only: bool, lead: Lead<'_>) -> Sections {
        let page = self.recommendation_page(token)?;
        // Only the first shelf is guaranteed to precede Recently Played. Its
        // items are actionable before the optional title links and mix art arrive.
        lead(recommendation_sections(
            &page,
            mixes_only,
            &HashMap::new(),
            1,
        ));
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
    fetch: impl Fn(&str) -> CoreResult<Page> + Sync,
) -> CoreResult<()> {
    let Some(view) = page
        .data
        .first_mut()
        .and_then(|s| s.views.get_mut("top-songs"))
    else {
        return Ok(());
    };
    std::thread::scope(|scope| {
        let workers: Vec<_> = view
            .data
            .chunks_mut(25)
            .map(|batch| scope.spawn(|| resolve_replay_batch(batch, &fetch)))
            .collect();
        workers
            .into_iter()
            .try_for_each(|worker| worker.join().unwrap())
    })
}

fn resolve_replay_batch(
    batch: &mut [Resource],
    fetch: impl Fn(&str) -> CoreResult<Page>,
) -> CoreResult<()> {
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
        return Ok(());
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

    fn shelf(id: &str, layout: DiscoveryLayout) -> DiscoverySection {
        DiscoverySection {
            id: id.into(),
            title: id.into(),
            detail: None,
            recommendation: None,
            layout,
            url: None,
            items: Vec::new(),
        }
    }

    fn shelves(ids: &[&str]) -> Vec<DiscoverySection> {
        ids.iter()
            .map(|id| shelf(id, DiscoveryLayout::Covers))
            .collect()
    }

    fn ids(sections: &[&DiscoverySection]) -> Vec<String> {
        sections.iter().map(|section| section.id.clone()).collect()
    }

    /// Settles requests in every order and checks that each preview extends the last.
    fn assert_stable(page: DiscoveryPage, lead: &[DiscoverySection], answers: &[Sections]) {
        let copy = |answer: &Sections| match answer {
            Ok(sections) => Ok(sections.clone()),
            Err(_) => Err(CoreError::Unavailable("fixture")),
        };
        let complete: Vec<_> = answers.iter().map(|answer| Some(copy(answer))).collect();
        let complete = ids(&settled_sections(page, lead, &complete));
        for settled in 0..1_u32 << answers.len() {
            let arrived: Vec<_> = answers
                .iter()
                .enumerate()
                .map(|(index, answer)| (settled >> index & 1 == 1).then(|| copy(answer)))
                .collect();
            let prefix = ids(&settled_sections(page, lead, &arrived));
            assert!(complete.starts_with(&prefix), "{prefix:?} in {complete:?}");
        }
    }

    #[test]
    fn previews_are_prefixes_for_every_arrival_order() {
        let failed = || Err(CoreError::Unavailable("fixture"));
        let feature = shelf("spotlight", DiscoveryLayout::Feature);
        let lead = shelves(&["r1"]);
        for recommendations in [shelves(&["r1"]), shelves(&["r1", "r2", "r3"])] {
            for recent in [Ok(shelves(&["recent"])), Ok(Vec::new()), failed()] {
                let answers = [
                    Ok(recommendations.clone()),
                    recent,
                    Ok(shelves(&["songs"])),
                    failed(),
                    Ok(shelves(&["popular"])),
                ];
                assert_stable(DiscoveryPage::Home, &lead, &answers);
            }
        }
        assert_stable(
            DiscoveryPage::Home,
            &[],
            &[failed(), Ok(shelves(&["recent"])), Ok(shelves(&["songs"]))],
        );
        for editorial in [Ok(shelves(&["editorial"])), Ok(Vec::new()), failed()] {
            assert_stable(
                DiscoveryPage::New,
                &[],
                &[editorial, Ok(vec![feature.clone()])],
            );
        }
        assert_stable(
            DiscoveryPage::Radio,
            &[],
            &[Ok(shelves(&["live"])), failed(), Ok(shelves(&["genres"]))],
        );
    }

    #[test]
    fn recently_played_follows_the_first_recommendation() {
        let answers = [
            Some(Ok(shelves(&["r1", "r2"]))),
            Some(Ok(shelves(&["recent"]))),
            None,
            Some(Ok(shelves(&["rotation"]))),
        ];
        assert_eq!(
            ids(&settled_sections(DiscoveryPage::Home, &[], &answers)),
            ["r1", "recent", "r2"]
        );
        // Without recommendations, history leads the page.
        let answers = [Some(Ok(Vec::new())), Some(Ok(shelves(&["recent"])))];
        assert_eq!(
            ids(&settled_sections(DiscoveryPage::Home, &[], &answers)),
            ["recent"]
        );
    }

    #[test]
    fn a_slow_request_holds_back_only_the_shelves_after_it() {
        let (release, blocked) = mpsc::channel::<()>();
        let mut previews = Vec::new();
        let mut publish = |sections: Vec<DiscoverySection>| {
            previews.push(
                sections
                    .iter()
                    .map(|section| section.id.clone())
                    .collect::<Vec<_>>(),
            );
            if previews.last().unwrap().len() == 3 {
                release.send(()).unwrap();
            }
        };
        let answers = load_sections(
            DiscoveryPage::Home,
            vec![
                Box::new(|lead| {
                    lead(shelves(&["r1"]));
                    Ok(shelves(&["r1", "r2"]))
                }),
                Box::new(|_| Ok(shelves(&["recent"]))),
                Box::new(move |_| {
                    blocked.recv().unwrap();
                    Ok(shelves(&["songs"]))
                }),
            ],
            Some(&mut publish),
        );
        assert_eq!(answers.len(), 3);
        assert_eq!(previews.last().unwrap(), &["r1", "recent", "r2"]);
        assert!(
            previews
                .iter()
                .all(|preview| !preview.contains(&"songs".to_owned()))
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
