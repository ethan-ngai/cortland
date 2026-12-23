use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::SpringIconButton,
        loading_indicator::{delayed_loading_opacity, loading_indicator},
        shelf::{Shelf, ShelfLayout, section_heading},
        staggered_reveal::StaggeredReveal,
        viewport_intent::viewport_intent,
    },
    views::search::{ArtworkCaption, SearchHit, artwork_tile, compact_song_result},
};
use cortland_core::{CatalogResults, CoreResult, SearchResultId};
use song_edits::PlaylistInsert;
use std::cell::RefCell;

const CONTROL_SIZE: f32 = 32.;

const SONGS_PER_PAGE: usize = 6;
const MAX_ARTIST_SEEDS: usize = 6;

#[derive(Default)]
pub(super) struct PlaylistFooter {
    seeds: Vec<String>,
    editable: bool,
    generation: u64,
    featured: Vec<String>,
    songs: Option<CoreResult<Vec<Track>>>,
    availability: RefCell<SongAvailability>,
    page: usize,
    adding: Option<String>,
    confirmed_additions: Vec<Track>,
    add_failed: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SuggestionOutcome {
    Added,
    /// The listener has to decide about duplicates first.
    Asked,
    Failed,
    /// An undo or redo changed the playlist instead.
    Replayed,
}

#[derive(Default)]
struct SongAvailability {
    revision: Option<u64>,
    indices: Vec<usize>,
}

fn artist_seeds(counts: HashMap<&str, (usize, usize)>) -> Vec<String> {
    let mut artists: Vec<_> = counts.into_iter().collect();
    let rank = |&(_, (count, index)): &(&str, (usize, usize))| (std::cmp::Reverse(count), index);
    if artists.len() > MAX_ARTIST_SEEDS {
        artists.select_nth_unstable_by_key(MAX_ARTIST_SEEDS, rank);
        artists.truncate(MAX_ARTIST_SEEDS);
    }
    artists.sort_unstable_by_key(rank);
    artists
        .into_iter()
        .map(|(artist, _)| artist.to_owned())
        .collect()
}

impl CortlandApp {
    pub(super) fn load_playlist_footer(&mut self, cx: &mut Context<Self>) {
        // Short playlists can expose the footer on the first draw. Longer
        // playlists wait for viewport demand before scanning or making requests.
        if self.is_live()
            && self
                .active_collection()
                .is_some_and(|playlist| playlist.tracks.len() > 24)
            && !self
                .playlist_footers
                .contains_key(&self.active_collection_id)
        {
            return;
        }
        self.prepare_playlist_footer(cx);
    }

    fn prepare_playlist_footer(&mut self, cx: &mut Context<Self>) {
        if self.stage_view != StageView::Collection {
            return;
        }
        let Some(playlist) =
            self.library
                .collection(&self.active_collection_id)
                .filter(|playlist| {
                    playlist.kind == CollectionKind::Playlist && self.collection_tracks_ready()
                })
        else {
            return;
        };
        let id = playlist.id.clone();
        let editable = self.playlist_can_edit(playlist);
        let mut counts: HashMap<&str, (usize, usize)> = HashMap::new();
        for (index, track) in playlist.tracks.iter().enumerate() {
            if let Some(artist) = self.track_artist_id(track) {
                counts.entry(artist).or_insert((0, index)).0 += 1;
            }
        }
        let seeds = artist_seeds(counts);
        let footer = self.playlist_footers.entry(id.clone()).or_default();
        let confirmed_count = footer.confirmed_additions.len();
        footer.confirmed_additions.retain(|song| {
            playlist
                .tracks
                .iter()
                .all(|track| !track.same_recording(song))
        });
        if footer.confirmed_additions.len() != confirmed_count {
            footer.availability.get_mut().revision = None;
        }
        if footer.generation > 0 && footer.seeds == seeds && footer.editable == editable {
            return;
        }
        footer.generation += 1;
        let generation = footer.generation;
        footer.seeds.clone_from(&seeds);
        footer.featured.clone_from(&seeds);
        footer.editable = editable;
        if !self.is_live() {
            let songs = self
                .library
                .collections()
                .iter()
                .filter(|collection| collection.kind == CollectionKind::Album)
                .flat_map(|album| album.tracks.iter().take(6))
                .cloned()
                .collect();
            let footer = self.playlist_footers.get_mut(&id).unwrap();
            footer.replace_songs(editable.then_some(Ok(songs)));
            return;
        }
        let catalog_id = (!self.is_personal_playlist(&id)).then(|| id.clone());
        let artist_seeds = seeds.clone();
        let playlist_id = id.clone();
        self.catalog_request(
            cx,
            move |provider| {
                provider.playlist_featured_artists(catalog_id.as_deref(), &artist_seeds)
            },
            move |app, result, _| {
                let footer = app.playlist_footers.get_mut(&playlist_id).unwrap();
                if footer.generation == generation
                    && let Ok(artists) = result
                {
                    footer.featured = artists.iter().map(|artist| artist.id.clone()).collect();
                    app.cache_browse_results(CatalogResults {
                        artists,
                        ..Default::default()
                    });
                }
            },
        );
        if editable {
            self.load_playlist_suggestions(id, cx);
        }
    }

    fn load_playlist_suggestions(&mut self, id: String, cx: &mut Context<Self>) {
        let footer = self.playlist_footers.get_mut(&id).unwrap();
        footer.replace_songs(None);
        footer.page = 0;
        let generation = footer.generation;
        let seeds = footer.seeds.clone();
        self.catalog_request(
            cx,
            move |provider| provider.playlist_song_candidates(&seeds),
            move |app, result, _| {
                if app.playlist_footers[&id].generation != generation {
                    return;
                }
                if let Ok(tracks) = &result {
                    app.cache_browse_results(CatalogResults {
                        tracks: tracks.clone(),
                        ..Default::default()
                    });
                }
                app.playlist_footers
                    .get_mut(&id)
                    .unwrap()
                    .replace_songs(Some(result));
            },
        );
    }

    fn refresh_playlist_suggestions(&mut self, id: &str, cx: &mut Context<Self>) {
        let footer = self.playlist_footers.get_mut(id).unwrap();
        if matches!(footer.songs, Some(Err(_))) {
            self.load_playlist_suggestions(id.to_owned(), cx);
        } else {
            footer.page += 1;
        }
        cx.notify();
    }

    fn add_playlist_suggestion(
        &mut self,
        id: String,
        song: Track,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let Some(playlist) = self.active_collection().filter(|playlist| {
            playlist.id == id && self.playlist_can_edit(playlist) && self.collection_tracks_ready()
        }) else {
            return;
        };
        if !self.playlist_footers[&id]
            .available_songs(playlist, self.library.collection_track_revision(&id))
            .iter()
            .any(|candidate| candidate.id == song.id)
        {
            return;
        }
        if !self.can_insert_into_playlist(&id) {
            return;
        }
        if self.is_live() {
            let footer = self.playlist_footers.get_mut(&id).unwrap();
            footer.adding = Some(song.id.clone());
            footer.add_failed = false;
        }
        self.insert_into_playlist(
            PlaylistInsert {
                playlist: id,
                items: vec![SearchResultId::Song(song.id)],
                before: None,
                window: window.window_handle(),
            },
            cx,
        );
    }

    /// Settle the suggestion being added once its playlist write ends.
    pub(super) fn finish_playlist_suggestion(&mut self, id: &str, outcome: SuggestionOutcome) {
        let Some(footer) = self.playlist_footers.get_mut(id) else {
            return;
        };
        if outcome == SuggestionOutcome::Replayed {
            footer.confirmed_additions.clear();
        } else if let Some(song) = footer.adding.take() {
            footer.add_failed = outcome == SuggestionOutcome::Failed;
            if outcome == SuggestionOutcome::Added
                && let Some(Ok(songs)) = &footer.songs
            {
                // Hide it until the refreshed playlist lists it.
                footer
                    .confirmed_additions
                    .extend(songs.iter().find(|track| track.id == song).cloned());
            }
        }
        footer.availability.get_mut().revision = None;
    }

    pub(crate) fn render_playlist_footer(
        &self,
        playlist: &Collection,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Div> {
        let Some(footer) = self.playlist_footers.get(&playlist.id) else {
            if playlist.kind != CollectionKind::Playlist
                || !self.is_live()
                || !self.collection_tracks_ready()
            {
                return None;
            }
            let entity = cx.weak_entity();
            let id = playlist.id.clone();
            let load = move |cx: &mut App| {
                let _ = entity.update(cx, |app, cx| {
                    if app.active_collection_id == id && !app.playlist_footers.contains_key(&id) {
                        app.prepare_playlist_footer(cx);
                        cx.notify();
                    }
                });
            };
            if window.is_a11y_active() {
                window.defer(cx, move |_, cx| load(cx));
                return None;
            }
            return Some(
                div()
                    .relative()
                    .flex_none()
                    .h_1()
                    .mb(rems(-0.25))
                    .child(viewport_intent(rems(48.), load)),
            );
        };
        let theme = self.theme();
        window.with_id(
            ElementId::from((ElementId::from("playlist-footer"), playlist.id.as_str())),
            |window| {
                let artists: Vec<_> = footer
                    .featured
                    .iter()
                    .filter_map(|id| self.library.artist(id))
                    .collect();
                let suggestions = self
                    .playlist_can_edit(playlist)
                    .then(|| self.render_playlist_suggestions(playlist, footer, width, window, cx));
                let layout = ShelfLayout::cards(width, 0., width < 640.);
                let reveal = StaggeredReveal::sample(
                    "featured-artists-reveal".into(),
                    artists.len(),
                    theme.reduce_motion,
                    window,
                    cx,
                );
                let featured = (!artists.is_empty()).then(|| {
                    let columns = artists
                        .iter()
                        .enumerate()
                        .map(|(index, artist)| {
                            let tile = artwork_tile(
                                self,
                                "playlist-featured-artists",
                                SearchHit::artist(artist),
                                px(layout.column_width),
                                ArtworkCaption::Creator,
                                window,
                                cx,
                            );
                            div()
                                .opacity(reveal.read(cx).opacity(index))
                                .child(tile)
                                .into_any_element()
                        })
                        .collect();
                    Shelf {
                        id: "playlist-featured-artists".into(),
                        heading: if artists.len() == 1 {
                            "Featured Artist"
                        } else {
                            "Featured Artists"
                        }
                        .into(),
                        layout,
                        columns,
                    }
                    .render_optional(
                        theme,
                        self.displayed_ambient_stops(),
                        None::<fn(&ClickEvent, &mut Window, &mut App)>,
                        window,
                        cx,
                    )
                });
                (suggestions.is_some() || featured.is_some()).then(|| {
                    div()
                        .flex_none()
                        .mt_8()
                        .flex()
                        .flex_col()
                        .gap_8()
                        .children(suggestions)
                        .children(featured)
                })
            },
        )
    }

    fn render_playlist_suggestions(
        &self,
        playlist: &Collection,
        footer: &PlaylistFooter,
        width: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme();
        let pending = footer.songs.is_none();
        let failed = matches!(footer.songs, Some(Err(_)));
        let mut songs = footer.available_songs(
            playlist,
            self.library.collection_track_revision(&playlist.id),
        );
        let can_refresh = !self.playlist_writes.contains(&playlist.id)
            && (failed || songs.len() > SONGS_PER_PAGE);
        let offset = if songs.is_empty() {
            0
        } else {
            (footer.page * SONGS_PER_PAGE) % songs.len()
        };
        songs.rotate_left(offset);
        songs.truncate(SONGS_PER_PAGE);
        let page = footer.page as f32;
        let page_progress = spring(
            "suggestion-page",
            page,
            Spring::new(Duration::from_millis(180)).with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let page_opacity = 1. - 0.35 * (page - page_progress).abs().min(1.);
        let playlist_id = playlist.id.clone();
        let refresh = SpringIconButton::new(
            "refresh-playlist-suggestions",
            CortlandIcon::RotateCcw,
            CONTROL_SIZE,
            16.,
            false,
            theme.accent_text,
            theme.accent_soft,
            theme.row_hover,
            cx.listener(move |app, _, _, cx| app.refresh_playlist_suggestions(&playlist_id, cx)),
        )
        .tooltip("Refresh suggested songs", theme)
        .disabled(!can_refresh);
        let reveal = StaggeredReveal::sample(
            "suggestions-reveal".into(),
            songs.len(),
            theme.reduce_motion,
            window,
            cx,
        );
        let column_size = if width >= 620. { 3 } else { SONGS_PER_PAGE };
        let disabled =
            self.playlist_writes.contains(&playlist.id) || !self.collection_tracks_ready();
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(section_heading("Suggested Songs", &theme))
                            .child(
                                div()
                                    .text_sm()
                                    .text_color(theme.text_secondary)
                                    .child("Listen and add to playlist"),
                            ),
                    )
                    .child(if pending {
                        let opacity = delayed_loading_opacity(
                            "suggestions-loading".into(),
                            Duration::from_millis(180),
                            theme.reduce_motion,
                            window,
                            cx,
                        );
                        suggestion_spinner("Loading suggested songs", &theme, theme.text_secondary)
                            .opacity(opacity)
                            .into_any_element()
                    } else {
                        refresh.into_any_element()
                    }),
            )
            .when(
                footer.add_failed || failed || (!pending && songs.is_empty()),
                |section| {
                    section.child(div().text_sm().text_color(theme.text_secondary).child(
                        if footer.add_failed {
                            "Couldn’t add song. Try again."
                        } else if failed {
                            "Couldn’t load suggested songs."
                        } else {
                            "No suggested songs."
                        },
                    ))
                },
            )
            .child(
                div()
                    .flex()
                    .gap_4()
                    .children(
                        songs
                            .chunks(column_size)
                            .enumerate()
                            .map(|(column, songs)| {
                                div().flex_1().min_w_0().flex().flex_col().children(
                                    songs.iter().enumerate().map(|(index, song)| {
                                        let opacity = page_opacity
                                            * reveal.read(cx).opacity(column * column_size + index);
                                        self.render_suggestion_row(
                                            &playlist.id,
                                            song,
                                            disabled,
                                            window,
                                            cx,
                                        )
                                        .opacity(opacity)
                                    }),
                                )
                            }),
                    ),
            )
    }

    fn render_suggestion_row(
        &self,
        playlist_id: &str,
        song: &Track,
        disabled: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme();
        let adding = self.playlist_footers[playlist_id].adding.as_deref() == Some(song.id.as_str());
        let control = if adding {
            suggestion_spinner("Adding song to playlist", &theme, theme.accent_text)
                .into_any_element()
        } else {
            let id = playlist_id.to_owned();
            let track = song.clone();
            SpringIconButton::new(
                format!("add-suggestion-{}", song.id),
                CortlandIcon::Plus,
                CONTROL_SIZE,
                16.,
                false,
                theme.accent_text,
                theme.accent_soft,
                theme.row_hover,
                cx.listener(move |app, _, window, cx| {
                    app.add_playlist_suggestion(id.clone(), track.clone(), window, cx)
                }),
            )
            .accessibility_label(format!("Add {} to playlist", song.title))
            .disabled(disabled)
            .into_any_element()
        };
        div().child(compact_song_result(
            self,
            "playlist-suggestion",
            song,
            control,
            window,
            cx,
        ))
    }
}

impl PlaylistFooter {
    fn replace_songs(&mut self, songs: Option<CoreResult<Vec<Track>>>) {
        self.songs = songs;
        self.availability.get_mut().revision = None;
    }

    fn available_songs(&self, playlist: &Collection, revision: Option<u64>) -> Vec<&Track> {
        let Some(Ok(songs)) = &self.songs else {
            return Vec::new();
        };
        let mut availability = self.availability.borrow_mut();
        if revision.is_none() || availability.revision != revision {
            let existing = playlist.tracks.iter().chain(&self.confirmed_additions);
            let mut ids: HashSet<_> = existing.clone().map(|track| track.id.as_str()).collect();
            let mut recordings: HashSet<_> = existing.filter_map(recording_code).collect();
            availability.indices.clear();
            availability.indices.extend(
                songs
                    .iter()
                    .enumerate()
                    .filter(|(_, song)| {
                        ids.insert(&song.id)
                            && recording_code(song).is_none_or(|code| recordings.insert(code))
                    })
                    .map(|(index, _)| index),
            );
            availability.revision = revision;
        }
        availability
            .indices
            .iter()
            .map(|&index| &songs[index])
            .collect()
    }
}

fn recording_code(track: &Track) -> Option<&str> {
    track.isrc.as_deref().filter(|code| !code.is_empty())
}

fn suggestion_spinner(label: &'static str, theme: &CortlandTheme, color: Hsla) -> Stateful<Div> {
    div()
        .id(label)
        .role(Role::Status)
        .aria_label(label)
        .size(px(CONTROL_SIZE))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .child(loading_indicator(theme, color))
}

#[cfg(test)]
mod tests {
    use super::{PlaylistFooter, artist_seeds};

    #[test]
    fn seed_selection_preserves_first_appearance_across_the_cutoff() {
        let artists = ["a", "b", "c", "d", "e", "f", "g", "h"];
        for len in 0..=artists.len() {
            let counts = artists[..len]
                .iter()
                .enumerate()
                .map(|(i, &id)| (id, (if i == 7 { 2 } else { 1 }, i)))
                .collect();
            let expected = if len == 8 {
                &["h", "a", "b", "c", "d", "e"][..]
            } else {
                &artists[..len.min(6)]
            };
            assert_eq!(artist_seeds(counts), expected);
        }
    }

    #[test]
    fn suggestions_exclude_existing_and_confirmed_recordings() {
        let library = cortland_core::sample_library();
        let mut playlist = library.collections().last().unwrap().clone();
        playlist.tracks[0].isrc = Some("EXISTING".into());
        let mut alias = playlist.tracks[0].clone();
        alias.id = "catalog-alias".into();
        let album = library.collections().first().unwrap();
        let mut confirmed = album.tracks[0].clone();
        confirmed.isrc = Some("CONFIRMED".into());
        let mut confirmed_alias = confirmed.clone();
        confirmed_alias.id = "confirmed-alias".into();
        let fresh = &album.tracks[1];
        let footer = PlaylistFooter {
            songs: Some(Ok(vec![
                playlist.tracks[0].clone(),
                alias,
                confirmed_alias,
                fresh.clone(),
                fresh.clone(),
            ])),
            confirmed_additions: vec![confirmed],
            ..Default::default()
        };
        assert_eq!(footer.available_songs(&playlist, Some(0)), vec![fresh]);
    }

    #[test]
    fn cached_suggestions_follow_playlist_edits_and_replacement_results() {
        let mut library = cortland_core::sample_library();
        let mut playlist = library.collections().last().unwrap().clone();
        let candidate = playlist.tracks[0].clone();
        let replacement = playlist.tracks[1].clone();
        let id = playlist.id.clone();
        playlist.tracks.clear();
        library.upsert_collection(playlist, true);
        let mut footer = PlaylistFooter::default();
        let available = |footer: &PlaylistFooter, library: &cortland_core::CatalogCache| {
            footer
                .available_songs(
                    library.collection(&id).unwrap(),
                    library.collection_track_revision(&id),
                )
                .into_iter()
                .map(|song| song.id.clone())
                .collect::<Vec<_>>()
        };

        footer.replace_songs(Some(Ok(vec![candidate.clone()])));
        assert_eq!(available(&footer, &library), [candidate.id.as_str()]);
        library.append_collection_tracks(&id, vec![candidate.clone()]);
        assert!(available(&footer, &library).is_empty());
        library.collection_tracks_mut(&id).unwrap().clear();
        assert_eq!(available(&footer, &library), [candidate.id]);
        footer.replace_songs(Some(Ok(vec![replacement.clone()])));
        assert_eq!(available(&footer, &library), [replacement.id]);
    }
}
