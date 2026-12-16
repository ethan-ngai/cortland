//! Opt-in diagnostics. Never start the player or print user data and URLs.
use super::{AppleCatalog, AppleSetup, CoreError, CoreResult, StreamConfig, preferences};
use cortland_core::{
    CatalogProvider, CollectionKind, DiscoveryPage, LibrarySection, MusicLink, SearchResultId,
};

pub(super) fn run() -> CoreResult<()> {
    let saved = preferences::load::<AppleSetup>(&preferences::connection_path()?)?;
    let setup = saved
        .and_then(|setup| super::with_bundled_runtime(Some(setup)))
        .ok_or(CoreError::Unavailable("Saved Apple Music account"))?;
    setup.sign_in()?;
    let config = StreamConfig::for_desktop(setup.helper, setup.runtime, setup.profile, None)?;
    // Resolve the subscriber storefront even when normal playback uses an override.
    let catalog = AppleCatalog::new(config.tokens(), None)
        .with_lyrics_locale(cortland_platform::preferred_locale());
    let mut failed = false;
    let mut check = |name: &str, result: CoreResult<bool>| {
        let status = match result {
            Ok(true) => "pass",
            Ok(false) => "empty",
            Err(CoreError::AuthRequired(_)) => "authorization failed",
            Err(CoreError::LibraryChanged) => "library changed",
            Err(CoreError::NotFound(_)) => "unavailable",
            Err(CoreError::Network(_)) => "request failed",
            Err(CoreError::RequestRejected(_)) => "request rejected",
            Err(CoreError::Unavailable(_)) => "unavailable",
            Err(_) => "error",
        };
        failed |= result.is_err();
        println!("{name}  {status}");
    };
    // Compare stable IDs because storefronts can localize or romanize display names.
    for (label, native, latin) in [
        ("Chinese artist search", "周杰倫", "Jay Chou"),
        ("Japanese artist search", "宇多田ヒカル", "Hikaru Utada"),
        ("Korean artist search", "아이유", "IU"),
    ] {
        let result = catalog.search(native).and_then(|page| {
            let artists = catalog.search_artists(latin)?;
            Ok(page.artists.iter().any(|artist| {
                !artist.id.is_empty() && artists.iter().take(3).any(|other| other.id == artist.id)
            }))
        });
        check(label, result);
    }
    use cortland_core::model::SearchCategory;
    check(
        "Library song pagination",
        catalog.search_library("the").and_then(|first| {
            let Some(cursor) = first
                .next
                .iter()
                .find(|c| c.category == SearchCategory::Songs)
            else {
                return Ok(false);
            };
            let page = catalog
                .search_page_while("the", *cursor, &|| true)?
                .unwrap_or_default();
            Ok(page
                .tracks
                .iter()
                .any(|item| !first.tracks.iter().any(|old| old.id == item.id)))
        }),
    );
    let query = "Adele";
    let results = catalog.search(query);
    if let Ok(page) = &results {
        for (category, label) in [
            (SearchCategory::Artists, "Artist search pagination"),
            (SearchCategory::Albums, "Album search pagination"),
            (SearchCategory::Songs, "Song search pagination"),
            (SearchCategory::Playlists, "Playlist search pagination"),
        ] {
            let Some(cursor) = page.next.iter().find(|c| c.category == category) else {
                check(label, Ok(false));
                continue;
            };
            check(
                label,
                catalog
                    .search_page_while(query, *cursor, &|| true)
                    .map(|second| {
                        second.is_some_and(|second| {
                            second
                                .artists
                                .iter()
                                .any(|a| !page.artists.iter().any(|old| old.id == a.id))
                                || second
                                    .tracks
                                    .iter()
                                    .any(|t| !page.tracks.iter().any(|old| old.id == t.id))
                                || second.collections.iter().any(|c| {
                                    !page
                                        .collections
                                        .iter()
                                        .any(|old| old.id == c.id && old.kind == c.kind)
                                })
                        })
                    }),
            );
        }
        if let Some(album) = page
            .collections
            .iter()
            .find(|c| c.kind == CollectionKind::Album)
        {
            check(
                "Album",
                catalog
                    .fetch_collection_of_kind(&album.id, album.kind)
                    .map(|item| !item.tracks.is_empty()),
            );
        }
        if let Some(artist) = page.artists.first() {
            check(
                "Artist",
                catalog
                    .fetch_artist(&artist.id)
                    .map(|page| page.artist.id == artist.id),
            );
        }
    }
    let song = results
        .as_ref()
        .ok()
        .and_then(|page| page.tracks.first())
        .map(|track| track.id.clone());
    check(
        "Catalog search",
        results.map(|page| {
            !page.tracks.is_empty() || !page.collections.is_empty() || !page.artists.is_empty()
        }),
    );
    check(
        "Library search",
        catalog.search_library(query).map(|page| {
            !page.tracks.is_empty() || !page.collections.is_empty() || !page.artists.is_empty()
        }),
    );
    for section in [
        LibrarySection::RecentlyAdded,
        LibrarySection::Artists,
        LibrarySection::Albums,
        LibrarySection::Songs,
    ] {
        let first = match catalog.fetch_library_page(section, None) {
            Ok(page) => page,
            Err(error) => {
                check(section.title(), Err(error));
                continue;
            }
        };
        check(section.title(), Ok(!first.items.is_empty()));
        let continuation = (|| {
            let sample = if first.next.is_none() && first.items.len() > 1 {
                catalog.sample_library_page(section)?
            } else {
                first
            };
            let Some(cursor) = sample.next else {
                return Ok(false);
            };
            let second = catalog.fetch_library_page(section, Some(&cursor))?;
            if let Some(next) = second.next {
                if next == cursor {
                    return Err(CoreError::Network("Repeated page cursor".into()));
                }
                let third = catalog.fetch_library_page(section, Some(&next))?;
                if third
                    .next
                    .is_some_and(|value| value == cursor || value == next)
                {
                    return Err(CoreError::Network("Repeated page cursor".into()));
                }
            }
            Ok(!second.items.is_empty())
        })();
        check(&format!("{} pagination", section.title()), continuation);
    }
    let mut editable = None;
    let mut found = None;
    let playlists = catalog.fetch_personal_playlists_while(&mut |page| {
        editable = page
            .playlists
            .iter()
            .find(|playlist| playlist.can_edit_playlist())
            .map(|playlist| playlist.id.clone());
        found = page.playlists.first().map(|playlist| playlist.id.clone());
        if found.is_some() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    });
    check("Personal playlists", playlists.map(|()| found.is_some()));
    if let Some(id) = found {
        check(
            "Playlist detail",
            catalog
                .fetch_personal_playlist(&id)
                .map(|playlist| playlist.id == id),
        );
    }
    if let Some(id) = editable {
        check(
            "Editable playlist snapshot",
            catalog.editable_entries(&id).map(|entries| {
                entries
                    .iter()
                    .all(|entry| !entry.id.is_empty() && !entry.kind.is_empty())
            }),
        );
    }
    if let Some(id) = song {
        let item = SearchResultId::Song(id.clone());
        check(
            "Membership lookup",
            catalog.library_contains(&item).map(|_| true),
        );
        check("Rating lookup", catalog.library_rating(&item).map(|_| true));
        check(
            "Song link",
            catalog
                .search(&MusicLink::Song(id.clone()).canonical_url())
                .map(|results| !results.tracks.is_empty()),
        );
        check(
            "Lyrics",
            catalog.fetch_lyrics(&id).map(|lines| !lines.is_empty()),
        );
    }
    for page in [
        DiscoveryPage::Home,
        DiscoveryPage::New,
        DiscoveryPage::Radio,
        DiscoveryPage::MadeForYou,
    ] {
        let result = catalog.discovery(page);
        if page == DiscoveryPage::MadeForYou
            && let Ok(feed) = &result
        {
            for (key, label) in [
                ("replay-top-songs", "Replay songs"),
                ("replay-top-albums", "Replay albums"),
                ("replay-top-artists", "Replay artists"),
            ] {
                check(
                    label,
                    Ok(feed.sections.iter().any(|section| section.id == key)),
                );
            }
        }
        if page == DiscoveryPage::Radio
            && let Ok(feed) = &result
            && let Some(id) =
                feed.sections
                    .iter()
                    .flat_map(|s| &s.items)
                    .find_map(|item| match item {
                        cortland_core::DiscoveryItem::Station { link, .. }
                            if link.id.starts_with("ra.") =>
                        {
                            Some(link.id.clone())
                        }
                        _ => None,
                    })
        {
            check(
                "Station link",
                catalog
                    .linked_media(&MusicLink::Station(id))
                    .map(|item| !item.title.is_empty()),
            );
        }
        check(
            &format!("{page:?}"),
            result.and_then(|feed| {
                if feed.incomplete {
                    Err(CoreError::Unavailable("Partial discovery response"))
                } else {
                    Ok(!feed.sections.is_empty())
                }
            }),
        );
    }
    if failed {
        Err(CoreError::Unavailable("One or more account checks"))
    } else {
        Ok(())
    }
}
