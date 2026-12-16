use super::*;
use cortland_core::model::{SearchCategory, SearchCursor, SearchSource};

pub(super) const ALL_TYPES: &str = "artists,albums,playlists,songs";
const LIBRARY_LIMIT: usize = 10;

fn key(kind: &str) -> Option<(SearchCategory, SearchSource)> {
    use SearchCategory::*;
    use SearchSource::*;
    Some(match kind {
        "song" => (Songs, Ranked),
        "artist" => (Artists, Ranked),
        "album" => (Albums, Ranked),
        "playlist" => (Playlists, Ranked),
        "songs" => (Songs, Catalog),
        "artists" => (Artists, Catalog),
        "albums" => (Albums, Catalog),
        "playlists" => (Playlists, Catalog),
        "library-songs" => (Songs, Library),
        "library-artists" => (Artists, Library),
        "library-albums" => (Albums, Library),
        "library-playlists" => (Playlists, Library),
        _ => return None,
    })
}

// Use only numeric offsets from the server. Every request is rebuilt on the
// original endpoint with the current search term and credentials.
pub(super) fn cursors(results: &HashMap<String, Page>, previous: u32) -> Vec<SearchCursor> {
    results
        .iter()
        .filter_map(|(kind, page)| {
            let (category, source) = key(kind)?;
            if page.data.is_empty() {
                return None;
            }
            let offset = match &page.next {
                Some(path) => Url::parse(API)
                    .ok()?
                    .join(path)
                    .ok()?
                    .query_pairs()
                    .find(|(k, _)| k == "offset")?
                    .1
                    .parse::<u32>()
                    .ok()?,
                // Library search omits next even when a full page has successors.
                None if source == SearchSource::Library && page.data.len() == LIBRARY_LIMIT => {
                    previous.checked_add(page.data.len() as u32)?
                }
                None => return None,
            };
            (offset > previous).then_some(SearchCursor {
                category,
                source,
                offset,
            })
        })
        .collect()
}

impl AppleCatalog {
    pub(super) fn search_urls(&self, query: &str, types: &str) -> CoreResult<(Url, Url)> {
        let mut url = self.catalog_url(&["search"])?;
        url.query_pairs_mut().extend_pairs([
            ("term", query),
            ("types", types),
            ("limit", "25"),
            ("relate[songs]", "albums"),
            ("include[songs]", "artists"),
            ("include[albums]", "artists"),
        ]);
        let mut web_url = url.clone();
        web_url.set_host(Some(WEB_API_HOST)).unwrap();
        web_url.query_pairs_mut().extend_pairs([
            ("with", "serverBubbles"),
            ("platform", "web"),
            ("omit[resource]", "autos"),
            (
                "fields[artists]",
                "artistBio,artwork,editorialNotes,genreNames,name,url",
            ),
            (
                "fields[albums]",
                "artistName,artwork,audioVariants,contentRating,editorialNotes,genreNames,name,releaseDate",
            ),
            (
                "fields[playlists]",
                "artwork,curatorName,description,editorialNotes,name,releaseDate",
            ),
            ("fields[songs]", TRACK_FIELDS),
        ]);
        Ok((url, web_url))
    }

    pub(super) fn next_search_page(
        &self,
        query: &str,
        cursor: SearchCursor,
        active: &dyn Fn() -> bool,
    ) -> CoreResult<Option<CatalogResults>> {
        if !active() {
            return Ok(None);
        }
        if cursor.source == SearchSource::Library {
            return self.search_library_page(query, Some(cursor), active, &mut |_| {});
        }
        let (group, kind) = match cursor.category {
            SearchCategory::Songs => ("song", "songs"),
            SearchCategory::Albums => ("album", "albums"),
            SearchCategory::Artists => ("artist", "artists"),
            SearchCategory::Playlists => ("playlist", "playlists"),
        };
        let (mut url, token) = if cursor.source == SearchSource::Ranked {
            let (_, mut ranked) = self.search_urls(query, ALL_TYPES)?;
            ranked.query_pairs_mut().append_pair("groups", group);
            (ranked, self.tokens.media_user_token().ok().flatten())
        } else {
            (self.search_urls(query, kind)?.0, None)
        };
        url.query_pairs_mut()
            .append_pair("offset", &cursor.offset.to_string());
        let Some(Response { mut results }): Option<Response<HashMap<String, Page>>> =
            self.request_while(&url, token.as_deref(), None, active)?
        else {
            return Ok(None);
        };
        results.retain(|name, _| key(name) == Some((cursor.category, cursor.source)));
        let mut page = catalog_search_results(results);
        page.next.retain(|next| next.offset > cursor.offset);
        Ok(active().then_some(page))
    }

    pub(super) fn search_library_page(
        &self,
        query: &str,
        cursor: Option<SearchCursor>,
        active: &dyn Fn() -> bool,
        preview: &mut dyn FnMut(CatalogResults),
    ) -> CoreResult<Option<CatalogResults>> {
        if !active() {
            return Ok(None);
        }
        if cortland_core::MusicLink::parse(query).is_some() {
            return Ok(Some(CatalogResults::default()));
        }
        let Some(token) = self.tokens.media_user_token()? else {
            return Ok(Some(CatalogResults::default()));
        };
        let mut url = Url::parse(&format!("{API}/v1/me/library/search")).unwrap();
        url.query_pairs_mut().extend_pairs([
            ("term", query),
            (
                "types",
                "library-artists,library-albums,library-playlists,library-songs",
            ),
            ("limit", &LIBRARY_LIMIT.to_string()),
            ("include[library-artists]", "catalog"),
            ("extend[library-artists]", "inFavorites"),
            ("include[library-albums]", "catalog"),
            ("include[library-playlists]", "catalog"),
            ("include[library-songs]", crate::catalog::LIBRARY_SONG_LINKS),
            ("relate[songs]", "albums"),
            ("include[songs]", "artists"),
        ]);
        if !active() {
            return Ok(None);
        }
        if let Some(cursor) = cursor {
            url.query_pairs_mut()
                .append_pair("offset", &cursor.offset.to_string());
        }
        let Some(Response { mut results }): Option<Response<HashMap<String, Page>>> =
            self.request_while(&url, Some(&token), None, active)?
        else {
            return Ok(None);
        };
        if let Some(cursor) = cursor {
            results.retain(|kind, _| key(kind) == Some((cursor.category, cursor.source)));
        }
        let mut found = CatalogResults {
            next: cursors(&results, cursor.map_or(0, |c| c.offset)),
            ..Default::default()
        };
        for item in [
            "library-artists",
            "library-albums",
            "library-playlists",
            "library-songs",
        ]
        .into_iter()
        .flat_map(|kind| results.remove(kind).unwrap_or_default().data)
        {
            add_library_result(&mut found, item);
        }
        if !active() {
            return Ok(None);
        }
        if found
            .tracks
            .iter()
            .any(|t| t.cloud_upload || needs_catalog_links(t))
        {
            preview(found.clone());
            if !active() {
                return Ok(None);
            }
            self.enrich_library_tracks(&mut found.tracks);
        }
        Ok(active().then_some(found))
    }
}

fn add_library_result(found: &mut CatalogResults, mut item: Resource) {
    if item.kind == "library-songs" {
        found.tracks.push(item.library_song());
    } else if item.kind == "library-artists" {
        let (artist, favorite) = item.library_artist();
        if favorite {
            found.favorite_artist_ids.insert(artist.id.clone());
        }
        found.artists.push(artist);
    } else if item.kind == "library-playlists" {
        // Keep editable library IDs even when the playlist has a public copy.
        if item.attributes.can_edit != Some(true)
            && let Some(catalog) = item.take_catalog()
        {
            return add_catalog_result(found, catalog);
        }
        let playlist = item.collection(Vec::new());
        found
            .library_matches
            .insert(SearchResultId::collection_match(&playlist));
        found.library_playlist_ids.insert(playlist.id.clone());
        found.collections.push(playlist);
    } else if let Some(catalog) = item.take_catalog() {
        add_catalog_result(found, catalog);
    } else if item.kind == "library-albums" {
        found.collections.push(item.collection(Vec::new()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn editable_playlist_keeps_its_library_id_without_duplicating_a_catalog_hit() {
        let public = json!({"type":"playlists","id":"pl.shared","attributes":{"name":"Public"}});
        let mut catalog = CatalogResults::default();
        add_catalog_result(
            &mut catalog,
            serde_json::from_value(public.clone()).unwrap(),
        );
        let mut library = CatalogResults::default();
        let item = serde_json::from_value(json!({
            "type":"library-playlists","id":"p.owned","attributes":{"name":"Personal","canEdit":true},
            "relationships":{"catalog":{"data":[public]}}
        })).unwrap();
        add_library_result(&mut library, item);
        let row = &library.collections[0];
        assert!(row.can_edit_playlist());
        assert_eq!(row.id, "p.owned");
        assert_eq!(row.playlist_catalog_id.as_deref(), Some("pl.shared"));
        assert!(library.library_playlist_ids.contains("p.owned"));
        catalog.apply_library_prior(library);
        assert_eq!(catalog.collections.len(), 1);
        assert!(
            catalog
                .library_matches
                .contains(&SearchResultId::Playlist("pl.shared".into()))
        );
    }

    #[test]
    fn artist_favorite_follows_catalog_identity() {
        let item = serde_json::from_value(json!({
            "type":"library-artists", "id":"r.a", "attributes":{"name":"A","inFavorites":true},
            "relationships":{"catalog":{"data":[{"id":"42","type":"artists","attributes":{"name":"A"}}]}}
        })).unwrap();
        let mut found = CatalogResults::default();
        add_library_result(&mut found, item);
        assert_eq!(found.artists[0].id, "42");
        let mut catalog = CatalogResults::default();
        catalog.apply_library_prior(found);
        assert!(catalog.favorite_artist_ids.contains("42"));
    }

    #[test]
    fn cloud_upload_search_keeps_unmatched_artist_and_album() {
        let mut found = CatalogResults::default();
        for (kind, id) in [
            ("library-artists", "r.artist"),
            ("library-albums", "l.album"),
        ] {
            let item = serde_json::from_value(json!({
                "type":kind, "id":id, "attributes":{"name":"Personal"},
                "relationships":{"catalog":{"data":[]}}
            }))
            .unwrap();
            add_library_result(&mut found, item);
        }
        assert_eq!(found.artists[0].id, "r.artist");
        assert_eq!(found.collections[0].id, "l.album");
        assert!(found.library_playlist_ids.is_empty());
    }

    fn group(kind: &str, count: usize, next: Option<&str>) -> HashMap<String, Page> {
        let item = json!({"type":"albums","id":"1"});
        let page = serde_json::from_value(json!({"data":vec![item;count],"next":next})).unwrap();
        HashMap::from([(kind.to_owned(), page)])
    }

    #[test]
    fn page_offsets_are_per_group_and_must_advance() {
        let ranked = group(
            "album",
            25,
            Some("/v1/catalog/us/search?groups=album&offset=26&term=ignored"),
        );
        assert_eq!(
            cursors(&ranked, 0),
            [SearchCursor {
                category: SearchCategory::Albums,
                source: SearchSource::Ranked,
                offset: 26
            }]
        );
        assert!(cursors(&ranked, 26).is_empty());
        assert!(cursors(&group("songs", 1, Some("?offset=invalid")), 0).is_empty());
        assert!(cursors(&group("top", 1, Some("?offset=5")), 0).is_empty());
        assert!(cursors(&group("songs", 0, Some("?offset=50")), 25).is_empty());
        assert_eq!(
            cursors(&group("songs", 1, Some("?offset=5")), 0)[0].source,
            SearchSource::Catalog
        );
    }

    #[test]
    fn library_only_probes_again_after_full_pages() {
        assert_eq!(
            cursors(&group("library-songs", 10, None), 10),
            [SearchCursor {
                category: SearchCategory::Songs,
                source: SearchSource::Library,
                offset: 20
            }]
        );
        assert!(cursors(&group("library-songs", 9, None), 10).is_empty());
        assert!(cursors(&group("library-songs", 10, None), u32::MAX).is_empty());
    }
}
