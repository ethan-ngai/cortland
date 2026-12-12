//! Opt-in diagnostics. Never start the player or print user data and URLs.
use super::{AppleCatalog, AppleSetup, CoreError, CoreResult, StreamConfig, preferences};
use cortland_core::{CatalogProvider, DiscoveryPage, LibrarySection, MusicLink};

pub(super) fn run() -> CoreResult<()> {
    let setup = preferences::load::<AppleSetup>(&preferences::connection_path()?)?
        .ok_or(CoreError::Unavailable("Saved Apple Music account"))?;
    setup.sign_in()?;
    let config = StreamConfig::for_desktop(setup.helper, setup.runtime, setup.profile, None)?;
    // Resolve the subscriber storefront even when normal playback uses an override.
    let catalog = AppleCatalog::new(config.tokens(), None);
    let mut failed = false;
    let mut check = |name: &str, result: CoreResult<bool>| {
        let status = match result {
            Ok(true) => "pass",
            Ok(false) => "empty",
            Err(CoreError::AuthRequired(_)) => "authorization failed",
            Err(CoreError::NotFound(_)) => "unavailable",
            Err(CoreError::Network(_)) => "request failed",
            Err(CoreError::RequestRejected(_)) => "request rejected",
            Err(_) => "error",
        };
        failed |= result.is_err();
        println!("{name}  {status}");
    };
    let query = "Adele";
    let results = catalog.search(query);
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
        let result = catalog.fetch_library_page(section, None).and_then(|first| {
            if let Some(cursor) = first.next {
                let second = catalog.fetch_library_page(section, Some(&cursor))?;
                if second.next.as_ref() == Some(&cursor) {
                    return Err(CoreError::Network("Repeated page cursor".into()));
                }
            }
            Ok(!first.items.is_empty())
        });
        check(section.title(), result);
    }
    let mut found = false;
    let playlists = catalog.fetch_personal_playlists_while(&mut |page| {
        found = !page.playlists.is_empty();
        if found {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    });
    check("Personal playlists", playlists.map(|()| found));
    if let Some(id) = song {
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
            result.map(|feed| !feed.sections.is_empty()),
        );
    }
    if failed {
        Err(CoreError::Unavailable("One or more account checks"))
    } else {
        Ok(())
    }
}
