use super::*;
use cortland_core::LibraryItem;

const CATALOG_OPTIONS: &[(&str, &str)] = &[("include", "catalog")];
const SONG_OPTIONS: &[(&str, &str)] = &[
    ("include", "catalog"),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
    ("fields[songs]", LIBRARY_CATALOG_TRACK_FIELDS),
];
const RECENT_OPTIONS: &[(&str, &str)] = &[
    ("include[library-albums]", "catalog"),
    ("include[library-artists]", "catalog"),
    ("include[library-songs]", "catalog"),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
];
const ALBUM_TRACKS_OPTIONS: &[(&str, &str)] = &[
    ("include[library-songs]", "catalog"),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
    ("fields[songs]", LIBRARY_CATALOG_TRACK_FIELDS),
];

impl AppleCatalog {
    pub(super) fn library_token(&self) -> CoreResult<String> {
        self.tokens.media_user_token()?.ok_or_else(|| {
            CoreError::AuthRequired("Connect Apple Music to browse your library".into())
        })
    }

    pub(super) fn library_url(segments: &[&str], options: &[(&str, &str)]) -> Url {
        let mut url = Url::parse(API).unwrap();
        url.path_segments_mut()
            .unwrap()
            .extend(["v1", "me", "library"])
            .extend(segments);
        url.query_pairs_mut().extend_pairs(options.iter().copied());
        url
    }

    pub(super) fn library_endpoint(
        section: LibrarySection,
    ) -> (&'static str, &'static [(&'static str, &'static str)]) {
        match section {
            LibrarySection::RecentlyAdded => ("recently-added", RECENT_OPTIONS),
            LibrarySection::Artists => ("artists", CATALOG_OPTIONS),
            LibrarySection::Albums => ("albums", CATALOG_OPTIONS),
            LibrarySection::Songs => ("songs", SONG_OPTIONS),
        }
    }

    pub(super) fn library_page(
        &self,
        section: LibrarySection,
        cursor: Option<&str>,
        preview: Option<&mut dyn FnMut(LibraryPage)>,
    ) -> CoreResult<LibraryPage> {
        let token = self.library_token()?;
        let (endpoint, options) = Self::library_endpoint(section);
        let url = if let Some(path) = cursor {
            if !path.starts_with(&format!("/v1/me/library/{endpoint}?")) {
                return Err(CoreError::Network(
                    "Invalid Apple Music library cursor".into(),
                ));
            }
            continuation_url(path, options)?
        } else {
            Self::library_url(&[endpoint], options)
        };
        let page: Page = self.request(&url, Some(&token))?;
        let mut items = library_items(page.data);
        let song_needs_links = |item: &LibraryItem| matches!(item, LibraryItem::Song(track) if !track.id.starts_with("i.") && needs_catalog_links(track));
        let mut tracks: Vec<_> = items
            .iter()
            .filter(|item| song_needs_links(item))
            .filter_map(|item| match item {
                LibraryItem::Song(track) => Some(track.clone()),
                _ => None,
            })
            .collect();
        if cursor.is_none()
            && !tracks.is_empty()
            && let Some(publish) = preview
        {
            publish(LibraryPage {
                items: items.clone(),
                next: page.next.clone(),
            });
        }
        self.enrich_library_tracks(&mut tracks);
        for (item, track) in items
            .iter_mut()
            .filter(|item| song_needs_links(item))
            .zip(tracks)
        {
            *item = LibraryItem::Song(track);
        }
        Ok(LibraryPage {
            items,
            next: page.next,
        })
    }

    pub(super) fn library_album_url(id: &str) -> Url {
        let mut options = vec![
            ("include", "catalog,tracks"),
            ("include[albums]", "record-labels"),
        ];
        options.extend_from_slice(ALBUM_TRACKS_OPTIONS);
        Self::library_url(&["albums", id], &options)
    }

    pub(super) fn library_artist_url(id: &str) -> Url {
        Self::library_url(&["artists", id], &[("include", "albums")])
    }

    pub(super) fn library_album(
        &self,
        id: &str,
        mut preview: Option<&mut dyn FnMut(Collection)>,
    ) -> CoreResult<Collection> {
        let token = self.library_token()?;
        let url = Self::library_album_url(id);
        let mut album = first(self.request(&url, Some(&token))?, id)?;
        let page = album.relationships.remove("tracks").unwrap_or_default();
        if page.next.is_some()
            && let Some(publish) = preview.as_mut()
        {
            publish(library_album_summary(&album, Vec::new()));
        }
        let songs = self.pages_with_query(page, Some(&token), ALBUM_TRACKS_OPTIONS)?;
        let mut tracks: Vec<_> = songs
            .iter()
            .filter_map(Resource::library_album_track)
            .collect();
        if let Some(publish) = preview
            && tracks.iter().any(needs_catalog_links)
        {
            // The album is complete. Optional catalog links cannot change track order.
            publish(library_album_summary(&album, tracks.clone()));
        }
        self.enrich_library_tracks(&mut tracks);
        Ok(library_album_summary(&album, tracks))
    }

    pub(super) fn library_album_catalog_id(&self, id: &str) -> CoreResult<Option<String>> {
        let token = self.library_token()?;
        let url = Self::library_url(&["albums", id], CATALOG_OPTIONS);
        Ok(first(
            self.request::<Page>(&url, Some(&token))?
                .resolve_resources(),
            id,
        )?
        .catalog_id())
    }

    pub(super) fn library_artist(&self, id: &str) -> CoreResult<ArtistPage> {
        let token = self.library_token()?;
        let url = Self::library_artist_url(id);
        let mut resource = first(self.request(&url, Some(&token))?, id)?;
        let albums = self.pages(
            resource.relationships.remove("albums").unwrap_or_default(),
            Some(&token),
        )?;
        let mut page = ArtistPage {
            artist: resource.artist(),
            collections: Vec::new(),
            tracks: Vec::new(),
            top_songs_complete: true,
        };
        // Library artists provide one mixed albums relationship.
        let (singles, albums) = albums.into_iter().partition(Resource::is_single_or_ep);
        append_artist_releases(&mut page.artist.albums, &mut page.collections, albums);
        append_artist_releases(
            &mut page.artist.singles_and_eps,
            &mut page.collections,
            singles,
        );
        Ok(page)
    }
}

fn library_items(resources: Vec<Resource>) -> Vec<LibraryItem> {
    resources
        .into_iter()
        .filter_map(|mut item| match item.kind.as_str() {
            "library-albums" => Some(LibraryItem::Collection(library_album_summary(
                &item,
                Vec::new(),
            ))),
            "library-playlists" => Some(LibraryItem::Collection(item.collection(Vec::new()))),
            "library-artists" => Some(LibraryItem::Artist(
                item.take_catalog().unwrap_or(item).artist(),
            )),
            "library-songs" => Some(LibraryItem::Song(item.library_song())),
            _ => None,
        })
        .collect()
}

fn library_album_summary(album: &Resource, tracks: Vec<Track>) -> Collection {
    let mut collection = album.collection(tracks);
    if let Some(catalog_resource) = album.related("catalog").find(|item| item.kind == "albums") {
        let catalog = catalog_resource.collection(Vec::new());
        collection.artist_id = catalog.artist_id.or(collection.artist_id);
        collection.artist_credits = catalog.artist_credits;
        collection.release_year = catalog.release_year.or(collection.release_year);
        collection.release_date = catalog.release_date.or(collection.release_date);
        collection.genre = catalog.genre.or(collection.genre);
        let compilation = collection
            .album_details
            .as_ref()
            .is_some_and(|info| info.compilation);
        collection.album_details = catalog.album_details;
        if let Some(info) = collection.album_details.as_mut() {
            info.compilation |= compilation;
        }
        collection.editorial_notes = catalog.editorial_notes;
        collection.qualities = catalog.qualities;
        if collection.artwork_url.is_none() && catalog.artwork_url.is_some() {
            collection.artwork_url = catalog.artwork_url;
            collection.palette = catalog.palette;
        }
    }
    collection
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn library_album_publishes_complete_disc_order_before_optional_links() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(
                String::new(),
                Some("listener".into()),
            )),
            Some("us".into()),
        );
        let response = br#"{"data":[{"type":"library-albums","id":"l.album","relationships":{
            "tracks":{"data":[
                {"type":"library-songs","id":"i.b","attributes":{"trackNumber":2,"playParams":{"catalogId":"22"}}},
                {"type":"library-songs","id":"i.a","attributes":{"trackNumber":1,"playParams":{"catalogId":"11"}}}
            ]}
        }}]}"#;
        catalog
            .responses
            .get_or_fetch(
                AppleCatalog::library_album_url("l.album").as_str(),
                Some("listener"),
                USER_TTL,
                || Ok(response.to_vec()),
            )
            .unwrap();
        let mut published = Vec::new();
        let album = catalog
            .library_album("l.album", Some(&mut |page| published.push(page)))
            .unwrap();
        assert_eq!(published.len(), 1);
        assert_eq!(published[0].tracks, album.tracks);
        assert_eq!(
            album
                .tracks
                .iter()
                .map(|track| track.id.as_str())
                .collect::<Vec<_>>(),
            ["11", "22"]
        );
    }

    #[test]
    fn library_preview_keeps_order_and_cursor_before_links_arrive() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(
                String::new(),
                Some("user".into()),
            )),
            Some("us".into()),
        );
        let url = AppleCatalog::library_url(&["songs"], SONG_OPTIONS);
        let body = br#"{"next":"next-page","data":[
            {"id":"i.a","type":"library-songs","attributes":{"playParams":{"catalogId":"123"}}},
            {"id":"i.b","type":"library-songs","attributes":{"name":"Imported"}}
        ]}"#;
        catalog.responses.put(
            url.as_str(),
            Some("user"),
            0,
            USER_TTL,
            Arc::new(body.to_vec()),
        );
        let mut early = None;
        let page = catalog
            .fetch_library_page_progressively(LibrarySection::Songs, None, &mut |page| {
                assert!(early.replace(page).is_none());
            })
            .unwrap();
        for page in [early.unwrap(), page] {
            assert_eq!(page.next.as_deref(), Some("next-page"));
            assert!(
                matches!(page.items.as_slice(), [LibraryItem::Song(a), LibraryItem::Song(b)] if a.id == "123" && b.id == "i.b")
            );
        }
    }

    #[test]
    fn library_items_keep_mixed_addition_order_and_library_album_identity() {
        let page: Page = serde_json::from_str(
            r#"{"data":[
                {"id":"p.favorite","type":"library-playlists","attributes":{"name":"Playlist"}},
                {"id":"i.saved","type":"library-songs","attributes":{"name":"Song","playParams":{"catalogId":"123"}}},
                {"id":"l.saved","type":"library-albums","attributes":{"name":"Album"},"relationships":{
                    "catalog":{"data":[{"id":"456","type":"albums","attributes":{
                        "releaseDate":"2024-10-28","recordLabel":"Example Records","contentRating":"explicit","isCompilation":true
                    }}]}
                }},
                {"id":"i.imported","type":"library-songs","attributes":{"name":"Imported song"}}
            ]}"#,
        )
        .unwrap();
        let items = library_items(page.data);
        assert!(matches!(
            items.as_slice(),
            [
                LibraryItem::Collection(playlist),
                LibraryItem::Song(song),
                LibraryItem::Collection(album),
                LibraryItem::Song(imported)
            ] if playlist.kind == CollectionKind::Playlist
                && song.id == "123"
                && album.id == "l.saved"
                && album.is_explicit()
                && album.album_details.as_ref().is_some_and(|info| info.compilation)
                && album.release_year == Some(2024)
                && album.album_details.as_deref().and_then(|details| details.record_label.as_deref())
                    == Some("Example Records")
                && imported.id == "i.imported"
        ));
    }
}
