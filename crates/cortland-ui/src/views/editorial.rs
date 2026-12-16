mod credits;
mod title_match;

use crate::{
    app::CortlandApp,
    components::prose::{Mention, Prose, ProseLink},
};
use cortland_core::{Artist, ArtistCredit, Collection, CollectionKind};
use credits::collaborator_names;
use gpui_kit::*;
use std::{ops::Range, rc::Rc};
use title_match::{CatalogTitle, abbreviated_track, resolve_title, unique_title};

pub(super) enum Editorial<'a> {
    Collection(&'a Collection),
    Artist(&'a Artist),
}

#[derive(Debug, PartialEq, Eq)]
enum Destination<T> {
    Album(T),
    Artist(T),
    Track(T),
}

type ResolvedLink = (Range<usize>, Destination<(String, String)>);

// A sheet redraw can change the playback labels independently of the prose or its targets.
struct EditorialLinks {
    prose: Rc<Prose>,
    candidates: Vec<Option<(String, String)>>,
    links: Vec<ResolvedLink>,
}

impl EditorialLinks {
    fn matches<'a>(
        &'a self,
        prose: &Rc<Prose>,
        candidates: impl Iterator<Item = Option<CatalogTitle<'a>>>,
    ) -> bool {
        Rc::ptr_eq(&self.prose, prose)
            && self
                .candidates
                .iter()
                .map(|item| {
                    item.as_ref()
                        .map(|(id, title)| (id.as_str(), title.as_str()))
                })
                .eq(candidates)
    }
}

pub(super) fn editorial_prose(
    context: Editorial<'_>,
    interactive: bool,
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let artist_id = match context {
        Editorial::Collection(collection) => app.artist_id_for(collection),
        Editorial::Artist(artist) => Some(artist.id.clone()),
    };
    let (id, source, artist, album) = match context {
        Editorial::Collection(collection) => (
            "collection-editorial",
            collection.editorial_notes.as_deref(),
            artist_id.as_deref().and_then(|id| app.library().artist(id)),
            (collection.kind == CollectionKind::Album).then_some(collection),
        ),
        Editorial::Artist(artist) => (
            "artist-editorial",
            app.artist_bio(artist),
            Some(artist),
            None,
        ),
    };
    let artist_target = artist_id.as_deref().and_then(|id| {
        let name = artist
            .map(|artist| artist.name.as_str())
            .or_else(|| album.map(|album| album.subtitle.as_str()))?;
        Some((id, name))
    });
    let Some(source) = source else {
        return div().into_any_element();
    };
    let prose = Prose::cached(id, source, window, cx);
    if !interactive || prose.mentions().next().is_none() {
        return prose.text().into_any_element();
    }
    let credit_albums: Vec<_> = match context {
        Editorial::Collection(_) => album.into_iter().collect(),
        Editorial::Artist(artist) => artist
            .albums
            .iter()
            .chain(&artist.latest_release)
            .filter_map(|release| app.library().collection(release.collection_id.as_deref()?))
            .collect(),
    };
    let credited = credit_albums.iter().flat_map(|album| &album.artist_credits);
    let name_matches = credit_albums
        .iter()
        .flat_map(|album| collaborator_names(album))
        .filter_map(|name| app.editorial_artist_credit(name));
    let artist_targets = artist_target
        .into_iter()
        .chain(credited.chain(name_matches).map(credit_title));
    let artist_targets: Vec<_> = artist_targets.collect();
    let sources = LinkSources {
        artist,
        album,
        artists: &artist_targets,
    };
    let state = window.use_keyed_state((ElementId::from(id), "links"), cx, |_, _| {
        None::<Rc<EditorialLinks>>
    });
    let resolved = state
        .read(cx)
        .as_ref()
        .filter(|cached| cached.matches(&prose, sources.candidates()))
        .cloned()
        .unwrap_or_else(|| {
            let result = Rc::new(sources.resolve(&prose));
            state.update(cx, |cached, _| *cached = Some(result.clone()));
            result
        });
    let links = resolved
        .links
        .iter()
        .map(|(range, destination)| {
            let (label, playing) = match destination {
                Destination::Album((_, title)) => (format!("Open album {title}"), false),
                Destination::Artist((_, name)) => (format!("Open artist {name}"), false),
                Destination::Track((id, title)) => {
                    let current = app.is_current_track(id);
                    let playing = current && app.playback_state().is_playing;
                    let action = match (current, playing) {
                        (_, true) => crate::labels::PAUSE.text(),
                        (true, false) => "Resume",
                        (false, false) => crate::labels::PLAY.text(),
                    };
                    (format!("{action} {title}"), playing)
                }
            };
            ProseLink {
                range: range.clone(),
                label,
                playing,
            }
        })
        .collect();

    let app_entity = cx.weak_entity();
    prose.render_links(
        id,
        links,
        app.theme(),
        move |index, _, cx| {
            cx.stop_propagation();
            let _ = app_entity.update(cx, |app, cx| {
                match &resolved.links[index].1 {
                    Destination::Album((id, _)) => app.select_collection(id, cx),
                    Destination::Artist((id, _)) => app.select_artist(id, cx),
                    Destination::Track((id, _)) => {
                        app.jump_to_track(id);
                        if let Some(index) = app
                            .active_collection()
                            .and_then(|album| album.tracks.iter().position(|track| track.id == *id))
                        {
                            app.play_active_collection_track(index, cx);
                        }
                    }
                }
                app.close_notes(cx);
                app.close_artist_bio(cx);
            });
        },
        window,
        cx,
    )
}

struct LinkSources<'a> {
    artist: Option<&'a Artist>,
    album: Option<&'a Collection>,
    artists: &'a [CatalogTitle<'a>],
}

fn release_titles(artist: Option<&Artist>) -> impl Iterator<Item = CatalogTitle<'_>> + Clone {
    artist
        .into_iter()
        .flat_map(|artist| artist.releases().chain(&artist.latest_release))
        .filter_map(|release| Some((release.collection_id.as_deref()?, release.title.as_str())))
}

fn track_titles(album: Option<&Collection>) -> impl Iterator<Item = CatalogTitle<'_>> + Clone {
    album
        .filter(|album| album.kind == CollectionKind::Album)
        .into_iter()
        .flat_map(|album| &album.tracks)
        .map(|track| (track.id.as_str(), track.title.as_str()))
}

impl LinkSources<'_> {
    // Separate categories and the current album even when IDs and names coincide.
    fn candidates(&self) -> impl Iterator<Item = Option<CatalogTitle<'_>>> {
        self.album
            .into_iter()
            .map(|album| Some((album.id.as_str(), album.title.as_str())))
            .chain([None])
            .chain(release_titles(self.artist).map(Some))
            .chain([None])
            .chain(track_titles(self.album).map(Some))
            .chain([None])
            .chain(self.artists.iter().copied().map(Some))
    }

    fn resolve(&self, prose: &Rc<Prose>) -> EditorialLinks {
        let owned = |(id, title): CatalogTitle<'_>| (id.to_owned(), title.to_owned());
        let links = prose.links(|kind, title| {
            let target = match kind {
                Mention::Italic => {
                    Destination::Album(album_mention(title, self.artist, self.album)?)
                }
                Mention::Bold => bold_mention(title, self.artists.iter().copied(), self.album)?,
            };
            Some(match target {
                Destination::Artist(target) => Destination::Artist(owned(target)),
                Destination::Track(target) => Destination::Track(owned(target)),
                Destination::Album(target) => Destination::Album(owned(target)),
            })
        });
        EditorialLinks {
            prose: prose.clone(),
            candidates: self.candidates().map(|item| item.map(owned)).collect(),
            links,
        }
    }
}

fn album_mention<'a>(
    title: &str,
    artist: Option<&'a Artist>,
    album: Option<&'a Collection>,
) -> Option<(&'a str, &'a str)> {
    if let Some(album) =
        album.filter(|album| !title.trim().is_empty() && title.trim() == album.title.trim())
    {
        return Some((&album.id, &album.title));
    }
    let current = album
        .into_iter()
        .map(|album| (album.id.as_str(), album.title.as_str()));
    unique_title(title, current.chain(release_titles(artist)))
}

fn bold_mention<'a>(
    title: &str,
    artists: impl Iterator<Item = CatalogTitle<'a>> + Clone,
    album: Option<&'a Collection>,
) -> Option<Destination<CatalogTitle<'a>>> {
    let artist = resolve_title(title, artists).ok()?;
    let tracks = track_titles(album);
    let track = resolve_title(title, tracks.clone()).ok()?;
    match (artist, track) {
        (Some(artist), None) => Some(Destination::Artist(artist)),
        (None, Some(track)) => Some(Destination::Track(track)),
        (None, None) => abbreviated_track(title, tracks).map(Destination::Track),
        (Some(_), Some(_)) => None,
    }
}

fn credit_title(credit: &ArtistCredit) -> CatalogTitle<'_> {
    (&credit.id, &credit.name)
}

pub(crate) fn editorial_credit_queries(album: &Collection) -> Vec<String> {
    let Some(source) = &album.editorial_notes else {
        return Vec::new();
    };
    let prose = Prose::parse(source);
    let mut queries: Vec<_> = prose
        .mentions()
        .filter_map(|(_, kind, mention)| {
            if !matches!(kind, Mention::Bold)
                || bold_mention(
                    mention,
                    album.artist_credits.iter().map(credit_title),
                    Some(album),
                )
                .is_some()
            {
                return None;
            }
            unique_title(mention, collaborator_names(album).map(|name| (name, name)))
                .map(|(_, name)| name.to_owned())
        })
        .collect();
    queries.sort_unstable();
    queries.dedup();
    queries
}

pub(crate) fn resolve_artist_credit(
    name: &str,
    artists: &[Artist],
) -> Option<(Artist, ArtistCredit)> {
    let (id, name) = unique_title(
        name,
        artists
            .iter()
            .map(|artist| (artist.id.as_str(), artist.name.as_str())),
    )?;
    let artist = artists
        .iter()
        .find(|artist| artist.id == id && artist.name == name)?;
    Some((
        artist.clone(),
        ArtistCredit {
            id: id.to_owned(),
            name: name.to_owned(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::{
        Destination, bold_mention, editorial_credit_queries, resolve_artist_credit, unique_title,
    };
    use crate::components::prose::{Mention, Prose};
    use cortland_core::sample_library;

    #[test]
    fn editorial_links_follow_changed_prose_tracks_and_artist_credits() {
        use super::{LinkSources, Rc};
        let mut album = sample_library().collections()[0].clone();
        album.tracks[0].title = "Song".into();
        let prose = Rc::new(Prose::parse("<b>Song</b>"));
        let mut sources = LinkSources {
            artist: None,
            album: Some(&album),
            artists: &[],
        };
        let links = sources.resolve(&prose);
        assert_eq!(links.links.len(), 1);
        assert!(links.matches(&prose, sources.candidates()));
        assert!(!links.matches(&Rc::new(Prose::parse("<i>Song</i>")), sources.candidates()));
        sources.artists = &[("another", "Song")];
        assert!(!links.matches(&prose, sources.candidates()));
        assert!(sources.resolve(&prose).links.is_empty());
        album.tracks[0].id.push('2');
        let sources = LinkSources {
            artist: None,
            album: Some(&album),
            artists: &[],
        };
        assert!(!links.matches(&prose, sources.candidates()));
        assert_ne!(links.links, sources.resolve(&prose).links);
    }

    #[test]
    fn apple_editorial_markup_resolves_both_song_titles() {
        let notes =
            Prose::parse("<b>“drop dead,”</b> and <b>“u + me = ᐸ3”</b> or <b>u + me = &lt;3</b>");
        let library = sample_library();
        let album = &mut library.collections()[0].clone();
        album.tracks[0].title = "drop dead".into();
        album.tracks[1].title = "u + me = <3".into();

        let links = notes.links(|kind, title| match kind {
            Mention::Bold => match bold_mention(title, std::iter::empty(), Some(album)) {
                Some(Destination::Track((id, _))) => Some(id),
                _ => None,
            },
            Mention::Italic => None,
        });
        let ids: Vec<_> = links.into_iter().map(|(_, id)| id).collect();
        assert_eq!(
            ids,
            [
                &album.tracks[0].id,
                &album.tracks[1].id,
                &album.tracks[1].id
            ]
        );
    }

    #[test]
    fn exact_punctuation_wins_and_ambiguous_fallbacks_stay_unlinked() {
        let candidates = [("1", "drop dead"), ("2", "drop dead!")];
        assert_eq!(
            unique_title("“drop dead!”", candidates.into_iter()),
            Some(candidates[1])
        );
        assert_eq!(
            unique_title("“drop dead”,", candidates.into_iter()),
            Some(candidates[0])
        );

        let editions = [("1", "u + me = <3"), ("2", "u + me = ＜3")];
        assert_eq!(unique_title("u + me = ᐸ3", editions.into_iter()), None);
        assert_eq!(
            unique_title("u + me = <3", editions.into_iter()),
            Some(editions[0])
        );
    }

    #[test]
    fn matches_only_unique_catalog_ids_after_normalizing_titles() {
        let title = "“Élan’s\u{a0}Song”";
        let candidates = [("1", "ÉLAN'S SONG"), ("1", "Élan’s Song"), ("2", "Élan")];
        assert_eq!(
            unique_title(title, candidates.into_iter()).map(|item| item.0),
            Some("1")
        );

        let editions = [("1", "Élan’s Song"), ("2", "Élan's Song")];
        assert_eq!(unique_title("“Élanʼs Song”", editions.into_iter()), None);
        assert_eq!(unique_title("Song", candidates.into_iter()), None);
    }

    #[test]
    fn song_mentions_only_resolve_in_the_current_album() {
        let library = sample_library();
        let [first, second, ..] = library.collections() else {
            panic!("Expected two sample albums");
        };
        let track = &first.tracks[0];
        assert_eq!(
            bold_mention(&track.title, std::iter::empty(), Some(first)),
            Some(Destination::Track((
                track.id.as_str(),
                track.title.as_str()
            )))
        );
        assert_eq!(
            bold_mention(&track.title, std::iter::empty(), Some(second)),
            None
        );
        assert_eq!(bold_mention(&track.title, std::iter::empty(), None), None);
    }

    #[test]
    fn bold_markup_can_link_the_artist_or_an_abbreviated_song() {
        let library = sample_library();
        let album = &mut library.collections()[0].clone();
        album.tracks[0].title = "First Song (feat. Guest) (Live)".into();
        album.tracks[1].title = "Second Song (Alternate Take)".into();
        album.tracks[2].title = "Third (from Film) Song [Radio Edit]".into();
        let artist = ("artist", "Artist Name");
        let prose = Prose::parse(
            "<b>Artist Name</b> and <b>“First Song (Live),”</b> then \
             <strong>Second Song</strong>, <b>Third Song</b> and <b>Other Artist</b>",
        );
        let links =
            prose.links(|_, title| bold_mention(title, std::iter::once(artist), Some(album)));
        let targets: Vec<_> = links.into_iter().map(|(_, target)| target).collect();
        let track = |i: usize| {
            Destination::Track((album.tracks[i].id.as_str(), album.tracks[i].title.as_str()))
        };
        assert_eq!(
            targets,
            [Destination::Artist(artist), track(0), track(1), track(2)]
        );
    }

    #[test]
    fn full_titles_take_precedence_and_abbreviations_require_a_unique_match() {
        let library = sample_library();
        let album = &mut library.collections()[0].clone();
        album.tracks[0].title = "Song (Live)".into();
        album.tracks[1].title = "Song (Acoustic)".into();
        assert_eq!(bold_mention("Song", std::iter::empty(), Some(album)), None);
        assert_eq!(
            bold_mention("Song (Remix)", std::iter::empty(), Some(album)),
            None
        );
        assert_eq!(
            bold_mention(
                "Song (Live)",
                std::iter::once(("artist", "Song (Live)")),
                Some(album)
            ),
            None
        );
        assert_eq!(
            bold_mention("Song", std::iter::once(("artist", "Song")), Some(album)),
            Some(Destination::Artist(("artist", "Song")))
        );
        album.tracks[2].title = "Song".into();
        assert_eq!(
            bold_mention("“Song”", std::iter::empty(), Some(album)),
            Some(Destination::Track((album.tracks[2].id.as_str(), "Song")))
        );
    }

    #[test]
    fn credited_collaborators_link_but_artist_and_track_collisions_do_not() {
        let library = sample_library();
        let album = &mut library.collections()[0].clone();
        album.tracks[0].title = "Collision".into();
        album.editorial_notes = Some(
            "<b>Guest Performer</b>, <b>Writer One</b>, <b>Collision</b>, <b>Uncredited</b>".into(),
        );
        album.artist_credits = vec![
            cortland_core::ArtistCredit {
                id: "guest".into(),
                name: "Guest Performer".into(),
            },
            cortland_core::ArtistCredit {
                id: "collision".into(),
                name: "Collision".into(),
            },
        ];
        album.tracks[0].writers = vec!["Guest Performer; Writer One, Writer Two".into()];
        assert_eq!(editorial_credit_queries(album), ["Writer One"]);

        let prose = Prose::parse(album.editorial_notes.as_deref().unwrap());
        let mut writer = library.artists()[0].clone();
        writer.name = "Writer One".into();
        writer.artwork_url = Some("https://example.test/portrait".into());
        writer.web_url = Some("https://example.test/artist".into());
        let (matched, writer_credit) =
            resolve_artist_credit("Writer One", std::slice::from_ref(&writer)).unwrap();
        assert_eq!(matched.artwork_url, writer.artwork_url);
        assert_eq!(matched.web_url, writer.web_url);
        let artists = album
            .artist_credits
            .iter()
            .chain([&writer_credit])
            .map(super::credit_title);
        let links = prose.links(|_, mention| bold_mention(mention, artists.clone(), Some(album)));
        let targets: Vec<_> = links.into_iter().map(|(_, target)| target).collect();
        assert_eq!(
            targets,
            [
                Destination::Artist(("guest", "Guest Performer")),
                Destination::Artist((writer.id.as_str(), "Writer One")),
            ]
        );
        let mut namesake = writer.clone();
        namesake.id = "other-writer".into();
        assert!(resolve_artist_credit("Writer One", &[writer, namesake]).is_none());
    }

    #[test]
    fn featured_performers_are_found_without_songwriting_credits() {
        let library = sample_library();
        let album = &mut library.collections()[0].clone();
        album.tracks.truncate(4);
        for track in &mut album.tracks {
            track.writers.clear();
        }
        album.tracks[0].title = "First Song (feat. Tyler, The Creator & Other Guest) (Live)".into();
        album.tracks[1].title = "Second Song ［with Guest Performer］".into();
        album.tracks[2].artist = "Lead Artist & Display Guest".into();
        album.tracks[3].title =
            "Final Song (feat. First Guest, Second Guest, and Last Guest)".into();
        album.tracks[3].artist = "Earth, Wind & Fire".into();
        album.artist_credits.push(cortland_core::ArtistCredit {
            id: "band".into(),
            name: "Earth, Wind & Fire".into(),
        });
        album.editorial_notes = Some(
            "<b>Tyler, The Creator</b>, <b>Other Guest</b>, <b>Guest Performer</b>, \
             <b>Display Guest</b>, <b>Last Guest</b>, <b>Fire</b>, <b>Live</b>, <b>Uncredited</b>"
                .into(),
        );
        assert_eq!(
            editorial_credit_queries(album),
            [
                "Display Guest",
                "Guest Performer",
                "Last Guest",
                "Other Guest",
                "Tyler, The Creator"
            ]
        );

        let mut artist = library.artists()[0].clone();
        artist.name = "Other Guest".into();
        let (_, credit) =
            resolve_artist_credit("Other Guest", std::slice::from_ref(&artist)).unwrap();
        assert_eq!(
            bold_mention(
                "Other Guest",
                std::iter::once(super::credit_title(&credit)),
                Some(album)
            ),
            Some(Destination::Artist((artist.id.as_str(), "Other Guest")))
        );
    }
}
