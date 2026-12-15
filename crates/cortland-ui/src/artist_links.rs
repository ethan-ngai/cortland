//! Resolve profile links only. Library resources retain their playback and edit identities.
use super::*;
use crate::metadata::search_key;

#[derive(Default)]
pub(super) struct ArtistLinks {
    resolved: HashMap<String, Option<String>>,
    pending: HashMap<String, Option<OpenArtist>>,
    failed: HashSet<String>,
}

struct OpenArtist {
    epoch: u64,
    fallback: Option<String>,
}

fn profile(name: &str, artists: Vec<Artist>) -> Option<Artist> {
    let key = search_key(name.trim());
    if key.is_empty() || matches!(key.as_str(), "unknown artist" | "various artists") {
        return None;
    }
    let mut matches = artists
        .into_iter()
        .enumerate()
        .filter(|(_, artist)| !artist.id.is_empty() && search_key(artist.name.trim()) == key);
    let (rank, first) = matches.next()?;
    // Some names have a second, bare catalog entry. Require both editorial
    // evidence and first place before preferring a profile over a namesake.
    for (_, other) in matches {
        if other.id != first.id
            && (rank != 0
                || first.artwork_url.is_none()
                || first.bio.as_ref().is_none_or(|bio| bio.trim().is_empty())
                || other.artwork_url.is_some()
                || other.bio.is_some())
        {
            return None;
        }
    }
    Some(first)
}

impl CortlandApp {
    pub(crate) fn linked_artist(&self, name: &str) -> Option<&Artist> {
        let id = self
            .library_pages
            .links
            .resolved
            .get(&search_key(name.trim()))?
            .as_ref()?;
        self.library.artist(id)
    }

    pub(crate) fn demand_artist_link(&self, name: &str, cx: &Context<Self>) -> Option<AnyElement> {
        let key = search_key(name.trim());
        let links = &self.library_pages.links;
        if !self.is_live()
            || key.is_empty()
            || links.resolved.contains_key(&key)
            || links.failed.contains(&key)
            || links.pending.contains_key(&key)
        {
            return None;
        }
        let app = cx.weak_entity();
        let name = name.to_owned();
        Some(
            viewport_intent(rems(4.), move |cx| {
                let _ = app.update(cx, |app, cx| app.lookup_library_artist(&name, None, cx));
            })
            .into_any_element(),
        )
    }

    pub(crate) fn open_library_artist(
        &mut self,
        name: &str,
        fallback: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        let open = OpenArtist {
            epoch: self.navigation_epoch,
            fallback: fallback.map(str::to_owned),
        };
        self.lookup_library_artist(name, Some(open), cx);
    }

    fn lookup_library_artist(
        &mut self,
        name: &str,
        open: Option<OpenArtist>,
        cx: &mut Context<Self>,
    ) {
        let key = search_key(name.trim());
        let links = &mut self.library_pages.links;
        if let Some(found) = links.resolved.get(&key) {
            if let Some(open) = open
                && let Some(target) = found.clone().or(open.fallback)
            {
                self.select_artist(&target, cx);
            }
            return;
        }
        if let Some(pending) = links.pending.get_mut(&key) {
            if open.is_some() {
                *pending = open;
            }
            return;
        }
        if open.is_none() && links.pending.len() >= 4 {
            return;
        }
        links.pending.insert(key.clone(), open);
        let name = name.trim().to_owned();
        self.catalog_request(
            cx,
            move |provider| {
                provider
                    .search_artists(&name)
                    .map(|artists| profile(&name, artists))
            },
            move |app, result, cx| {
                let links = &mut app.library_pages.links;
                let open = links.pending.remove(&key).flatten();
                let failed = result.is_err();
                let artist = result.ok().flatten();
                let id = artist.as_ref().map(|a| a.id.clone());
                if failed {
                    // A click can retry. Avoid retrying on every repaint while offline.
                    links.failed.insert(key);
                } else {
                    links.resolved.insert(key, id.clone());
                }
                if let Some(artist) = artist {
                    app.enqueue_cover(
                        &artist.portrait_id,
                        artist.artwork_url.as_deref(),
                        live_catalog::CoverUse::Card,
                    );
                    app.library.upsert_artist(artist, false);
                }
                if let Some(open) = open
                    && open.epoch == app.navigation_epoch
                    && let Some(target) = id.or(open.fallback)
                {
                    app.select_artist(&target, cx);
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::{profile, sample_library};

    #[test]
    fn exact_name_requires_unique_identity_or_clear_leading_profile() {
        let mut artist = sample_library().artists()[0].clone();
        artist.name = "The Weeknd".into();
        artist.artwork_url = Some("portrait".into());
        artist.bio = Some("Biography".into());
        let mut other = artist.clone();
        other.id = "other".into();
        assert!(profile("Weeknd", vec![artist.clone()]).is_none());
        assert!(profile("The Weeknd", vec![artist.clone(), other.clone()]).is_none());
        other.artwork_url = None;
        other.bio = None;
        assert!(profile("The Weeknd", vec![other.clone(), artist.clone()]).is_none());
        assert_eq!(
            profile(" THE WEEKND ", vec![artist.clone(), other]),
            Some(artist)
        );
    }
}
