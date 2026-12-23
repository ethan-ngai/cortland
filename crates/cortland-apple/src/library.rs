use super::*;
use cortland_core::LibraryItem;
use std::time::Instant;

const CATALOG_OPTIONS: &[(&str, &str)] = &[("include", "catalog")];
const LIBRARY_PAGE_CATALOG_OPTIONS: &[(&str, &str)] = &[("include", "catalog"), ("limit", "100")];
const SONG_OPTIONS: &[(&str, &str)] = &[
    ("include", LIBRARY_SONG_LINKS),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
    ("fields[songs]", LIBRARY_CATALOG_TRACK_FIELDS),
    ("limit", "100"),
];
const RECENT_OPTIONS: &[(&str, &str)] = &[
    ("include[library-albums]", "catalog"),
    ("include[library-artists]", "catalog"),
    ("extend[library-artists]", "inFavorites"),
    ("include[library-songs]", crate::catalog::LIBRARY_SONG_LINKS),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
];
const ALBUM_TRACKS_OPTIONS: &[(&str, &str)] = &[
    ("include[library-songs]", crate::catalog::LIBRARY_SONG_LINKS),
    ("relate[songs]", "albums"),
    ("include[songs]", "artists"),
    ("fields[songs]", LIBRARY_CATALOG_TRACK_FIELDS),
];

#[derive(serde::Deserialize, Default)]
struct LibraryBatch {
    data: Vec<Resource>,
    next: Option<String>,
    meta: Option<LibraryMeta>,
}

#[derive(serde::Deserialize)]
struct LibraryMeta {
    total: Option<u64>,
}

// Offset paging can silently lose a row after a deletion, or repeat a row after
// an insertion. Read one overlapping resource and compare before mapping to
// catalog IDs (two different library resources may share a catalog ID).
#[derive(serde::Serialize, serde::Deserialize)]
struct LibraryCursor {
    path: String,
    kind: String,
    id: String,
    total: Option<u64>,
}

/// Continuation pages to read together while a whole section is loading.
const READ_AHEAD: u64 = 4;
/// A continuation requested this soon after its page is a full load, not scrolling.
const FULL_LOAD_GAP: Duration = Duration::from_millis(250);

/// Detects a full library load from the time between consecutive pages.
#[derive(Default)]
pub(crate) struct LibraryRun {
    served: Option<Instant>,
    predicted: Option<Url>,
    stopped: bool,
}

impl LibraryRun {
    /// Whether to read more pages with this one. Stops for this load if Apple's
    /// continuation URLs differ from the predicted ones.
    fn start(&mut self, url: &Url, now: Instant) -> bool {
        if let Some(predicted) = self.predicted.take()
            && predicted.path() == url.path()
            && predicted != *url
        {
            self.stopped = true;
        }
        !self.stopped
            && self
                .served
                .is_some_and(|served| now.saturating_duration_since(served) < FULL_LOAD_GAP)
    }
}

/// Continuations that follow `url`. Each one overlaps its predecessor by a row.
fn following_pages(url: &Url, total: u64) -> CoreResult<Vec<Url>> {
    let start = page_offset(url)?;
    let Some(limit) = url
        .query_pairs()
        .find(|(key, _)| key == "limit")
        .and_then(|(_, value)| value.parse::<u64>().ok())
        .filter(|limit| *limit > 1)
    else {
        return Ok(Vec::new());
    };
    Ok((1..READ_AHEAD)
        .filter_map(|page| start.checked_add(page * (limit - 1)))
        // The overlapping row alone is not another page.
        .take_while(|offset| offset + 1 < total)
        .map(|offset| {
            let pairs: Vec<_> = url
                .query_pairs()
                .map(|(key, value)| {
                    let value = if key == "offset" {
                        offset.to_string()
                    } else {
                        value.into_owned()
                    };
                    (key.into_owned(), value)
                })
                .collect();
            let mut next = url.clone();
            next.query_pairs_mut().clear().extend_pairs(pairs);
            next
        })
        .collect())
}

fn invalid_cursor() -> CoreError {
    CoreError::Network("Invalid Apple Music library cursor".into())
}

impl LibraryBatch {
    fn total(&self, previous: Option<&LibraryCursor>) -> Option<u64> {
        self.meta
            .as_ref()
            .and_then(|meta| meta.total)
            .or_else(|| previous.and_then(|p| p.total))
    }

    fn validate_songs(&self, url: &Url, previous: Option<&LibraryCursor>) -> CoreResult<()> {
        // Count raw rows including the overlap. Catalog matches, unavailable
        // entries and personal uploads all consume one Apple offset.
        let start = if previous.is_some() {
            page_offset(url)?
        } else {
            0
        };
        let end = start
            .checked_add(self.data.len() as u64)
            .ok_or_else(invalid_cursor)?;
        let total = self.total(previous);
        if total.is_some_and(|n| end > n || (end < n) != self.next.is_some()) {
            return Err(CoreError::LibraryChanged);
        }
        if let Some(path) = &self.next {
            let next = continuation_url(path, &[])?;
            if !path.starts_with("/v1/me/library/songs?") || page_offset(&next)? != end {
                return Err(invalid_cursor());
            }
        }
        Ok(())
    }
}

fn page_offset(url: &Url) -> CoreResult<u64> {
    let mut offsets = url.query_pairs().filter(|(k, _)| k == "offset");
    let (_, value) = offsets.next().ok_or_else(invalid_cursor)?;
    if offsets.next().is_some() {
        return Err(invalid_cursor());
    }
    value.parse().map_err(|_| invalid_cursor())
}

impl LibraryCursor {
    fn url(&self, section: LibrarySection) -> CoreResult<Url> {
        let (endpoint, options) = AppleCatalog::library_endpoint(section);
        if !self
            .path
            .starts_with(&format!("/v1/me/library/{endpoint}?"))
        {
            return Err(invalid_cursor());
        }
        let mut url = continuation_url(&self.path, options)?;
        let start = page_offset(&url)?
            .checked_sub(1)
            .ok_or_else(invalid_cursor)?;
        let mut pairs: Vec<_> = url.query_pairs().into_owned().collect();
        // A one-row page needs room for both the boundary and one new item.
        for (key, value) in &mut pairs {
            if key == "offset" {
                *value = start.to_string();
            } else if key == "limit" && value == "1" {
                *value = "2".into();
            }
        }
        url.query_pairs_mut().clear().extend_pairs(pairs);
        Ok(url)
    }

    fn accept(previous: Option<&Self>, page: &mut LibraryBatch) -> CoreResult<Option<String>> {
        let total = page.meta.as_ref().and_then(|meta| meta.total);
        if let Some(previous) = previous {
            if previous.total.zip(total).is_some_and(|(a, b)| a != b)
                || !page
                    .data
                    .first()
                    .is_some_and(|row| row.id == previous.id && row.kind == previous.kind)
            {
                return Err(CoreError::LibraryChanged);
            }
            page.data.remove(0);
        }
        let Some(path) = page.next.take() else {
            return Ok(None);
        };
        let last = page.data.last().ok_or_else(invalid_cursor)?;
        serde_json::to_string(&Self {
            path,
            kind: last.kind.clone(),
            id: last.id.clone(),
            total: total.or_else(|| previous.and_then(|p| p.total)),
        })
        .map(Some)
        .map_err(|_| invalid_cursor())
    }
}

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
            LibrarySection::Artists => (
                "artists",
                &[
                    ("include", "catalog"),
                    ("extend", "inFavorites"),
                    ("limit", "100"),
                ],
            ),
            LibrarySection::Albums => ("albums", LIBRARY_PAGE_CATALOG_OPTIONS),
            LibrarySection::Songs => ("songs", SONG_OPTIONS),
        }
    }

    fn page_request(
        section: LibrarySection,
        cursor: Option<&str>,
        limit: Option<u8>,
    ) -> CoreResult<(Url, Option<LibraryCursor>)> {
        if limit.is_some_and(|n| !(1..=100).contains(&n) || cursor.is_some()) {
            return Err(invalid_cursor());
        }
        let previous: Option<LibraryCursor> = cursor
            .map(serde_json::from_str)
            .transpose()
            .map_err(|_| invalid_cursor())?;
        let url = if let Some(previous) = &previous {
            previous.url(section)?
        } else {
            let (endpoint, options) = Self::library_endpoint(section);
            let mut url = Self::library_url(&[endpoint], &[]);
            url.query_pairs_mut().extend_pairs(
                options
                    .iter()
                    .copied()
                    .filter(|(k, _)| *k != "limit" || limit.is_none()),
            );
            if let Some(limit) = limit {
                url.query_pairs_mut()
                    .append_pair("limit", &limit.to_string());
            }
            url
        };
        Ok((url, previous))
    }

    pub(super) fn library_page(
        &self,
        section: LibrarySection,
        cursor: Option<&str>,
        preview: Option<&mut dyn FnMut(LibraryPage)>,
    ) -> CoreResult<LibraryPage> {
        let (url, previous) = Self::page_request(section, cursor, None)?;
        self.read_library_page(url, previous.as_ref(), preview)
    }

    /// Scan one raw songs page without starting catalog enrichment, file
    /// matching, playback or attachment requests for individual tracks.
    pub fn library_uploads(
        &self,
        cursor: Option<&str>,
        limit: Option<u8>,
    ) -> CoreResult<crate::LibraryUploads> {
        let (mut url, previous) = Self::page_request(LibrarySection::Songs, cursor, limit)?;
        if !url.query_pairs().any(|(key, _)| key == "extend") {
            url.query_pairs_mut().append_pair("extend", "inFavorites");
        }
        let (page, next) = self.library_batch(url, previous.as_ref())?;
        let scanned = page.data.len();
        let total = page.total(previous.as_ref());
        let items = page
            .data
            .into_iter()
            .filter(Resource::has_cloud_playback)
            .map(crate::LibraryUpload::try_from)
            .collect::<CoreResult<_>>()?;
        Ok(crate::LibraryUploads {
            items,
            next,
            scanned,
            total,
        })
    }

    /// Exercise the normal continuation path in small libraries without
    /// changing page sizes for interactive browsing or prefetching.
    pub fn sample_library_page(&self, section: LibrarySection) -> CoreResult<LibraryPage> {
        let (url, _) = Self::page_request(section, None, Some(1))?;
        self.read_library_page(url, None, None)
    }

    fn library_batch(
        &self,
        url: Url,
        previous: Option<&LibraryCursor>,
    ) -> CoreResult<(LibraryBatch, Option<String>)> {
        let token = self.library_token()?;
        let mut page: LibraryBatch = self.request(&url, Some(&token))?;
        if url.path() == "/v1/me/library/songs" {
            page.validate_songs(&url, previous)?;
        }
        let next = LibraryCursor::accept(previous, &mut page)?;
        Ok((page, next))
    }

    fn read_library_page(
        &self,
        url: Url,
        previous: Option<&LibraryCursor>,
        preview: Option<&mut dyn FnMut(LibraryPage)>,
    ) -> CoreResult<LibraryPage> {
        let (page, next) = self.library_batch_ahead(url, previous)?;
        let mut items = library_items(page.data);
        let song_needs_links = |item: &LibraryItem| matches!(item, LibraryItem::Song(track) if track.cloud_upload || needs_catalog_links(track));
        let mut tracks: Vec<_> = items
            .iter()
            .filter(|item| song_needs_links(item))
            .filter_map(|item| match item {
                LibraryItem::Song(track) => Some(track.clone()),
                _ => None,
            })
            .collect();
        if previous.is_none()
            && !tracks.is_empty()
            && let Some(publish) = preview
        {
            publish(LibraryPage {
                items: items.clone(),
                next: next.clone(),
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
        self.library_run.lock().unwrap().served = next.is_some().then(Instant::now);
        Ok(LibraryPage { items, next })
    }

    /// Reads the next few pages alongside this one during a full load. They wait
    /// in the response cache, where each still passes the same overlap and total
    /// checks when its own cursor asks for it.
    fn library_batch_ahead(
        &self,
        url: Url,
        previous: Option<&LibraryCursor>,
    ) -> CoreResult<(LibraryBatch, Option<String>)> {
        let full_load = {
            let mut run = self.library_run.lock().unwrap();
            if previous.is_none() {
                *run = LibraryRun::default();
            }
            run.start(&url, Instant::now())
        };
        let Some(total) = previous
            .and_then(|previous| previous.total)
            .filter(|_| full_load)
        else {
            return self.library_batch(url, previous);
        };
        let token = self.library_token()?;
        let following = following_pages(&url, total)?;
        self.library_run.lock().unwrap().predicted = following.first().cloned();
        if self
            .responses
            .lookup(url.as_str(), Some(&token))
            .0
            .is_some()
        {
            return self.library_batch(url, previous);
        }
        std::thread::scope(|scope| {
            for next in &following {
                let token = &token;
                scope.spawn(move || {
                    let read = self.request::<serde::de::IgnoredAny>(next, Some(token));
                    if read.is_err() {
                        // Apple may be limiting this client, so finish one page at a time.
                        // The failure is not cached. Its own cursor retries and reports it.
                        self.library_run.lock().unwrap().stopped = true;
                    }
                });
            }
            self.library_batch(url, previous)
        })
    }

    pub(super) fn library_album_url(id: &str) -> Url {
        let mut options = vec![
            ("include", "catalog,tracks,artists"),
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
        let mut collection = library_album_summary(&album, tracks);
        if album.catalog_id().is_none()
            && let Some(tags) = collection
                .tracks
                .iter()
                .find_map(|track| self.upload_tags(track))
        {
            if collection.release_date.is_none()
                && let Some(date) = tags.release_date
            {
                collection.release_year = date.get(..4).and_then(|year| year.parse().ok());
                collection.release_date = Some(date);
            }
            if let Some(copyright) = tags.copyright {
                collection
                    .album_details
                    .get_or_insert_with(Default::default)
                    .copyright
                    .get_or_insert(copyright);
            }
        }
        Ok(collection)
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
        .filter_map(|item| match item.kind.as_str() {
            "library-albums" => Some(LibraryItem::Collection(library_album_summary(
                &item,
                Vec::new(),
            ))),
            "library-playlists" => Some(LibraryItem::Collection(item.collection(Vec::new()))),
            "library-artists" => {
                let (artist, favorite) = item.library_artist();
                Some(LibraryItem::Artist { artist, favorite })
            }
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
    fn uploads_keep_the_raw_cursor_across_empty_pages_without_enrichment() {
        let catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(
                String::new(),
                Some("user".into()),
            )),
            Some("us".into()),
        )
        .with_upload_metadata(|_| panic!("scan must not open a local original"));
        let seed = |cursor: Option<&str>, limit, body: serde_json::Value| {
            let (mut url, _) =
                AppleCatalog::page_request(LibrarySection::Songs, cursor, limit).unwrap();
            url.query_pairs_mut().append_pair("extend", "inFavorites");
            catalog.responses.put(
                url.as_str(),
                Some("user"),
                0,
                USER_TTL,
                Arc::new(serde_json::to_vec(&body).unwrap()),
            );
        };
        let song = |id: &str| {
            serde_json::json!({"id":id,"type":"library-songs","attributes":{
                "playParams":{"id":id,"kind":"song","isLibrary":true},"hasLyrics":false,"inFavorites":true
            }})
        };
        let mut linked = song("i.catalog");
        linked["relationships"] =
            serde_json::json!({"catalog":{"data":[{"id":"123","type":"songs"}]}});
        let mut invalid = song("i.invalid");
        invalid["attributes"]["playParams"]["id"] = serde_json::json!("i.other");
        seed(
            None,
            Some(2),
            serde_json::json!({
                "data":[linked,invalid], "meta":{"total":3},
                "next":"/v1/me/library/songs?limit=2&offset=2"
            }),
        );
        let first = catalog.library_uploads(None, Some(2)).unwrap();
        assert!(first.items.is_empty());
        assert_eq!(first.scanned, 2);
        let cursor = first.next.as_deref().unwrap();
        assert!(catalog.library_uploads(Some(cursor), Some(1)).is_err());
        seed(
            Some(cursor),
            None,
            serde_json::json!({"data":[invalid,song("i.upload")]}),
        );
        let last = catalog.library_uploads(Some(cursor), None).unwrap();
        assert_eq!(last.scanned, 1);
        assert_eq!(last.total, Some(3));
        assert!(last.next.is_none());
        assert_eq!(last.items.len(), 1);
        assert_eq!(last.items[0].track.id, "i.upload");
        assert_eq!(last.items[0].in_favorites, Some(true));
        assert_eq!(last.items[0].library_has_lyrics, Some(false));
    }

    #[test]
    fn song_pages_reject_skips_repeats_and_premature_end() {
        let url = AppleCatalog::library_url(&["songs"], SONG_OPTIONS);
        let mut page = songs_page(&[1, 2, 3], 0, 2);
        for path in [
            "/v1/me/library/songs?offset=1",
            "/v1/me/library/songs?offset=3",
            "/v1/me/library/songs?offset=2&offset=2",
            "/v1/me/library/albums?offset=2",
        ] {
            page.next = Some(path.into());
            assert!(page.validate_songs(&url, None).is_err());
        }
        page.next = None;
        page.meta = Some(LibraryMeta { total: Some(3) });
        assert!(matches!(
            page.validate_songs(&url, None),
            Err(CoreError::LibraryChanged)
        ));
        page.meta = Some(LibraryMeta { total: Some(2) });
        page.next = Some("/v1/me/library/songs?offset=2".into());
        assert!(matches!(
            page.validate_songs(&url, None),
            Err(CoreError::LibraryChanged)
        ));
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
        let body = br#"{"next":"/v1/me/library/songs?offset=2","data":[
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
            let cursor: LibraryCursor =
                serde_json::from_str(page.next.as_deref().unwrap()).unwrap();
            assert_eq!(cursor.path, "/v1/me/library/songs?offset=2");
            assert_eq!(cursor.id, "i.b");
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

    #[derive(Default)]
    struct Server {
        requests: Vec<String>,
        active: usize,
        peak: usize,
        failed: bool,
    }

    /// Serves `total` songs through Apple's paging rules without a network.
    fn served_library(
        total: usize,
        delay: Duration,
        fail_at: Option<u64>,
    ) -> (AppleCatalog, Arc<Mutex<Server>>) {
        let mut catalog = AppleCatalog::new(
            Arc::new(crate::StaticTokenProvider::new(
                "developer".into(),
                Some("user".into()),
            )),
            Some("us".into()),
        );
        let server = Arc::new(Mutex::new(Server::default()));
        let state = server.clone();
        catalog.agent = ureq::Agent::config_builder()
            .http_status_as_error(false)
            .middleware(
                move |request: ureq::http::Request<ureq::SendBody>,
                      _: ureq::middleware::MiddlewareNext| {
                    let url = Url::parse(&request.uri().to_string()).unwrap();
                    let offset = page_offset(&url).unwrap_or(0);
                    let fail = {
                        let mut state = state.lock().unwrap();
                        state.requests.push(url.to_string());
                        state.active += 1;
                        state.peak = state.peak.max(state.active);
                        fail_at == Some(offset) && !std::mem::replace(&mut state.failed, true)
                    };
                    std::thread::sleep(delay);
                    state.lock().unwrap().active -= 1;
                    let end = (offset as usize + 100).min(total);
                    let data: Vec<_> = (offset as usize..end)
                        .map(|id| {
                            serde_json::json!({"id": format!("i.{id}"), "type": "library-songs",
                                "attributes": {"name": format!("Song {id}")}})
                        })
                        .collect();
                    let mut body = serde_json::json!({"data": data, "meta": {"total": total}});
                    if end < total {
                        body["next"] = format!("/v1/me/library/songs?offset={end}").into();
                    }
                    Ok(ureq::http::Response::builder()
                        .status(if fail { 503 } else { 200 })
                        .body(ureq::Body::builder().data(body.to_string()))
                        .unwrap())
                },
            )
            .build()
            .into();
        (catalog, server)
    }

    fn load_all(catalog: &AppleCatalog, gap: Duration) -> CoreResult<Vec<String>> {
        let (mut ids, mut cursor) = (Vec::new(), None::<String>);
        loop {
            let page = catalog.library_page(LibrarySection::Songs, cursor.as_deref(), None)?;
            ids.extend(page.items.into_iter().map(|item| match item {
                LibraryItem::Song(track) => track.id,
                _ => unreachable!(),
            }));
            cursor = page.next;
            if cursor.is_none() {
                return Ok(ids);
            }
            std::thread::sleep(gap);
        }
    }

    #[test]
    fn full_loads_read_ahead_without_extra_or_reordered_requests() {
        for total in [100, 101, 199, 200, 1000, 1234] {
            let expected: Vec<_> = (0..total).map(|id| format!("i.{id}")).collect();
            let (catalog, server) = served_library(total, Duration::from_millis(5), None);
            assert_eq!(load_all(&catalog, Duration::ZERO).unwrap(), expected);
            let server = server.lock().unwrap();
            let unique: HashSet<_> = server.requests.iter().collect();
            assert_eq!(unique.len(), server.requests.len());
            // The first page holds 100 songs and each continuation adds 99.
            assert_eq!(unique.len(), 1 + (total - 100).div_ceil(99));
            assert!(server.peak <= READ_AHEAD as usize);
            assert!(total < 1000 || server.peak > 1);
        }
    }

    #[test]
    fn scrolling_reads_one_page_at_a_time() {
        let (catalog, server) = served_library(500, Duration::ZERO, None);
        let first = catalog
            .library_page(LibrarySection::Songs, None, None)
            .unwrap();
        catalog.library_run.lock().unwrap().served = Instant::now().checked_sub(FULL_LOAD_GAP);
        catalog
            .library_page(LibrarySection::Songs, first.next.as_deref(), None)
            .unwrap();
        assert_eq!(server.lock().unwrap().requests.len(), 2);
    }

    #[test]
    fn failed_read_ahead_is_retried_by_its_own_cursor() {
        let (catalog, server) = served_library(700, Duration::from_millis(5), Some(99 + 99));
        assert_eq!(load_all(&catalog, Duration::ZERO).unwrap().len(), 700);
        let server = server.lock().unwrap();
        assert!(server.failed);
        assert_eq!(server.requests.len(), 1 + 600_usize.div_ceil(99) + 1);
    }

    #[test]
    fn unexpected_continuations_stop_read_ahead() {
        let url = AppleCatalog::library_url(&["songs"], &[("offset", "99"), ("limit", "100")]);
        let next = following_pages(&url, 400).unwrap();
        assert_eq!(
            next.iter()
                .map(|url| page_offset(url).unwrap())
                .collect::<Vec<_>>(),
            [198, 297, 396]
        );
        assert_eq!(following_pages(&url, 199).unwrap().len(), 0);
        let now = Instant::now();
        let mut run = LibraryRun {
            served: Some(now),
            predicted: Some(next[0].clone()),
            ..Default::default()
        };
        assert!(run.start(&next[0], now));
        run.predicted = Some(next[0].clone());
        assert!(!run.start(&next[1], now));
        assert!(!run.start(&next[0], now));
    }

    fn songs_page(ids: &[usize], offset: usize, limit: usize) -> LibraryBatch {
        let end = (offset + limit).min(ids.len());
        let mut page = LibraryBatch::default();
        for id in &ids[offset..end] {
            page.data.push(
                serde_json::from_value(serde_json::json!({
                    "id": format!("i.{id}"), "type": "library-songs",
                    "attributes": { "playParams": {"catalogId": "shared"} }
                }))
                .unwrap(),
            );
        }
        if end < ids.len() {
            page.next = Some(format!("/v1/me/library/songs?limit={limit}&offset={end}"));
        }
        page
    }

    fn cursor_from(page: &mut LibraryBatch) -> LibraryCursor {
        serde_json::from_str(&LibraryCursor::accept(None, page).unwrap().unwrap()).unwrap()
    }

    #[test]
    fn boundary_changes_detect_insertions_deletions_and_same_catalog_replacements() {
        let original: Vec<_> = (0..10000).collect();
        let previous = cursor_from(&mut songs_page(&original, 4900, 100));
        for mut changed in [
            {
                let mut ids = original.clone();
                ids.insert(0, 10001);
                ids
            },
            {
                let mut ids = original.clone();
                ids.remove(17);
                ids
            },
            {
                let mut ids = original.clone();
                ids[4999] = 10001;
                ids
            },
        ] {
            let mut next = songs_page(&changed, 4999, 100);
            assert!(matches!(
                LibraryCursor::accept(Some(&previous), &mut next),
                Err(CoreError::LibraryChanged)
            ));
            changed.truncate(4999);
            let mut next = songs_page(&changed, 4999, 100);
            assert!(matches!(
                LibraryCursor::accept(Some(&previous), &mut next),
                Err(CoreError::LibraryChanged)
            ));
        }
    }

    #[test]
    fn continuation_preserves_order_through_ten_thousand_raw_library_ids() {
        let ids: Vec<_> = (0..10000).collect();
        let mut cursor: Option<LibraryCursor> = None;
        let mut received = Vec::new();
        loop {
            let offset = cursor.as_ref().map_or(0, |cursor| {
                let url = cursor.url(LibrarySection::Songs).unwrap();
                let params: HashMap<_, _> = url.query_pairs().into_owned().collect();
                assert_eq!(params["limit"], "100");
                assert_eq!(params["include"], LIBRARY_SONG_LINKS);
                params["offset"].parse().unwrap()
            });
            let mut page = songs_page(&ids, offset, 100);
            let next = LibraryCursor::accept(cursor.as_ref(), &mut page).unwrap();
            received.extend(page.data.into_iter().map(|row| row.id));
            assert!(received.len() <= ids.len());
            let Some(next) = next else {
                break;
            };
            cursor = Some(serde_json::from_str(&next).unwrap());
        }
        assert!(
            received
                .iter()
                .zip(&ids)
                .all(|(id, n)| id == &format!("i.{n}"))
        );
        assert_eq!(received.len(), ids.len());
    }

    #[test]
    fn changed_total_rejects_an_unchanged_boundary() {
        let mut first = songs_page(&[0, 1, 2], 0, 1);
        first.meta = Some(LibraryMeta { total: Some(3) });
        let cursor = cursor_from(&mut first);
        let url = cursor.url(LibrarySection::Songs).unwrap();
        assert!(url.query_pairs().any(|(k, v)| k == "limit" && v == "2"));
        let mut changed = songs_page(&[0, 1], 0, 2);
        changed.meta = Some(LibraryMeta { total: Some(2) });
        assert!(matches!(
            LibraryCursor::accept(Some(&cursor), &mut changed),
            Err(CoreError::LibraryChanged)
        ));
    }

    #[test]
    fn invalid_boundaries_cannot_request_a_different_section_or_loop() {
        for path in [
            "/v1/me/library/albums?offset=20",
            "/v1/me/library/songs?offset=0",
            "/v1/me/library/songs?offset=-1",
            "/v1/me/library/songs?offset=10&offset=20",
            "/v1/me/library/songs?limit=50",
        ] {
            let cursor = LibraryCursor {
                path: path.into(),
                id: "i.0".into(),
                total: None,
                kind: "library-songs".into(),
            };
            assert!(cursor.url(LibrarySection::Songs).is_err());
        }
        let cursor = cursor_from(&mut songs_page(&[0, 1], 0, 1));
        let mut stalled = songs_page(&[0, 1], 0, 1);
        assert!(LibraryCursor::accept(Some(&cursor), &mut stalled).is_err());
        let mut last = songs_page(&[0], 0, 1);
        assert!(
            LibraryCursor::accept(Some(&cursor), &mut last)
                .unwrap()
                .is_none()
        );
        assert!(last.data.is_empty());
    }
}
