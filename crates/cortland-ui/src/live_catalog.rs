use super::{fullscreen_player::FullscreenArtwork, *};
use crate::{
    artwork::{
        ArtworkWithBleed, CardArtworkSize, ColdCover, ColdImage, bake_remote_backdrops,
        bake_remote_card, bake_remote_cover, bake_remote_portrait, cover_usage_stamp,
    },
    components::{
        artwork_intent::ArtworkDestination,
        loading_indicator::{centered_loading_indicator, delayed_loading_opacity},
        motion_artwork::{MotionArtwork, MotionArtworkShape},
        viewport_intent::{observe_viewport, prioritized_viewport_intent},
    },
    views::{
        editorial::{editorial_credit_queries, resolve_artist_credit},
        search::{RankedCatalogResults, search_artwork},
    },
};
use cortland_core::{
    AlbumDiscovery, AlbumPresentation, ArtistConcert, ArtistCredit, ArtistPage, ArtistPresentation,
    CatalogProvider, CatalogResults, CoreError, CoreResult, PlaylistPage, PlaylistPreview,
};
use std::{
    cell::Cell,
    collections::VecDeque,
    ops::ControlFlow,
    sync::{
        Weak,
        atomic::{AtomicBool, Ordering},
    },
};

const BACKGROUND_ARTWORK_CONCURRENCY: usize = 18;
const ARTWORK_CONCURRENCY: usize = 24;
const PAGE_INTENT_DWELL: Duration = Duration::from_millis(150);
const ARTWORK_RETRY_DELAY: Duration = Duration::from_secs(30);
const COLLECTION_LOADING_DELAY: Duration = Duration::from_millis(180);
const MAX_SEARCH_QUERIES: usize = 32;
const COVER_ARTWORK_BUDGET: usize = 96 * 1024 * 1024;
const COVER_COMPACTION_LIMIT: usize = 6;
const COLD_COVER_BUDGET: usize = 96 * 1024 * 1024;
const CARD_ARTWORK_BUDGET: usize = 64 * 1024 * 1024;
const BACKDROP_ARTWORK_BUDGET: usize = 16 * 1024 * 1024;
const PORTRAIT_ARTWORK_BUDGET: usize = 16 * 1024 * 1024;
const WORDMARK_ARTWORK_BUDGET: usize = 4 * 1024 * 1024;
const COLD_WORDMARK_BUDGET: usize = 4 * 1024 * 1024;
const ARTIST_HERO_BUDGET: usize = 32 * 1024 * 1024;
const COLD_ARTIST_HERO_BUDGET: usize = 32 * 1024 * 1024;

#[path = "lyrics_cache.rs"]
mod lyrics_cache;

pub(super) struct LiveCatalog {
    pub(super) provider: Arc<dyn CatalogProvider>,
    collections: HashMap<String, LoadState>,
    collection_completions: HashMap<String, Vec<CollectionCompletion>>,
    pending_collection_play: Option<(String, u64, bool)>,
    album_discovery: HashMap<String, Option<AlbumDiscovery>>,
    album_presentations: HashMap<String, Option<AlbumPresentation>>,
    playlist_refresh: HashSet<String>,
    resolving_playlists: HashSet<String>,
    restored_collection: Option<PlaybackCollection>,
    artists: HashMap<String, LoadState>,
    artist_url_hints: HashMap<String, String>,
    artist_hero_loads: HashMap<String, ArtistHeroLoad>,
    artist_prefetch: Option<Arc<str>>,
    prefetched_presentation: Option<PrefetchedArtistPresentation>,
    rejected_artist_still: Option<(Arc<str>, String)>,
    artist_wide_heroes: ResidentArtwork<ArtistHero, ARTIST_HERO_BUDGET>,
    cold_artist_heroes: ResidentArtwork<Arc<ColdArtistHero>, COLD_ARTIST_HERO_BUDGET>,
    compacting_artist_heroes: HashMap<Arc<str>, ArtistHero>,
    artist_presentations: HashMap<String, ArtistPresentation>,
    artist_concert_schedules: HashMap<String, Option<Vec<ArtistConcert>>>,
    artist_songs_incomplete: HashSet<String>,
    editorial_artist_credits: HashMap<String, Option<ArtistCredit>>,
    pending_editorial_artist_credits: HashSet<String>,
    personal_playlists: Vec<String>,
    playlists_request: u64,
    playlist_scan: PlaylistScan,
    playlists_error: Option<CoreError>,
    searches: HashMap<String, SearchLoad>,
    search_access: u64,
    known_personal_playlists: HashSet<String>,
    known_library_items: HashSet<SearchResultId>,
    preview_search: Option<Task<()>>,
    preview_query: String,
    tracks: HashMap<String, Track>,
    lyrics: lyrics_cache::LyricsCache,
    recording_albums: HashMap<String, Option<Collection>>,
    artwork: VecDeque<ArtworkRequest>,
    artwork_pending: HashSet<ArtworkRequest>,
    viewport_artwork: HashSet<ArtworkRequest>,
    artwork_draw: u64,
    artwork_failures: HashMap<ArtworkRequest, (Arc<str>, std::time::Instant)>,
    artwork_sources: HashMap<String, Arc<str>>,
    artwork_locations: HashMap<Arc<str>, ArtworkLocation>,
    artwork_covers: ResidentArtwork<CoverArt, COVER_ARTWORK_BUDGET>,
    cold_covers: ResidentArtwork<Arc<ColdCover>, COLD_COVER_BUDGET>,
    compacting_covers: HashMap<Arc<str>, (u32, CoverArt)>,
    deferred_artist_releases: HashSet<String>,
    artwork_card_sizes: HashMap<String, CardArtworkSize>,
    artwork_cards: CardArtworkCache,
    artwork_wordmarks: ResidentArtwork<ArtworkWithBleed, WORDMARK_ARTWORK_BUDGET>,
    cold_wordmarks: ResidentArtwork<Arc<ColdWordmark>, COLD_WORDMARK_BUDGET>,
    compacting_wordmarks: HashMap<Arc<str>, ArtworkWithBleed>,
    artwork_portraits: ResidentArtwork<CoverImage, PORTRAIT_ARTWORK_BUDGET>,
    artwork_backdrops: ResidentArtwork<[BackdropAsset; 2], BACKDROP_ARTWORK_BUDGET>,
    artwork_scale: f32,
    artwork_in_flight: usize,
    artwork_prefetch_in_flight: bool,
    artwork_intent: Option<ArtworkIntent>,
    page_prefetch: Weak<()>,
    sidebar_dwell: Option<(SidebarNav, Task<()>)>,
    artwork_search_focus: (String, HashSet<String>),
}

#[derive(Clone)]
pub(crate) struct ArtistHero {
    pub still: CoverImage,
    motion_url: Option<String>,
    backdrops: [BackdropAsset; 2],
}

struct ColdArtistHero {
    still: ColdImage,
    motion_url: Option<String>,
    backdrops: [BackdropAsset; 2],
}

impl ColdArtistHero {
    fn encode(hero: ArtistHero) -> Option<Self> {
        Some(Self {
            still: ColdImage::encode(&hero.still)?,
            motion_url: hero.motion_url,
            backdrops: hero.backdrops,
        })
    }

    fn restore(&self) -> Option<ArtistHero> {
        Some(ArtistHero {
            still: self.still.restore()?,
            motion_url: self.motion_url.clone(),
            backdrops: self.backdrops.clone(),
        })
    }

    fn pixel_bytes(&self) -> usize {
        self.still.bytes() + backdrop_pixel_bytes(&self.backdrops)
    }
}

struct ColdWordmark {
    image: ColdImage,
    bleed: u32,
}

impl ColdWordmark {
    fn encode(wordmark: ArtworkWithBleed) -> Option<Self> {
        Some(Self {
            image: ColdImage::encode(&wordmark.image)?,
            bleed: wordmark.bleed,
        })
    }

    fn restore(&self) -> Option<ArtworkWithBleed> {
        Some(ArtworkWithBleed {
            image: self.image.restore()?,
            bleed: self.bleed,
        })
    }
}

enum ArtistPrefetchRequest {
    Presentation(String),
    Wide(String, Option<String>),
}

enum PrefetchedArtistArtwork {
    Presentation(ArtistPresentation),
    Wide(Box<ArtistHero>),
    FailedStill(String),
    OverBudget,
}

struct PrefetchedArtistPresentation {
    id: Arc<str>,
    page: ArtistPresentation,
    hero: Option<(Box<ArtistHero>, u64)>,
}

enum ArtistHeroLoad {
    Loading,
    Portrait,
    Failed,
}

impl ArtistHero {
    pub(super) fn backdrop(&self, mode: AppearanceMode) -> &BackdropAsset {
        &self.backdrops[usize::from(mode == AppearanceMode::Light)]
    }

    fn pixel_bytes(&self) -> usize {
        self.still.pixel_bytes() + backdrop_pixel_bytes(&self.backdrops)
    }
}

#[path = "search_pages.rs"]
mod search_pages;

struct SearchLoad {
    paging: search_pages::Paging,
    dispatch: Arc<SearchDispatch>,
    pending: u8,
    last_used: u64,
    catalog_failed: bool,
    catalog: Option<CoreResult<RankedCatalogResults>>,
    library: Option<CatalogResults>,
}

impl SearchLoad {
    fn merge_library(
        &mut self,
        library: CatalogResults,
        query: &str,
        scope: cortland_core::SearchScope,
    ) -> bool {
        if library.is_empty() {
            return false;
        }
        let waiting = self.catalog.is_none() || self.library.is_some();
        if waiting {
            // Retain the original rows until the catalog arrives. Library-first
            // searches can already show them while that request is in flight.
            if scope != cortland_core::SearchScope::Library {
                self.library = Some(library);
                return false;
            }
            self.library = Some(library.clone());
        }
        let catalog = if waiting || self.catalog_failed {
            Ok(CatalogResults::default())
        } else {
            self.catalog.take().unwrap().map(|ranked| ranked.results)
        };
        let merge_scope = if self.catalog_failed {
            cortland_core::SearchScope::Library
        } else {
            scope
        };
        self.catalog = Some(
            combine_search_results(catalog, library, merge_scope)
                .map(|results| RankedCatalogResults::with_scope(results, query, scope)),
        );
        true
    }
}

#[derive(Default)]
struct SearchDispatch(AtomicBool);

impl SearchDispatch {
    fn active(&self) -> bool {
        !self.0.load(Ordering::Relaxed)
    }
}

impl Drop for SearchLoad {
    fn drop(&mut self) {
        self.dispatch.0.store(true, Ordering::Relaxed);
    }
}

#[derive(Default)]
struct PlaylistScan {
    order: Vec<String>,
    seen: HashSet<String>,
    published: HashSet<String>,
    favorite: Option<String>,
    active: Arc<()>,
}

enum LoadState {
    Loading,
    Complete(CoreResult<()>),
}

type CollectionCompletion =
    Box<dyn FnOnce(&mut CortlandApp, CoreResult<()>, &mut Context<CortlandApp>)>;

struct ArtworkLocation {
    url: Arc<str>,
    cover_side: u32,
}

struct ArtworkIntent {
    destination: ArtworkDestination,
    id: Arc<str>,
    dwell: Option<Task<()>>,
    spent: bool,
}

impl ArtworkIntent {
    fn ready(&self) -> bool {
        self.dwell.is_none() && !self.spent
    }
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct ArtworkRequest {
    source: Arc<str>,
    kind: ArtworkKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArtworkDemand {
    Persistent,
    Viewport,
}

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
enum ArtworkKind {
    Cover(u32),
    Card(CardArtworkSize),
    Wordmark,
    Backdrop(u32),
    Portrait,
}

#[derive(Default)]
struct CardArtworkCache {
    cards: HashMap<ArtworkRequest, CachedCardArtwork>,
    bytes: usize,
    access: Cell<u64>,
}

struct CachedCardArtwork {
    art: CoverArt,
    bytes: usize,
    last_used: Cell<(u64, u64)>,
}

struct ResidentArtwork<T, const BUDGET: usize> {
    entries: HashMap<Arc<str>, ResidentEntry<T>>,
    bytes: usize,
    access: Cell<u64>,
}

struct ResidentEntry<T> {
    artwork: T,
    bytes: usize,
    last_used: Cell<u64>,
}

impl<T, const BUDGET: usize> Default for ResidentArtwork<T, BUDGET> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            bytes: 0,
            access: Cell::new(0),
        }
    }
}

fn backdrop_pixel_bytes(backdrops: &[BackdropAsset; 2]) -> usize {
    backdrops
        .iter()
        .map(|asset| size_of_val(asset.rgb.as_slice()))
        .sum()
}

impl<T, const BUDGET: usize> ResidentArtwork<T, BUDGET> {
    fn stamp(&self) -> u64 {
        let access = self.access.get() + 1;
        self.access.set(access);
        access
    }

    fn get(&self, source: &str) -> Option<&T> {
        let entry = self.entries.get(source)?;
        entry.last_used.set(self.stamp());
        Some(&entry.artwork)
    }

    fn insert(
        &mut self,
        source: Arc<str>,
        artwork: T,
        bytes: usize,
        requested_at: u64,
        active: Option<&str>,
    ) {
        self.store(source, artwork, bytes, requested_at);
        self.trim(active);
    }

    fn store(&mut self, source: Arc<str>, artwork: T, bytes: usize, requested_at: u64) {
        let last_used = self.entries.get(&source).map_or(requested_at, |entry| {
            requested_at.max(entry.last_used.get())
        });
        if let Some(previous) = self.entries.insert(
            source,
            ResidentEntry {
                artwork,
                bytes,
                last_used: Cell::new(last_used),
            },
        ) {
            self.bytes -= previous.bytes;
        }
        self.bytes += bytes;
    }

    fn trim(&mut self, active: Option<&str>) {
        self.trim_where(
            |source, entry| (Some(source) != active).then(|| entry.last_used.get()),
            |_, artwork| drop(artwork),
        );
    }

    fn trim_where(
        &mut self,
        eviction_order: impl Fn(&str, &ResidentEntry<T>) -> Option<u64>,
        mut evicted: impl FnMut(Arc<str>, T),
    ) {
        while self.bytes > BUDGET {
            // Delayed completions compete at dispatch recency and cannot displace active artwork.
            let coldest = self
                .entries
                .iter()
                .filter_map(|(source, entry)| Some((eviction_order(source, entry)?, source)))
                .min_by_key(|(priority, _)| *priority)
                .map(|(_, source)| source.clone());
            let Some(coldest) = coldest else { break };
            let old = self.entries.remove(&coldest).unwrap();
            self.bytes -= old.bytes;
            evicted(coldest, old.artwork);
        }
    }
}

impl CardArtworkCache {
    fn use_stamp(&self, navigation_epoch: u64) -> (u64, u64) {
        let access = self.access.get() + 1;
        self.access.set(access);
        (navigation_epoch, access)
    }

    fn get(&self, request: &ArtworkRequest, navigation_epoch: u64) -> Option<&CoverArt> {
        let entry = self.cards.get(request)?;
        entry.last_used.set(self.use_stamp(navigation_epoch));
        Some(&entry.art)
    }

    fn insert(&mut self, request: ArtworkRequest, art: CoverArt, navigation_epoch: u64) {
        let bytes = art.image.pixel_bytes();
        let last_used = Cell::new(self.use_stamp(navigation_epoch));
        if let Some(previous) = self.cards.insert(
            request,
            CachedCardArtwork {
                art,
                bytes,
                last_used,
            },
        ) {
            self.bytes -= previous.bytes;
        }
        self.bytes += bytes;
    }

    fn trim(&mut self, navigation_epoch: u64) {
        if self.bytes <= CARD_ARTWORK_BUDGET {
            return;
        }

        // Keep the current stage stable, even when its artwork alone exceeds the budget.
        let mut cold: Vec<_> = self
            .cards
            .iter()
            .filter_map(|(key, entry)| {
                let last_used = entry.last_used.get();
                (last_used.0 != navigation_epoch).then(|| (last_used, key.clone()))
            })
            .collect();
        cold.sort_unstable_by_key(|(last_used, _)| *last_used);
        for (_, key) in cold {
            if self.bytes <= CARD_ARTWORK_BUDGET {
                break;
            }
            self.bytes -= self.cards.remove(&key).unwrap().bytes;
        }
    }
}

#[derive(Clone, Copy)]
pub(super) enum CoverUse {
    Thumbnail,
    Card,
    Hero,
}

impl CoverUse {
    fn side(self, scale: f32) -> u32 {
        let width = match self {
            Self::Thumbnail => 48.,
            Self::Card => 176.,
            Self::Hero => 240.,
        };
        rendition_side(width * scale)
    }
}

fn rendition_side(target: f32) -> u32 {
    cortland_core::traits::ARTWORK_RENDITION_SIDES
        .iter()
        .copied()
        .find(|&side| side as f32 >= target)
        .unwrap_or(720)
}

enum BakedArtwork {
    Cover(Box<CoverArt>),
    Card(Box<CoverArt>),
    Wordmark(ArtworkWithBleed),
    Backdrops(Box<[BackdropAsset; 2]>),
    Portrait(CoverImage),
}

impl LiveCatalog {
    fn begin_search(&mut self, query: &str, submitted: &str) -> Option<Arc<SearchDispatch>> {
        self.search_access += 1;
        if let Some(state) = self.searches.get_mut(query)
            && !state.catalog_failed
        {
            state.last_used = self.search_access;
            return None;
        }
        let dispatch = Arc::new(SearchDispatch::default());
        self.searches.insert(
            query.to_owned(),
            SearchLoad {
                paging: Default::default(),
                dispatch: dispatch.clone(),
                pending: 2,
                last_used: self.search_access,
                catalog_failed: false,
                catalog: None,
                library: None,
            },
        );
        if self.searches.len() > MAX_SEARCH_QUERIES
            && let Some(oldest) = self
                .searches
                .iter()
                .filter(|(key, _)| key.as_str() != submitted)
                .min_by_key(|(_, state)| state.last_used)
                .map(|(key, _)| key.clone())
        {
            self.searches.remove(&oldest);
        }
        Some(dispatch)
    }

    fn current_search(
        &mut self,
        query: &str,
        dispatch: &Arc<SearchDispatch>,
    ) -> Option<&mut SearchLoad> {
        // An evicted or retried query may still have a blocking request in flight.
        self.searches
            .get_mut(query)
            .filter(|state| Arc::ptr_eq(&state.dispatch, dispatch))
    }

    fn update_search_preview(&mut self, query: &str, submitted: &str) {
        if self.preview_query == query {
            return;
        }
        if self.preview_query != submitted
            && self
                .searches
                .get(&self.preview_query)
                .is_some_and(|search| search.pending > 0)
        {
            self.searches.remove(&self.preview_query);
        }
        self.preview_query = query.to_owned();
    }

    pub(super) fn discard_library_rows(&mut self, ids: &[SearchResultId]) {
        self.provider.invalidate_library_cache();
        for id in ids {
            self.known_library_items.remove(id);
        }
    }

    pub(super) fn set_lrclib_enabled(&mut self, enabled: bool) {
        self.provider.set_lrclib_enabled(enabled);
        // Drop cached results and invalidate pending previews from the previous setting.
        self.lyrics = Default::default();
    }

    pub(super) fn new(provider: Arc<dyn CatalogProvider>) -> Self {
        Self {
            provider,
            collections: HashMap::new(),
            collection_completions: HashMap::new(),
            pending_collection_play: None,
            album_discovery: HashMap::new(),
            album_presentations: HashMap::new(),
            playlist_refresh: HashSet::new(),
            resolving_playlists: HashSet::new(),
            restored_collection: None,
            artists: HashMap::new(),
            artist_url_hints: HashMap::new(),
            artist_hero_loads: HashMap::new(),
            artist_prefetch: None,
            prefetched_presentation: None,
            rejected_artist_still: None,
            artist_wide_heroes: ResidentArtwork::default(),
            cold_artist_heroes: ResidentArtwork::default(),
            compacting_artist_heroes: HashMap::new(),
            artist_presentations: HashMap::new(),
            artist_concert_schedules: HashMap::new(),
            artist_songs_incomplete: HashSet::new(),
            editorial_artist_credits: HashMap::new(),
            pending_editorial_artist_credits: HashSet::new(),
            personal_playlists: Vec::new(),
            playlists_request: 0,
            playlist_scan: PlaylistScan::default(),
            playlists_error: None,
            searches: HashMap::new(),
            search_access: 0,
            known_personal_playlists: HashSet::new(),
            known_library_items: HashSet::new(),
            preview_search: None,
            preview_query: String::new(),
            tracks: HashMap::new(),
            lyrics: Default::default(),
            recording_albums: HashMap::new(),
            artwork: VecDeque::new(),
            artwork_pending: HashSet::new(),
            viewport_artwork: HashSet::new(),
            artwork_draw: 0,
            artwork_failures: HashMap::new(),
            artwork_sources: HashMap::new(),
            artwork_locations: HashMap::new(),
            artwork_covers: ResidentArtwork::default(),
            cold_covers: ResidentArtwork::default(),
            compacting_covers: HashMap::new(),
            deferred_artist_releases: HashSet::new(),
            artwork_card_sizes: HashMap::new(),
            artwork_cards: CardArtworkCache::default(),
            artwork_wordmarks: ResidentArtwork::default(),
            cold_wordmarks: ResidentArtwork::default(),
            compacting_wordmarks: HashMap::new(),
            artwork_portraits: ResidentArtwork::default(),
            artwork_backdrops: ResidentArtwork::default(),
            artwork_scale: 2.,
            artwork_in_flight: 0,
            artwork_prefetch_in_flight: false,
            artwork_intent: None,
            page_prefetch: Weak::new(),
            sidebar_dwell: None,
            artwork_search_focus: (String::new(), HashSet::new()),
        }
    }

    pub(super) fn set_artwork_scale(&mut self, scale: f32) -> bool {
        let previous = self.artwork_scale;
        self.artwork_scale = scale.clamp(1., 3.);
        self.artwork_scale > previous
    }

    pub(super) fn cover(&self, id: &str) -> Option<&CoverArt> {
        let entry = self
            .artwork_covers
            .entries
            .get(self.artwork_sources.get(id)?)?;
        Some(&entry.artwork)
    }

    pub(super) fn portrait(&self, id: &str) -> Option<&CoverImage> {
        self.artwork_portraits
            .get(self.artwork_sources.get(id)?.as_ref())
    }

    pub(super) fn backdrop(&self, id: &str, mode: AppearanceMode) -> Option<&BackdropAsset> {
        let pair = self.artwork_backdrops.get(self.artwork_sources.get(id)?)?;
        Some(&pair[usize::from(mode == AppearanceMode::Light)])
    }

    pub(super) fn backdrop_loading(&self, id: &str) -> bool {
        self.artwork_sources.get(id).is_some_and(|source| {
            self.artwork_pending.iter().any(|request| {
                &request.source == source && matches!(request.kind, ArtworkKind::Backdrop(_))
            })
        })
    }

    fn request_artwork(
        &mut self,
        id: &str,
        url: &str,
        kind: ArtworkKind,
    ) -> Option<ArtworkRequest> {
        let (request, location) = self.artwork_request(url, kind);
        self.remember_artwork(id, &request.source, location.into());
        self.queue_artwork(request, ArtworkDemand::Persistent)
    }

    fn remember_artwork(&mut self, id: &str, source: &Arc<str>, location: Arc<str>) {
        self.remember_artwork_location(source, location);
        self.artwork_sources.insert(id.to_owned(), source.clone());
    }

    fn remember_artwork_location(&mut self, source: &Arc<str>, url: Arc<str>) {
        match self.artwork_locations.entry(source.clone()) {
            std::collections::hash_map::Entry::Occupied(mut entry) => entry.get_mut().url = url,
            std::collections::hash_map::Entry::Vacant(entry) => {
                entry.insert(ArtworkLocation { url, cover_side: 0 });
            }
        }
    }

    fn artwork_request(&self, url: &str, kind: ArtworkKind) -> (ArtworkRequest, String) {
        let location = if matches!(kind, ArtworkKind::Card(_) | ArtworkKind::Wordmark) {
            url.to_owned()
        } else {
            self.provider.artwork_rendition(url, 480)
        };
        let source: Arc<str> = self.provider.artwork_identity(&location).into();
        let kind = match kind {
            ArtworkKind::Cover(side) => ArtworkKind::Cover(
                self.artwork_locations
                    .get(&source)
                    .map_or(side, |location| location.cover_side.max(side)),
            ),
            _ => kind,
        };
        (ArtworkRequest { source, kind }, location)
    }

    fn cover_request(&self, url: &str, width: Pixels) -> (ArtworkRequest, String) {
        let side = rendition_side(f32::from(width) * self.artwork_scale);
        self.artwork_request(url, ArtworkKind::Cover(side))
    }

    fn artwork_prefetch_intent(&self) -> Option<&ArtworkIntent> {
        // Queued demand goes first, and speculation uses only background capacity.
        if self.artwork_prefetch_in_flight
            || self.artwork_in_flight >= BACKGROUND_ARTWORK_CONCURRENCY
            || !self.artwork.is_empty()
        {
            return None;
        }
        self.artwork_intent.as_ref().filter(|intent| intent.ready())
    }

    fn cover_pending(&self, id: &str) -> bool {
        self.artwork_sources.get(id).is_some_and(|source| {
            self.artwork_pending.iter().any(|request| {
                &request.source == source && matches!(request.kind, ArtworkKind::Cover(_))
            })
        })
    }

    fn artwork_waiting(&self, request: &ArtworkRequest, location: &str) -> bool {
        self.artwork_pending.contains(request)
            || self
                .artwork_failures
                .get(request)
                .is_some_and(|(failed_url, time)| {
                    failed_url.as_ref() == location && time.elapsed() < ARTWORK_RETRY_DELAY
                })
    }

    fn queue_artwork(
        &mut self,
        request: ArtworkRequest,
        demand: ArtworkDemand,
    ) -> Option<ArtworkRequest> {
        if demand == ArtworkDemand::Persistent {
            self.viewport_artwork.remove(&request);
        }
        if !self.artwork_cached(&request) && self.artwork_pending.insert(request.clone()) {
            if demand == ArtworkDemand::Viewport {
                self.viewport_artwork.insert(request.clone());
            }
            self.artwork.push_back(request.clone());
            Some(request)
        } else {
            None
        }
    }

    fn discard_viewport_artwork(&mut self) {
        if self.viewport_artwork.is_empty() {
            return;
        }
        // A newly visible card can offer the work again, including across Back/Forward.
        self.artwork.retain(|request| {
            if self.viewport_artwork.remove(request) {
                self.artwork_pending.remove(request);
                false
            } else {
                true
            }
        });
    }

    fn artwork_cached(&self, request: &ArtworkRequest) -> bool {
        match request.kind {
            ArtworkKind::Cover(side) => {
                self.artwork_covers.entries.contains_key(&request.source)
                    && self.artwork_locations[&request.source].cover_side >= side
            }
            ArtworkKind::Card(_) => self.artwork_cards.cards.contains_key(request),
            ArtworkKind::Wordmark => self.artwork_wordmarks.entries.contains_key(&request.source),
            ArtworkKind::Backdrop(_) => self.artwork_backdrops.get(&request.source).is_some(),
            ArtworkKind::Portrait => self.artwork_portraits.entries.contains_key(&request.source),
        }
    }

    pub(super) fn track(&self, id: &str) -> Option<&Track> {
        self.tracks.get(id)
    }

    pub(super) fn restore_queue_tracks(&mut self, tracks: Vec<Track>) {
        for track in tracks {
            remember_track(&mut self.tracks, &track);
        }
    }

    pub(super) fn restore_collection_source(&mut self, collection: Option<PlaybackCollection>) {
        self.restored_collection = collection;
    }

    pub(super) fn restored_collection(&self, id: &str) -> Option<&PlaybackCollection> {
        self.restored_collection
            .as_ref()
            .filter(|source| source.id == id)
    }

    fn is_personal_playlist(&self, id: &str) -> bool {
        id.starts_with("p.")
            || self.personal_playlists.iter().any(|item| item == id)
            || self.known_personal_playlists.contains(id)
            || self
                .restored_collection(id)
                .is_some_and(|source| source.personal)
    }
}

impl CortlandApp {
    pub(super) fn load_account_profile(&self, cx: &mut Context<Self>) {
        self.catalog_request(
            cx,
            |provider| {
                Ok(provider.account_profile()?.map(|profile| {
                    let avatar = profile
                        .avatar
                        .as_deref()
                        .and_then(crate::artwork::bake_remote_avatar);
                    (profile.name, avatar)
                }))
            },
            |app, result, _| {
                if let Ok(Some((name, avatar))) = result {
                    let name = name.trim();
                    app.account_name = (!name.is_empty()).then(|| name.to_owned());
                    app.account_avatar = avatar;
                }
            },
        );
    }

    pub(super) fn load_playing_lyrics(&mut self, retry: bool, cx: &mut Context<Self>) {
        if self.visible_companion() != Some(CompanionTab::Lyrics) && !self.mini_lyrics_open() {
            return;
        }
        let (Some(live), Some(id)) = (&mut self.live, self.playback.current_track_id.clone())
        else {
            return;
        };
        // Upload tags come from the decoder's initial probe. Avoid caching
        // a fallback before the stream is ready. The player retries then.
        if self.playback.is_buffering && Track::is_cloud_id(&id) {
            return;
        }
        let revision = if Track::is_cloud_id(&id) {
            live.provider.upload_revision(&id)
        } else {
            None
        };
        let Some(active) = live.lyrics.begin(&id, revision, retry) else {
            return;
        };
        let track = self.current_track().cloned();
        let requested = id.clone();
        let preview_id = id.clone();
        self.catalog_request_progressively(
            cx,
            Some(active),
            move |provider, publish| {
                let Some(track) = track else {
                    return provider.fetch_lyrics(&requested);
                };
                provider.lyrics_progressively(&track, &mut |lines| publish(lines.to_vec()))
            },
            move |app, lines, _| {
                app.live
                    .as_mut()
                    .unwrap()
                    .lyrics
                    .preview(&preview_id, lines);
            },
            move |app, result, _| {
                app.live.as_mut().unwrap().lyrics.finish(id, result);
            },
        );
    }

    pub(super) fn playing_lyrics_result(&self) -> Option<&CoreResult<Arc<Vec<LyricLine>>>> {
        self.live
            .as_ref()?
            .lyrics
            .result(self.playback.current_track_id.as_deref()?)
    }

    pub(crate) fn lyrics_loading(&self) -> bool {
        self.live.as_ref().is_some_and(|live| {
            self.playback
                .current_track_id
                .as_ref()
                .is_some_and(|id| live.lyrics.loading(id))
        })
    }

    pub(crate) fn can_retry_lyrics(&self) -> bool {
        matches!(
            self.playing_lyrics_result(),
            Some(Err(CoreError::Network(_)))
        )
    }

    pub(crate) fn retry_lyrics(&mut self, cx: &mut Context<Self>) {
        if self.can_retry_lyrics() {
            self.load_playing_lyrics(true, cx);
            cx.notify();
        }
    }

    pub(crate) fn lyrics_status(&self) -> &'static str {
        match self.playing_lyrics_result() {
            Some(Err(CoreError::AuthRequired(_))) => {
                if self.current_track().is_some_and(|track| track.cloud_upload) {
                    "Cortland needs separate access to this upload’s cloud lyrics."
                } else {
                    "Connect an Apple Music subscription to load lyrics."
                }
            }
            Some(Err(CoreError::RequestRejected(_) | CoreError::Unavailable(_))) => {
                "Couldn’t access lyrics for this song."
            }
            Some(Err(CoreError::Network(_))) => "Couldn’t load lyrics.",
            _ if self.playback.current_track_id.is_none() => "Play a song to follow its lyrics.",
            _ => "No lyrics available for this song.",
        }
    }

    pub(super) fn catalog_request<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        request: impl FnOnce(&dyn CatalogProvider) -> CoreResult<T> + Send + 'static,
        complete: impl FnOnce(&mut Self, CoreResult<T>, &mut Context<Self>) + 'static,
    ) {
        let provider = self.live.as_ref().unwrap().provider.clone();
        let task = cx
            .background_executor()
            .spawn(async move { request(provider.as_ref()) });
        cx.spawn(async move |this, cx| {
            let result = task.await;
            let _ = this.update(cx, |app, cx| {
                complete(app, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn catalog_request_progressively<T: Send + 'static, U: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        active: Option<Weak<()>>,
        request: impl FnOnce(&dyn CatalogProvider, &mut (dyn FnMut(T) + Send)) -> CoreResult<U>
        + Send
        + 'static,
        mut preview: impl FnMut(&mut Self, T, &mut Context<Self>) + 'static,
        complete: impl FnOnce(&mut Self, CoreResult<U>, &mut Context<Self>) + 'static,
    ) {
        let provider = self.live.as_ref().unwrap().provider.clone();
        let (updates, incoming) = async_channel::bounded(1);
        let task = cx.background_executor().spawn(async move {
            request(provider.as_ref(), &mut |page| {
                let _ = updates.send_blocking(page);
            })
        });
        cx.spawn(async move |this, cx| {
            while let Ok(page) = incoming.recv().await {
                if active
                    .as_ref()
                    .is_some_and(|active| active.strong_count() == 0)
                {
                    return;
                }
                let _ = this.update(cx, |app, cx| {
                    preview(app, page, cx);
                    cx.notify();
                });
            }
            let result = task.await;
            if active
                .as_ref()
                .is_some_and(|active| active.strong_count() == 0)
            {
                return;
            }
            let _ = this.update(cx, |app, cx| {
                complete(app, result, cx);
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn load_personal_playlists(&mut self, cx: &mut Context<Self>) {
        let Some(live) = &mut self.live else { return };
        live.playlists_request += 1;
        live.playlist_scan = PlaylistScan {
            // A refresh keeps previously published rows visible until it succeeds.
            published: live.personal_playlists.iter().cloned().collect(),
            ..PlaylistScan::default()
        };
        live.playlists_error = None;
        let request = live.playlists_request;
        let active = Arc::downgrade(&live.playlist_scan.active);
        self.catalog_request_progressively(
            cx,
            Some(active.clone()),
            move |provider, publish| {
                // Replacing or dropping the scan invalidates the worker's weak marker.
                let still_active = || active.strong_count() != 0;
                provider.fetch_personal_playlists_cancellable(&still_active, &mut |page| {
                    if !still_active() {
                        return ControlFlow::Break(());
                    }
                    publish(page);
                    if still_active() {
                        ControlFlow::Continue(())
                    } else {
                        ControlFlow::Break(())
                    }
                })
            },
            move |app, page, cx| app.append_personal_playlists(request, page, cx),
            move |app, result, cx| {
                let live = app.live.as_mut().unwrap();
                if live.playlists_request != request {
                    return;
                }
                let scan = std::mem::take(&mut live.playlist_scan);
                match result {
                    Ok(()) => {
                        live.personal_playlists = scan.order;
                        app.playlist_editor
                            .retain_created(&mut live.personal_playlists);
                        app.finish_personal_playlists(Ok(scan.favorite), cx);
                    }
                    Err(error) => {
                        let message = error.to_string();
                        live.playlists_error = Some(error);
                        if scan.favorite.is_none() && app.favorite_playlist_id().is_none() {
                            app.finish_personal_playlists(Err(message), cx);
                        }
                    }
                }
            },
        );
    }

    fn append_personal_playlists(
        &mut self,
        request: u64,
        mut page: PlaylistPage,
        cx: &mut Context<Self>,
    ) {
        page.playlists
            .retain(|playlist| !self.playlist_editor.is_deleted(&playlist.id));
        let live = self.live.as_mut().unwrap();
        if live.playlists_request != request {
            return;
        }
        for playlist in &page.playlists {
            let id = &playlist.id;
            if live.playlist_scan.seen.insert(id.clone()) {
                live.playlist_scan.order.push(id.clone());
            }
            if live.playlist_scan.published.insert(id.clone()) {
                live.personal_playlists.push(id.clone());
            }
        }
        let favorite = page.favorite_songs_id;
        if favorite.is_some() {
            live.playlist_scan.favorite.clone_from(&favorite);
        }
        for playlist in page.playlists {
            self.cache_collection_summary(playlist);
        }
        self.prefer_open_library_playlist(cx);
        if favorite.is_some() {
            self.finish_personal_playlists(Ok(favorite), cx);
        }
    }

    pub(crate) fn personal_playlists(&self) -> Vec<&Collection> {
        match &self.live {
            Some(live) => live
                .personal_playlists
                .iter()
                .filter_map(|id| self.library.collection(id))
                .collect(),
            None => self
                .library
                .collections()
                .iter()
                .filter(|item| item.kind == CollectionKind::Playlist)
                .collect(),
        }
    }

    pub(crate) fn is_live(&self) -> bool {
        self.live.is_some()
    }

    pub(crate) fn personal_playlists_error(&self) -> Option<String> {
        self.live
            .as_ref()?
            .playlists_error
            .as_ref()
            .map(ToString::to_string)
    }

    pub(super) fn load_current_stage(&mut self, cx: &mut Context<Self>) {
        let logo_source = self.active_artist_logo_source();
        let portrait_source = self.active_artist_portrait_source();
        if let Some(live) = &mut self.live {
            live.artwork_cards.trim(self.navigation_epoch);
            live.artwork_portraits.trim(portrait_source.as_deref());
            self.trim_artist_heroes(cx);
            self.trim_wordmarks(logo_source.as_deref(), cx);
        }
        match self.stage_view {
            StageView::Discovery(page) => self.load_discovery(page, cx),
            StageView::Library(section) => self.load_library_section(section, cx),
            StageView::AllPlaylists | StageView::FavoriteSongs | StageView::PlaylistFolder => {
                self.load_playlist_page(cx);
            }
            StageView::Collection if self.live.is_none() => self.load_playlist_footer(cx),
            _ if self.live.is_none() => {}
            StageView::Collection if !self.active_collection_id.is_empty() => {
                self.load_collection(self.active_collection_id.clone(), cx);
                self.resolve_open_playlist(cx);
                self.load_playlist_footer(cx);
            }
            stage if stage.is_artist() && !self.active_artist_id.is_empty() => {
                if stage == StageView::Artist {
                    self.refresh_item_feedback(
                        &SearchResultId::Artist(self.active_artist_id.clone()),
                        cx,
                    );
                    if let Some(url) = self.active_artist_logo_url().map(str::to_owned) {
                        self.enqueue_artwork(&url, Some(&url), ArtworkKind::Wordmark);
                    }
                    self.load_artist_hero(cx);
                }
                if stage == StageView::UpcomingConcerts {
                    self.load_artist_concerts(cx);
                }
                self.load_artist(self.active_artist_id.clone(), cx);
                self.reload_artist_cover();
                self.enqueue_fallback_artist_portrait();
                self.start_artwork(cx);
            }
            StageView::Search | StageView::SearchSection(_) => {
                self.load_search(self.search_query.to_string(), cx);
            }
            _ => {}
        }
    }

    pub(crate) fn play_collection_from_card(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = self.editable_playlist_id(id).unwrap_or(id).to_owned();
        self.request_collection_play(&id, false, cx);
    }

    pub(super) fn editable_playlist_id(&self, catalog_id: &str) -> Option<&str> {
        if !self.is_live() || !catalog_id.starts_with("pl.") || catalog_id.starts_with("pl.pm-") {
            return None;
        }
        let mut matches = self.library.collections().iter().filter(|playlist| {
            playlist.playlist_catalog_id.as_deref() == Some(catalog_id)
                && self.playlist_can_edit(playlist)
        });
        let id = matches.next()?.id.as_str();
        matches.next().is_none().then_some(id)
    }

    fn resolve_open_playlist(&mut self, cx: &mut Context<Self>) {
        let id = self.active_collection_id.clone();
        if !id.starts_with("pl.") || id.starts_with("pl.pm-") {
            return;
        }
        let live = self.live.as_mut().unwrap();
        if !live.resolving_playlists.insert(id.clone()) {
            return;
        }
        let requested = id.clone();
        self.catalog_request(
            cx,
            move |provider| provider.editable_library_playlist_for_catalog(&requested),
            move |app, result, cx| {
                let live = app.live.as_mut().unwrap();
                live.resolving_playlists.remove(&id);
                let Ok(Some(playlist)) = result else {
                    return;
                };
                if app.playlist_editor.is_deleted(&playlist.id) {
                    return;
                }
                live.known_personal_playlists.insert(playlist.id.clone());
                app.cache_collection_summary(playlist);
                app.prefer_open_library_playlist(cx);
            },
        );
    }

    pub(super) fn request_collection_play(
        &mut self,
        id: &str,
        shuffle: bool,
        cx: &mut Context<Self>,
    ) {
        if let Some(live) = &mut self.live {
            live.pending_collection_play = None;
        }
        if self.run_collection_play(id, shuffle, cx) {
            return;
        }
        if let Some(live) = &mut self.live
            && !matches!(live.collections.get(id), Some(LoadState::Complete(Ok(()))))
        {
            if matches!(live.collections.get(id), Some(LoadState::Complete(Err(_)))) {
                live.collections.remove(id);
            }
            live.pending_collection_play = Some((id.to_owned(), self.queue_generation, shuffle));
            self.load_collection(id.to_owned(), cx);
        } else {
            self.playback_error = Some("No playable tracks.".into());
            cx.notify();
        }
    }

    fn run_collection_play(&mut self, id: &str, shuffle: bool, cx: &mut Context<Self>) -> bool {
        if !shuffle {
            return self.play_collection_by_id(id, cx);
        }
        if self.collection_load_complete(id)
            && self
                .library
                .collection(id)
                .is_some_and(|list| self.track_playback().any(list))
        {
            self.shuffle_collection_by_id(id, cx);
            true
        } else {
            false
        }
    }

    fn take_collection_play_intent(&mut self, id: &str, complete: bool) -> Option<bool> {
        self.live
            .as_mut()
            .unwrap()
            .pending_collection_play
            .take_if(|(collection, _, shuffle)| collection == id && (complete || !*shuffle))
            .filter(|(_, generation, _)| *generation == self.queue_generation)
            .map(|(_, _, shuffle)| shuffle)
    }

    pub(super) fn with_collection_loaded(
        &mut self,
        id: &str,
        cx: &mut Context<Self>,
        complete: impl FnOnce(&mut Self, CoreResult<()>, &mut Context<Self>) + 'static,
    ) {
        let Some(live) = &mut self.live else {
            complete(self, Ok(()), cx);
            return;
        };
        match live.collections.get(id) {
            Some(LoadState::Complete(Ok(()))) => {
                complete(self, Ok(()), cx);
                return;
            }
            None if self
                .library
                .collection(id)
                .is_some_and(|item| !item.tracks.is_empty()) =>
            {
                complete(self, Ok(()), cx);
                return;
            }
            Some(LoadState::Complete(Err(_))) => {
                live.collections.remove(id);
            }
            _ => {}
        }
        live.collection_completions
            .entry(id.to_owned())
            .or_default()
            .push(Box::new(complete));
        if !self.collection_loading(id) {
            self.load_collection(id.to_owned(), cx);
        }
    }

    pub(crate) fn can_request_collection_playback(&self, id: &str) -> bool {
        self.can_play_queue() && self.can_request_collection_tracks(id, self.track_playback())
    }

    pub(super) fn can_request_collection_tracks(&self, id: &str, scope: TrackPlayback) -> bool {
        if self.playlist_editor.is_deleted(id) {
            return false;
        }
        self.library
            .collection(id)
            .is_some_and(|list| scope.any(list))
            || self.live.as_ref().is_some_and(|live| {
                !matches!(live.collections.get(id), Some(LoadState::Complete(Ok(()))))
            })
    }

    pub(super) fn load_collection(&mut self, id: String, cx: &mut Context<Self>) {
        if self.playlist_editor.is_deleted(&id) {
            return;
        }
        if self.stage_view == StageView::Collection
            && self.active_collection_id == id
            && let Some(collection) = self.library.collection(&id)
        {
            let url = collection.artwork_url.clone();
            self.enqueue_collection_artwork(&id, url.as_deref(), CoverUse::Hero, true);
        }
        let live = self.live.as_ref().unwrap();
        let needs_collection = !live.collections.contains_key(&id);
        let source = self.collection_source_hint(&id);
        let kind = self
            .library
            .collection(&id)
            .map(|item| item.kind)
            .or_else(|| source.map(|source| source.kind))
            .unwrap_or_else(|| {
                if id.starts_with("pl.") {
                    CollectionKind::Playlist
                } else {
                    CollectionKind::Album
                }
            });
        let personal =
            source.is_some_and(|source| source.personal) || live.is_personal_playlist(&id);
        // Dispatch the track list before artwork and supplemental requests.
        if needs_collection {
            self.request_collection_tracks(id.clone(), personal, kind, cx);
        }
        self.start_artwork(cx);
        if !personal
            && kind == CollectionKind::Album
            && self.stage_view == StageView::Collection
            && self.active_collection_id == id
        {
            self.load_album_discovery(&id, cx);
            self.load_album_presentation(&id, cx);
        }
    }

    fn request_collection_tracks(
        &mut self,
        id: String,
        personal: bool,
        kind: CollectionKind,
        cx: &mut Context<Self>,
    ) {
        self.live
            .as_mut()
            .unwrap()
            .collections
            .insert(id.clone(), LoadState::Loading);
        let requested = id.clone();
        if personal || kind == CollectionKind::Playlist {
            let mut preview_id = None;
            let mut pending_preview: Option<Collection> = None;
            self.catalog_request_progressively(
                cx,
                None,
                move |provider, preview| {
                    provider.fetch_playlist_progressively(&requested, personal, preview)
                },
                move |app, preview, cx| {
                    match preview {
                        PlaylistPreview::Initial(collection) => {
                            preview_id = Some(collection.id.clone());
                            pending_preview = Some(*collection);
                        }
                        PlaylistPreview::Append(tracks) => {
                            if let Some(pending) = &mut pending_preview {
                                pending.tracks.extend(tracks);
                            } else if let Some(id) = &preview_id {
                                app.append_collection_tracks(id, tracks, cx);
                            }
                        }
                    }
                    // Keep older tracks visible until the refreshed prefix catches up.
                    if let Some(collection) = pending_preview.take_if(|pending| {
                        app.library
                            .collection(&pending.id)
                            .is_none_or(|previous| previous.tracks.len() <= pending.tracks.len())
                    }) {
                        app.apply_collection_page(collection, false, cx);
                    }
                },
                move |app, result, cx| app.finish_collection(id, result, cx),
            );
        } else {
            self.catalog_request_progressively(
                cx,
                None,
                move |provider, preview| {
                    provider.fetch_album_progressively(&requested, Some(preview))
                },
                Self::apply_album_preview,
                move |app, result, cx| {
                    if app.collection_loading(&id) {
                        app.finish_collection(id, result, cx);
                    } else if let Ok(album) = result
                        && app.library.collection(&id).is_some_and(|current| {
                            current
                                .tracks
                                .iter()
                                .map(|t| &t.id)
                                .eq(album.tracks.iter().map(|t| &t.id))
                        })
                    {
                        // The playable preview already fulfilled queue and menu requests.
                        app.cache_collection(album, true, CoverUse::Thumbnail);
                        app.start_artwork(cx);
                    }
                },
            );
        }
    }

    fn load_album_presentation(&mut self, id: &str, cx: &mut Context<Self>) {
        let web_url = self
            .library
            .collection(id)
            .and_then(|album| album.album_details.as_deref()?.url.clone());
        let albums = &mut self.live.as_mut().unwrap().album_presentations;
        if albums.contains_key(id) {
            return;
        }
        albums.insert(id.to_owned(), None);
        let id = id.to_owned();
        let requested = id.clone();
        self.catalog_request(
            cx,
            move |provider| {
                provider.fetch_album_presentation_with_url(&requested, web_url.as_deref())
            },
            move |app, result, _| {
                let albums = &mut app.live.as_mut().unwrap().album_presentations;
                match result {
                    Ok(presentation) => albums.insert(id, Some(presentation)),
                    Err(_) => albums.remove(&id),
                };
            },
        );
    }

    pub(crate) fn is_album_track_popular(&self, album_id: &str, track_id: &str) -> bool {
        self.live
            .as_ref()
            .and_then(|live| live.album_presentations.get(album_id))
            .and_then(Option::as_ref)
            .is_some_and(|album| album.popular_tracks.contains(track_id))
    }

    pub(crate) fn album_motion(
        &self,
        collection: &Collection,
        window: &mut Window,
        cx: &mut App,
    ) -> Option<Div> {
        if collection.kind != CollectionKind::Album {
            return None;
        }
        let (provider, url) = self.album_motion_source(&collection.id, cx)?;
        Some(MotionArtwork::in_viewport(
            (ElementId::from("album-motion"), collection.id.as_str()).into(),
            provider,
            url.to_owned(),
            MotionArtworkShape::Squircle,
            0.5,
            window,
            cx,
        ))
    }

    pub(super) fn album_motion_source(
        &self,
        album_id: &str,
        cx: &App,
    ) -> Option<(Arc<dyn CatalogProvider>, &str)> {
        if self.theme.reduce_motion || cx.reduce_motion() {
            return None;
        }
        let live = self.live.as_ref()?;
        let presentation = live.album_presentations.get(album_id)?.as_ref()?;
        Some((live.provider.clone(), presentation.motion_url.as_deref()?))
    }

    fn load_album_discovery(&mut self, id: &str, cx: &mut Context<Self>) {
        let discovery = &mut self.live.as_mut().unwrap().album_discovery;
        if discovery.contains_key(id) {
            return;
        }
        discovery.insert(id.to_owned(), None);
        let requested = id.to_owned();
        let id = requested.clone();
        self.catalog_request(
            cx,
            move |provider| provider.fetch_album_discovery(&requested),
            move |app, result, _| match result {
                Ok(discovery) => {
                    let albums = discovery
                        .other_versions
                        .iter()
                        .chain(&discovery.related_albums);
                    for collection in albums.chain(&discovery.playlists) {
                        app.cache_collection_summary(collection.clone());
                    }
                    app.live
                        .as_mut()
                        .unwrap()
                        .album_discovery
                        .insert(id, Some(discovery));
                }
                Err(_) => {
                    app.live.as_mut().unwrap().album_discovery.remove(&id);
                }
            },
        );
    }

    pub(crate) fn album_discovery(&self, id: &str) -> Option<&AlbumDiscovery> {
        self.live.as_ref()?.album_discovery.get(id)?.as_ref()
    }

    fn append_collection_tracks(&mut self, id: &str, tracks: Vec<Track>, cx: &mut Context<Self>) {
        let added = tracks.len();
        let Some(collection) = self.library.append_collection_tracks(id, tracks) else {
            return;
        };
        let cache = &mut self.live.as_mut().unwrap().tracks;
        for track in &collection.tracks[collection.tracks.len() - added..] {
            remember_track(cache, track);
        }
        let artwork = collection.artwork_url.clone();
        self.cache_collection_artwork(id, artwork.as_deref(), CoverUse::Thumbnail);
        self.apply_collection_update(id, false, true, cx);
    }

    fn apply_album_preview(&mut self, preview: Collection, cx: &mut Context<Self>) {
        if !preview.tracks.is_empty() {
            self.finish_collection(preview.id.clone(), Ok(preview), cx);
            return;
        }
        let active =
            self.stage_view == StageView::Collection && self.active_collection_id == preview.id;
        if let Some(previous) = self.library.collection(&preview.id) {
            // A refreshed header may supply a missing cover while preserving existing tracks.
            let missing_cover = previous.artwork_url.is_none();
            self.remember_album_artist_url(&preview);
            if active && missing_cover {
                self.cache_collection_artwork(
                    &preview.id,
                    preview.artwork_url.as_deref(),
                    CoverUse::Thumbnail,
                );
                self.start_artwork(cx);
            }
        } else if active {
            self.apply_collection_page(preview, false, cx);
        } else {
            self.cache_collection_summary(preview);
        }
    }

    fn apply_collection_page(
        &mut self,
        collection: Collection,
        complete: bool,
        cx: &mut Context<Self>,
    ) {
        let active =
            self.stage_view == StageView::Collection && self.active_collection_id == collection.id;
        let was_ready = active && self.stage_ready();
        let id = collection.id.clone();
        if self.playlist_editor.is_deleted(&id) {
            return;
        }
        self.cache_collection(collection, true, CoverUse::Thumbnail);
        self.apply_collection_update(&id, complete, was_ready, cx);
    }

    fn apply_collection_update(
        &mut self,
        id: &str,
        complete: bool,
        was_ready: bool,
        cx: &mut Context<Self>,
    ) {
        let active = self.stage_view == StageView::Collection && self.active_collection_id == id;
        self.extend_playlist_queue(id, complete, cx);
        if !complete
            && self
                .library
                .collection(id)
                .is_some_and(|collection| self.can_play_collection_tracks(collection))
            && self.take_collection_play_intent(id, false).is_some()
        {
            self.play_collection_by_id(id, cx);
        }
        self.load_playing_artwork(cx);
        if active {
            let (_, palette) = self.active_backdrop_source();
            self.apply_stage_palette(palette, cx);
            if !was_ready && self.stage_ready() {
                self.navigation_epoch += 1;
            }
        }
    }

    fn finish_collection(
        &mut self,
        id: String,
        result: CoreResult<Collection>,
        cx: &mut Context<Self>,
    ) {
        // A queued refresh means this snapshot may predate a confirmed favorite write.
        if self.favorite_playlist_id() == Some(id.as_str())
            && !self.live.as_ref().unwrap().playlist_refresh.contains(&id)
            && let Ok(collection) = &result
        {
            self.favorite_tracks = collection
                .tracks
                .iter()
                .map(|track| track.id.clone())
                .collect();
        }
        let status = result.map(|collection| self.apply_collection_page(collection, true, cx));
        if status.is_err() {
            self.extend_playlist_queue(&id, true, cx);
        }
        let play = self.take_collection_play_intent(&id, true);
        let playback_error = status.clone().err().map(Into::into);
        let live = self.live.as_mut().unwrap();
        live.collections
            .insert(id.clone(), LoadState::Complete(status.clone()));
        let completions = live.collection_completions.remove(&id).unwrap_or_default();
        if self.stage_view == StageView::Collection && self.active_collection_id == id {
            self.load_playlist_footer(cx);
        }
        if let Some(shuffle) = play
            && !self.run_collection_play(&id, shuffle, cx)
        {
            self.playback_error =
                Some(playback_error.unwrap_or_else(|| "No playable tracks.".into()));
        }
        for complete in completions {
            complete(self, status.clone(), cx);
        }
        if self.live.as_mut().unwrap().playlist_refresh.remove(&id) {
            self.refresh_edited_playlist(id, cx);
        }
    }

    pub(super) fn register_created_playlist(
        &mut self,
        collection: Collection,
        cx: &mut Context<Self>,
    ) {
        let id = collection.id.clone();
        self.playlist_editor.mark_created(id.clone());
        let live = self.live.as_mut().unwrap();
        live.known_personal_playlists.insert(id.clone());
        if !live.personal_playlists.contains(&id) {
            live.personal_playlists.insert(0, id.clone());
        }
        self.cache_collection_summary(collection);
        self.refresh_playlist_root(cx);
        self.select_collection(&id, cx);
        self.load_personal_playlists(cx);
    }

    pub(super) fn apply_playlist_details(
        &mut self,
        id: &str,
        edits: cortland_core::PlaylistEdits,
        cx: &mut Context<Self>,
    ) {
        if let Some(mut collection) = self.library.collection(id).cloned() {
            if let Some(name) = edits.name {
                collection.title = name;
            }
            if let Some(description) = edits.description {
                collection.editorial_notes = (!description.is_empty()).then_some(description);
            }
            if let Some(public) = edits.is_public {
                collection.playlist_public = Some(public);
                if !public {
                    collection.playlist_share_url = None;
                }
            }
            self.library.upsert_collection(collection, true);
        }
        if self
            .live
            .as_ref()
            .is_some_and(|live| live.collections.contains_key(id))
        {
            self.refresh_edited_playlist(id.to_owned(), cx);
        } else {
            self.load_collection(id.to_owned(), cx);
        }
    }

    pub(super) fn forget_deleted_playlist(&mut self, id: &str, cx: &mut Context<Self>) {
        self.set_playlist_pin(id, false, cx);
        self.playlist_editor.mark_deleted(id);
        let live = self.live.as_mut().unwrap();
        live.personal_playlists.retain(|playlist| playlist != id);
        live.known_personal_playlists.remove(id);
        live.playlist_scan.order.retain(|playlist| playlist != id);
        self.saved_collections.remove(id);
        self.clear_playlist_folder_cache();
        if self.active_collection_id == id && self.stage_view == StageView::Collection {
            self.select_nav(SidebarNav::AllPlaylists, cx);
        } else if matches!(
            self.stage_view,
            StageView::AllPlaylists | StageView::PlaylistFolder
        ) {
            self.load_playlist_page(cx);
        }
        self.back_history.retain(|entry| {
            entry.destination.stage != StageView::Collection
                || entry.destination.collection_id != id
        });
        self.forward_history.retain(|entry| {
            entry.destination.stage != StageView::Collection
                || entry.destination.collection_id != id
        });
    }

    pub(super) fn refresh_edited_playlist(&mut self, id: String, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        if matches!(live.collections.get(&id), Some(LoadState::Loading)) {
            live.playlist_refresh.insert(id);
        } else if live.collections.remove(&id).is_some() {
            self.load_collection(id, cx);
        }
    }

    pub(super) fn collection_loading(&self, id: &str) -> bool {
        matches!(
            self.live.as_ref().and_then(|live| live.collections.get(id)),
            Some(LoadState::Loading)
        )
    }

    pub(super) fn known_library_item(&self, item: &SearchResultId) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| live.known_library_items.contains(item))
    }

    pub(super) fn is_personal_playlist(&self, id: &str) -> bool {
        !self.playlist_editor.is_deleted(id)
            && self
                .live
                .as_ref()
                .is_some_and(|live| live.is_personal_playlist(id))
    }

    pub(crate) fn open_artist_credit(
        &mut self,
        id: Option<&str>,
        name: &str,
        cx: &mut Context<Self>,
    ) {
        if self.is_live() && id.is_some_and(|id| id.starts_with("r.")) {
            self.open_library_artist(name, id, cx);
        } else if let Some(id) = id.or_else(|| {
            self.editorial_artist_credit(name)
                .map(|credit| credit.id.as_str())
        }) {
            let id = id.to_owned();
            self.select_artist(&id, cx);
        } else if self.is_live() {
            self.open_library_artist(name, None, cx);
        }
    }

    pub(super) fn load_editorial_artists(&mut self, cx: &mut Context<Self>) {
        if self.live.is_none() {
            return;
        }
        let Some(album) = self
            .active_collection()
            .filter(|item| item.kind == CollectionKind::Album)
        else {
            return;
        };
        let queries = editorial_credit_queries(album);
        if let Some(id) = self.artist_id_for(album) {
            self.load_artist(id, cx);
        }
        self.load_editorial_artist_queries(queries, cx);
    }

    fn load_editorial_artist_queries(&mut self, queries: Vec<String>, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let queries: Vec<_> = queries
            .into_iter()
            .filter(|name| {
                !live.editorial_artist_credits.contains_key(name)
                    && live.pending_editorial_artist_credits.insert(name.clone())
            })
            .collect();
        if queries.is_empty() {
            return;
        }
        self.catalog_request(
            cx,
            move |provider| {
                if queries.len() <= 1 {
                    return Ok(queries
                        .into_iter()
                        .map(|name| {
                            let credit = provider
                                .search_artists(&name)
                                .map(|artists| resolve_artist_credit(&name, &artists));
                            (name, credit)
                        })
                        .collect::<Vec<_>>());
                }
                Ok(std::thread::scope(|scope| {
                    let workers: Vec<_> = queries
                        .into_iter()
                        .map(|name| {
                            scope.spawn(move || {
                                let credit = provider
                                    .search_artists(&name)
                                    .map(|artists| resolve_artist_credit(&name, &artists));
                                (name, credit)
                            })
                        })
                        .collect();
                    workers
                        .into_iter()
                        .filter_map(|worker| worker.join().ok())
                        .collect::<Vec<_>>()
                }))
            },
            |app, result, _| {
                for (name, matched) in result.unwrap_or_default() {
                    app.live
                        .as_mut()
                        .unwrap()
                        .pending_editorial_artist_credits
                        .remove(&name);
                    if let Ok(matched) = matched {
                        let credit = matched.map(|(artist, credit)| {
                            app.cache_artist(artist, false);
                            credit
                        });
                        app.live
                            .as_mut()
                            .unwrap()
                            .editorial_artist_credits
                            .insert(name, credit);
                    }
                }
            },
        );
    }

    pub(crate) fn editorial_artist_credit(&self, name: &str) -> Option<&ArtistCredit> {
        self.live
            .as_ref()?
            .editorial_artist_credits
            .get(name)?
            .as_ref()
    }

    pub(super) fn load_menu_artist(
        &mut self,
        id: Option<String>,
        name: String,
        cx: &mut Context<Self>,
    ) {
        if self.live.is_none() {
            return;
        }
        if let Some(id) = id {
            if self
                .library
                .artist(&id)
                .is_none_or(|artist| artist.artwork_url.is_none())
            {
                self.load_artist(id, cx);
            }
        } else if !name.trim().is_empty() {
            self.load_editorial_artist_queries(vec![name], cx);
        }
    }

    pub(super) fn artist_songs_loading(&self, id: &str) -> bool {
        self.live
            .as_ref()
            .is_some_and(|live| matches!(live.artists.get(id), Some(LoadState::Loading)))
    }

    pub(super) fn load_artist(&mut self, id: String, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        if live.artists.contains_key(&id) {
            return;
        }
        live.artists.insert(id.clone(), LoadState::Loading);
        if let Some((portrait_id, url)) = self
            .library
            .artist(&id)
            .and_then(|artist| Some((artist.portrait_id.clone(), artist.artwork_url.clone()?)))
        {
            self.enqueue_cover(&portrait_id, Some(&url), CoverUse::Card);
            self.start_artwork(cx);
        }
        let requested = id.clone();
        self.catalog_request_progressively(
            cx,
            None,
            move |provider, preview| provider.fetch_artist_progressively(&requested, preview),
            Self::apply_artist_page,
            move |app, result, cx| {
                let status = result.map(|page| app.apply_artist_page(page, cx));
                app.finish_artist_songs(&id, cx);
                app.live
                    .as_mut()
                    .unwrap()
                    .artists
                    .insert(id, LoadState::Complete(status));
            },
        );
    }

    fn artist_web_url(&self, id: &str) -> Option<&str> {
        self.library
            .artist(id)
            .and_then(|artist| artist.web_url.as_deref())
            .or_else(|| {
                self.live
                    .as_ref()?
                    .artist_url_hints
                    .get(id)
                    .map(String::as_str)
            })
    }

    fn load_artist_hero(&mut self, cx: &mut Context<Self>) {
        let id = self.active_artist_id.clone();
        let web_url = self.artist_web_url(&id).map(str::to_owned);
        let live = self.live.as_mut().unwrap();
        let prefetched = live
            .prefetched_presentation
            .as_ref()
            .is_some_and(|entry| entry.id.as_ref() == id);
        if prefetched {
            let entry = live.prefetched_presentation.take().unwrap();
            if let Some((hero, stamp)) = entry.hero {
                let bytes = hero.pixel_bytes();
                live.artist_hero_loads.remove(&id);
                live.artist_wide_heroes.store(entry.id, *hero, bytes, stamp);
                self.trim_artist_heroes(cx);
            }
            self.apply_artist_presentation(id.clone(), entry.page, cx);
        }
        let live = self.live.as_mut().unwrap();
        if live.artist_prefetch.as_deref() == Some(id.as_str()) {
            return;
        }
        let state = live.artist_hero_loads.get(&id);
        if matches!(
            state,
            Some(ArtistHeroLoad::Loading | ArtistHeroLoad::Portrait)
        ) || live.artist_wide_heroes.get(&id).is_some()
        {
            return;
        }
        let rejected = if live
            .rejected_artist_still
            .as_ref()
            .is_some_and(|(source, _)| source.as_ref() == id)
        {
            live.rejected_artist_still.take().map(|(_, url)| url)
        } else {
            None
        };
        let cached_presentation = (prefetched || state.is_none())
            .then(|| live.artist_presentations.get(&id))
            .flatten()
            .cloned();
        live.artist_hero_loads
            .insert(id.clone(), ArtistHeroLoad::Loading);
        let requested_at = live.artist_wide_heroes.stamp();
        let cold = live.cold_artist_heroes.get(id.as_str()).cloned();
        let compacting = live.compacting_artist_heroes.get(id.as_str()).cloned();
        let request = id.clone();
        self.catalog_request_progressively(
            cx,
            None,
            move |provider, preview| {
                if let Some(hero) = compacting.or_else(|| cold.and_then(|hero| hero.restore())) {
                    return Ok(Some(hero));
                }
                if let Some(presentation) = cached_presentation
                    && let Ok(hero) =
                        load_artist_still(provider, &presentation, rejected.as_deref())
                {
                    return Ok(hero);
                }
                // A cached URL may have expired while the still was out of the decoded cache.
                let artwork = provider.artist_presentation_at(&request, web_url.as_deref())?;
                preview((request, artwork.clone()));
                load_artist_still(provider, &artwork, None)
            },
            |app, (id, presentation), cx| app.apply_artist_presentation(id, presentation, cx),
            move |app, result, cx| {
                let active =
                    (app.stage_view == StageView::Artist).then_some(app.active_artist_id.as_str());
                let live = app.live.as_mut().unwrap();
                match result {
                    Ok(Some(hero)) => {
                        let bytes = hero.pixel_bytes();
                        live.artist_hero_loads.remove(&id);
                        live.artist_wide_heroes.store(
                            id.as_str().into(),
                            hero,
                            bytes,
                            requested_at,
                        );
                    }
                    Ok(None) => {
                        live.artist_hero_loads
                            .insert(id.clone(), ArtistHeroLoad::Portrait);
                    }
                    Err(_) => {
                        live.artist_hero_loads
                            .insert(id.clone(), ArtistHeroLoad::Failed);
                    }
                }
                let selected = active == Some(id.as_str());
                app.trim_artist_heroes(cx);
                if selected {
                    app.enqueue_fallback_artist_portrait();
                    app.start_artwork(cx);
                }
            },
        );
    }

    fn apply_artist_presentation(
        &mut self,
        id: String,
        presentation: ArtistPresentation,
        cx: &mut Context<Self>,
    ) {
        if let Some(url) = &presentation.logo_url {
            self.enqueue_artwork(url, Some(url), ArtworkKind::Wordmark);
        }
        self.live
            .as_mut()
            .unwrap()
            .artist_presentations
            .insert(id, presentation);
        self.start_artwork(cx);
    }

    fn trim_artist_heroes(&mut self, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let active =
            (self.stage_view == StageView::Artist).then_some(self.active_artist_id.as_str());
        if let Some(entry) = &mut live.prefetched_presentation
            && let Some((hero, _)) = &entry.hero
            && live.artist_wide_heroes.bytes + hero.pixel_bytes() > ARTIST_HERO_BUDGET
        {
            entry.hero = None;
        }
        let mut jobs = Vec::new();
        live.artist_wide_heroes.trim_where(
            |source, entry| (Some(source) != active).then(|| entry.last_used.get()),
            |source, hero| {
                if live.compacting_artist_heroes.len()
                    + live.compacting_covers.len()
                    + live.compacting_wordmarks.len()
                    < COVER_COMPACTION_LIMIT
                    && !live.compacting_artist_heroes.contains_key(&source)
                    && live.cold_artist_heroes.get(&source).is_none()
                {
                    live.compacting_artist_heroes
                        .insert(source.clone(), hero.clone());
                    jobs.push((source, hero));
                }
            },
        );
        for (source, hero) in jobs {
            cx.spawn(async move |this, cx| {
                let cold = cx
                    .background_executor()
                    .spawn(async move { ColdArtistHero::encode(hero) })
                    .await;
                let _ = this.update(cx, |app, _| {
                    let live = app.live.as_mut().unwrap();
                    live.compacting_artist_heroes.remove(&source);
                    if let Some(cold) = cold {
                        let bytes = cold.pixel_bytes();
                        let access = live.cold_artist_heroes.stamp();
                        live.cold_artist_heroes
                            .insert(source, Arc::new(cold), bytes, access, None);
                    }
                });
            })
            .detach();
        }
    }

    fn artist_presentation(&self, id: &str) -> Option<&ArtistPresentation> {
        self.live.as_ref()?.artist_presentations.get(id)
    }

    pub(crate) fn artist_bio<'a>(&'a self, artist: &'a Artist) -> Option<&'a str> {
        self.artist_presentation(&artist.id)
            .and_then(|page| page.bio.as_deref())
            .or_else(|| artist.bio.as_deref().filter(|bio| !bio.trim().is_empty()))
    }

    fn load_artist_concerts(&mut self, cx: &mut Context<Self>) {
        let id = self.active_artist_id.clone();
        let schedules = &mut self.live.as_mut().unwrap().artist_concert_schedules;
        if schedules.contains_key(&id) {
            return;
        }
        schedules.insert(id.clone(), None);
        let request = id.clone();
        self.catalog_request(
            cx,
            move |provider| provider.artist_concerts(&request),
            move |app, result, _| {
                let schedules = &mut app.live.as_mut().unwrap().artist_concert_schedules;
                match result {
                    Ok(events) => {
                        schedules.insert(id, Some(events));
                    }
                    Err(_) => {
                        schedules.remove(&id);
                    }
                }
            },
        );
    }

    pub(crate) fn artist_concerts(&self) -> Option<&[ArtistConcert]> {
        let live = self.live.as_ref()?;
        let id = &self.active_artist_id;
        let concerts = live
            .artist_concert_schedules
            .get(id)
            .and_then(Option::as_deref)
            .or_else(|| {
                live.artist_presentations
                    .get(id)
                    .map(|presentation| presentation.concerts.as_slice())
            })?;
        (!concerts.is_empty()).then_some(concerts)
    }

    pub(crate) fn artist_concerts_loading(&self) -> bool {
        self.live.as_ref().is_some_and(|live| {
            matches!(
                live.artist_concert_schedules.get(&self.active_artist_id),
                Some(None)
            )
        })
    }

    pub(crate) fn artist_hero(&self) -> Option<&ArtistHero> {
        self.live
            .as_ref()?
            .artist_wide_heroes
            .get(&self.active_artist_id)
    }

    pub(crate) fn artist_uses_portrait(&self) -> bool {
        self.live.as_ref().is_none_or(|live| {
            matches!(
                live.artist_hero_loads.get(&self.active_artist_id),
                Some(ArtistHeroLoad::Portrait | ArtistHeroLoad::Failed)
            )
        })
    }

    fn trim_wordmarks(&mut self, active: Option<&str>, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let mut jobs = Vec::new();
        live.artwork_wordmarks.trim_where(
            |source, entry| (Some(source) != active).then(|| entry.last_used.get()),
            |source, image| {
                if live.compacting_artist_heroes.len()
                    + live.compacting_covers.len()
                    + live.compacting_wordmarks.len()
                    < COVER_COMPACTION_LIMIT
                    && !live.compacting_wordmarks.contains_key(&source)
                    && live.cold_wordmarks.get(&source).is_none()
                {
                    live.compacting_wordmarks
                        .insert(source.clone(), image.clone());
                    jobs.push((source, image));
                }
            },
        );
        for (source, image) in jobs {
            cx.spawn(async move |this, cx| {
                let cold = cx
                    .background_executor()
                    .spawn(async move { ColdWordmark::encode(image) })
                    .await;
                let _ = this.update(cx, |app, _| {
                    let live = app.live.as_mut().unwrap();
                    live.compacting_wordmarks.remove(&source);
                    if let Some(cold) = cold {
                        let bytes = cold.image.bytes();
                        let access = live.cold_wordmarks.stamp();
                        live.cold_wordmarks
                            .insert(source, Arc::new(cold), bytes, access, None);
                    }
                });
            })
            .detach();
        }
    }

    fn active_artist_logo_url(&self) -> Option<&str> {
        (self.stage_view == StageView::Artist)
            .then(|| {
                self.artist_presentation(&self.active_artist_id)?
                    .logo_url
                    .as_deref()
            })
            .flatten()
    }

    fn active_artist_logo_source(&self) -> Option<Arc<str>> {
        let url = self.active_artist_logo_url()?;
        self.live.as_ref()?.artwork_sources.get(url).cloned()
    }

    pub(crate) fn artist_logo(&self) -> (Option<ArtworkWithBleed>, bool) {
        let Some(live) = &self.live else {
            return (None, false);
        };
        let Some(url) = self.active_artist_logo_url() else {
            return (None, false);
        };
        let (request, _) = live.artwork_request(url, ArtworkKind::Wordmark);
        (
            live.artwork_wordmarks.get(&request.source).cloned(),
            live.artwork_pending.contains(&request),
        )
    }

    pub(crate) fn artist_motion_source(
        &self,
        cx: &App,
    ) -> Option<(Arc<dyn CatalogProvider>, &str)> {
        if self.theme.reduce_motion || cx.reduce_motion() {
            return None;
        }
        Some((
            self.live.as_ref()?.provider.clone(),
            self.artist_hero()?.motion_url.as_deref()?,
        ))
    }

    fn active_artist_portrait_source(&self) -> Option<Arc<str>> {
        if self.stage_view != StageView::Artist || !self.artist_uses_portrait() {
            return None;
        }
        let id = &self.active_artist()?.portrait_id;
        self.live.as_ref()?.artwork_sources.get(id).cloned()
    }

    fn reload_artist_cover(&mut self) {
        let Some(artist) = self.active_artist() else {
            return;
        };
        let Some((request, _)) = self.registered_cover_request(&artist.portrait_id) else {
            return;
        };
        self.live
            .as_mut()
            .unwrap()
            .queue_artwork(request, ArtworkDemand::Persistent);
    }

    fn enqueue_fallback_artist_portrait(&mut self) {
        if self.stage_view == StageView::Artist
            && self.artist_uses_portrait()
            && let Some(artist) = self.active_artist()
            && let Some(url) = artist.artwork_url.clone()
        {
            let id = artist.portrait_id.clone();
            self.enqueue_artwork(&id, Some(&url), ArtworkKind::Portrait);
        }
    }

    fn apply_artist_page(&mut self, page: ArtistPage, cx: &mut Context<Self>) {
        let active = self.stage_view.is_artist() && self.active_artist_id == page.artist.id;
        let was_ready = active && self.stage_ready();
        let palette = page.artist.palette;
        let incomplete = &mut self.live.as_mut().unwrap().artist_songs_incomplete;
        if page.top_songs_complete {
            incomplete.remove(&page.artist.id);
        } else {
            incomplete.insert(page.artist.id.clone());
        }
        self.enqueue_cover(
            &page.artist.portrait_id,
            page.artist.artwork_url.as_deref(),
            CoverUse::Card,
        );
        let hints = &mut self.live.as_mut().unwrap().artist_url_hints;
        for related in &page.artist.related.similar_artists {
            if let Some(url) = &related.web_url {
                hints.insert(related.id.clone(), url.clone());
            }
        }
        let complete_id = page.top_songs_complete.then(|| page.artist.id.clone());
        self.cache_artist(page.artist, true);
        if active {
            self.enqueue_fallback_artist_portrait();
        }
        for track in page.tracks {
            self.cache_track(track);
        }
        if let Some(id) = complete_id {
            self.finish_artist_songs(&id, cx);
        }
        for collection in page.collections {
            let active = self.stage_view == StageView::Collection
                && self.active_collection_id == collection.id;
            if collection.kind != CollectionKind::Album || active || !collection.tracks.is_empty() {
                self.cache_collection(collection, false, CoverUse::Card);
            } else {
                if let Some(url) = &collection.artwork_url {
                    let live = self.live.as_mut().unwrap();
                    let kind = ArtworkKind::Cover(CoverUse::Card.side(live.artwork_scale));
                    let (request, location) = live.artwork_request(url, kind);
                    live.remember_artwork(&collection.id, &request.source, location.into());
                    // Song rows can reuse the release cover when their own art is missing.
                    live.deferred_artist_releases.insert(collection.id.clone());
                }
                self.cache_collection_summary(collection);
            }
        }
        self.load_playing_artwork(cx);
        if active {
            self.apply_stage_palette(palette, cx);
            if !was_ready {
                self.navigation_epoch += 1;
            }
        }
        cx.notify();
    }

    pub(crate) fn artist_needs_status(&self) -> bool {
        self.live.is_some() && !self.stage_loading().is_some_and(Result::is_ok)
    }

    pub(crate) fn artist_songs_complete(&self) -> bool {
        self.live.as_ref().is_none_or(|live| {
            !live
                .artist_songs_incomplete
                .contains(&self.active_artist_id)
        })
    }

    pub(crate) fn stage_catalog_error(&self) -> Option<&CoreError> {
        self.stage_loading()
            .and_then(|result| result.as_ref().err())
    }

    pub(super) fn refresh_library(&mut self, cx: &mut Context<Self>) {
        let Some(live) = &mut self.live else { return };
        live.provider.invalidate_library_cache();
        live.known_library_items.clear();
        self.added_items.clear();
        self.reset_search_scope(cx);
        self.invalidate_library_sections(cx);
        self.clear_playlist_folder_cache();
        self.load_personal_playlists(cx);
        self.load_playlist_pins(cx);
        if matches!(
            self.stage_view,
            StageView::AllPlaylists | StageView::PlaylistFolder
        ) {
            self.load_playlist_page(cx);
        }
        if let Some(id) = self.favorite_playlist_id() {
            self.refresh_edited_playlist(id.to_owned(), cx);
        }
        if self.stage_view == StageView::Collection
            && self.is_personal_playlist(&self.active_collection_id)
            && self.favorite_playlist_id() != Some(self.active_collection_id.as_str())
        {
            self.refresh_edited_playlist(self.active_collection_id.clone(), cx);
        }
        cx.notify();
    }

    pub(super) fn reset_search_scope(&mut self, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            live.preview_search = None;
            live.searches.clear();
            if self.stage_view.is_search() {
                self.load_search(self.search_query.to_string(), cx);
            }
        }
    }

    pub(super) fn cancel_search_preview(&mut self) {
        if let Some(live) = &mut self.live {
            live.preview_search = None;
            let submitted = if self.stage_view.is_search() {
                self.search_query.trim()
            } else {
                ""
            };
            live.update_search_preview("", submitted);
        }
    }

    pub(super) fn debounce_search(&mut self, query: String, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            live.artwork_intent = None;
            let query = query.trim().to_owned();
            live.update_search_preview(&query, self.search_query.as_ref());
            live.preview_search = Some(cx.spawn(async move |this, cx| {
                cx.background_executor()
                    .timer(Duration::from_millis(120))
                    .await;
                let _ = this.update(cx, |app, cx| app.load_search(query, cx));
            }));
        }
    }

    pub(super) fn load_search(&mut self, query: String, cx: &mut Context<Self>) {
        let query = query.trim().to_owned();
        if self.live.is_none() || query.is_empty() {
            return;
        }
        let Some(dispatch) = self
            .live
            .as_mut()
            .unwrap()
            .begin_search(&query, self.search_query.as_ref())
        else {
            self.load_search_artwork(&query, cx);
            return;
        };
        cx.notify();
        let scope = self.app_settings().library.default_search_scope;
        let term = query.clone();
        let catalog_query = query.clone();
        let catalog_dispatch = dispatch.clone();
        let catalog_start = dispatch.clone();
        self.catalog_request(
            cx,
            move |provider| provider.search_while(&term, &|| catalog_start.active()),
            move |app, result, cx| {
                let Some(state) = app
                    .live
                    .as_mut()
                    .and_then(|live| live.current_search(&catalog_query, &catalog_dispatch))
                else {
                    return;
                };
                state.pending -= 1;
                let Some(mut result) = result.transpose() else {
                    return;
                };
                state.catalog_failed = result.is_err();
                if let Some(library) = state.library.take() {
                    result = combine_search_results(result, library, scope);
                }
                state.catalog = Some(result.map(|results| {
                    RankedCatalogResults::with_scope(results, &catalog_query, scope)
                }));
                app.search_updated(&catalog_query, cx);
            },
        );
        let term = query.clone();
        let library_start = dispatch.clone();
        let preview_query = query.clone();
        let preview_dispatch = dispatch.clone();
        self.catalog_request_progressively(
            cx,
            None,
            move |provider, preview| {
                provider.search_library_progressively(&term, &|| library_start.active(), preview)
            },
            move |app, library, cx| {
                if let Some(state) = app
                    .live
                    .as_mut()
                    .and_then(|live| live.current_search(&preview_query, &preview_dispatch))
                    && state.merge_library(library, &preview_query, scope)
                {
                    app.search_updated(&preview_query, cx);
                }
            },
            move |app, result, cx| {
                let Some(state) = app
                    .live
                    .as_mut()
                    .and_then(|live| live.current_search(&query, &dispatch))
                else {
                    return;
                };
                state.pending -= 1;
                if let Ok(Some(library)) = result
                    && state.merge_library(library, &query, scope)
                {
                    app.search_updated(&query, cx);
                }
            },
        );
    }

    fn search_updated(&mut self, query: &str, cx: &mut Context<Self>) {
        let live = self.live.as_mut().unwrap();
        let state = &live.searches[query];
        let results = state
            .catalog
            .as_ref()
            .and_then(|result| result.as_ref().ok());
        if let Some(results) = results {
            let results = &results.results;
            self.favorite_artists
                .extend(results.favorite_artist_ids.iter().cloned());
            live.known_personal_playlists
                .extend(results.library_playlist_ids.iter().cloned());
            live.known_library_items
                .extend(results.library_matches.iter().cloned());
            for artist in &results.artists {
                self.library.upsert_artist(artist.clone(), false);
            }
            for collection in &results.collections {
                self.library.upsert_collection(collection.clone(), false);
            }
            for track in &results.tracks {
                remember_track(&mut live.tracks, track);
            }
        }
        self.load_search_artwork(query, cx);
        self.load_playing_artwork(cx);
    }

    fn load_search_artwork(&mut self, query: &str, cx: &mut Context<Self>) {
        let live = self.live.as_ref().unwrap();
        let Some(Ok(results)) = self.live_search(query) else {
            return;
        };
        let submitted = self.stage_view.is_search() && self.search_query.as_ref() == query;
        if !submitted && live.preview_query != query {
            return;
        }
        let requests: Vec<_> = search_artwork(results, submitted)
            .into_iter()
            .map(|(id, url, priority)| (id.to_owned(), url.to_owned(), priority))
            .collect();
        self.live.as_mut().unwrap().artwork_search_focus = (
            query.to_owned(),
            requests
                .iter()
                .filter(|(_, _, priority)| *priority)
                .map(|(id, _, _)| id.clone())
                .collect(),
        );
        for (id, url, _) in requests {
            let card = submitted
                && (self.library.collection(&id).is_some() || self.library.artist(&id).is_some());
            self.enqueue_cover(
                &id,
                Some(&url),
                if card {
                    CoverUse::Card
                } else {
                    CoverUse::Thumbnail
                },
            );
        }
        self.start_artwork(cx);
    }

    pub(crate) fn search_fetching(&self, query: &str) -> bool {
        self.live
            .as_ref()
            .and_then(|live| live.searches.get(query.trim()))
            .is_some_and(|state| state.catalog.is_none())
    }

    pub(crate) fn live_search(
        &self,
        query: &str,
    ) -> Option<Result<&RankedCatalogResults, Option<&CoreError>>> {
        let live = self.live.as_ref()?;
        Some(
            live.searches
                .get(query.trim())
                .and_then(|state| state.catalog.as_ref())
                .ok_or(None)
                .and_then(|catalog| catalog.as_ref().map_err(Some)),
        )
    }

    pub(crate) fn render_catalog_status(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        if self.active_artist_id.is_empty() && matches!(self.stage_view, StageView::Artist) {
            return div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(self.theme.text_secondary)
                .child("Find an artist in Search.")
                .into_any_element();
        }
        let status = if let Some(error) = self.stage_catalog_error() {
            Some(self.catalog_error_status(error, cx))
        } else if self.stage_view == StageView::Collection {
            self.collection_loading_status(window, cx)
        } else {
            Some(self.catalog_loading_status())
        };
        div()
            .relative()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .children(status)
            .into_any_element()
    }

    pub(crate) fn collection_loading_status(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let opacity = delayed_loading_opacity(
            ElementId::from((
                ElementId::from("collection-loading"),
                self.active_collection_id.as_str(),
            )),
            COLLECTION_LOADING_DELAY,
            self.theme.reduce_motion,
            window,
            cx,
        );
        (opacity > 0.)
            .then(|| centered_loading_indicator(&self.theme, "Loading Apple Music", opacity))
    }

    pub(crate) fn catalog_loading_status(&self) -> AnyElement {
        centered_loading_indicator(&self.theme, "Loading Apple Music", 1.)
    }

    pub(crate) fn catalog_error_status(
        &self,
        error: &CoreError,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = self.theme;
        div()
            .px_4()
            .flex()
            .items_center()
            .gap_3()
            .text_color(theme.text_secondary)
            .child(error.to_string())
            .children(error.can_retry_read().then(|| {
                gpui_kit::base::Link::new("retry-apple-music")
                    .child("Retry")
                    .text_color(theme.accent_text)
                    .on_click(cx.listener(|app, _, _, cx| app.retry_catalog(cx)))
            }))
            .into_any_element()
    }

    pub(super) fn stage_loading(&self) -> Option<&CoreResult<()>> {
        let live = self.live.as_ref()?;
        let state = match self.stage_view {
            StageView::Collection => live.collections.get(&self.active_collection_id),
            stage if stage.is_artist() => live.artists.get(&self.active_artist_id),
            _ => None,
        };
        match state {
            Some(LoadState::Complete(result)) => Some(result),
            _ => None,
        }
    }

    pub(super) fn stage_ready(&self) -> bool {
        if self.live.is_none() || self.stage_view.is_search() {
            return true;
        }
        if self.stage_view.is_artist() && self.active_artist().is_some() {
            return true;
        }
        if self.stage_view == StageView::Collection && self.active_collection().is_some() {
            return true;
        }
        self.stage_loading().is_some_and(Result::is_ok)
    }

    pub(crate) fn collection_tracks_ready(&self) -> bool {
        self.live.is_none() || self.stage_loading().is_some_and(Result::is_ok)
    }

    pub(super) fn collection_load_complete(&self, id: &str) -> bool {
        self.live
            .as_ref()
            .and_then(|live| live.collections.get(id))
            .is_none_or(|state| matches!(state, LoadState::Complete(Ok(()))))
    }

    pub(crate) fn placeholder_cover(&self) -> CoverImage {
        self.fallback_cover.image.clone()
    }

    pub(crate) fn retry_catalog(&mut self, cx: &mut Context<Self>) {
        match self.stage_view {
            StageView::Discovery(page) => return self.retry_discovery(page, cx),
            StageView::Library(section) => return self.refresh_library_section(section, cx),
            StageView::AllPlaylists | StageView::FavoriteSongs | StageView::PlaylistFolder => {
                return self.retry_playlist_page(cx);
            }
            _ => {}
        }
        let Some(live) = &mut self.live else { return };
        match self.stage_view {
            StageView::Collection => {
                live.collections.remove(&self.active_collection_id);
            }
            stage if stage.is_artist() => {
                live.artists.remove(&self.active_artist_id);
            }
            _ => {
                live.searches.remove(self.search_query.trim());
            }
        }
        self.load_current_stage(cx);
        cx.notify();
    }

    pub(super) fn cache_browse_results(&mut self, results: CatalogResults) {
        let Some(live) = &mut self.live else { return };
        live.known_personal_playlists
            .extend(results.library_playlist_ids);
        live.known_library_items.extend(results.library_matches);
        for collection in results.collections {
            self.cache_collection_summary(collection);
        }
        for artist in results.artists {
            self.cache_artist(artist, false);
        }
        for track in results.tracks {
            remember_track(&mut self.live.as_mut().unwrap().tracks, &track);
        }
    }

    fn cache_collection_summary(&mut self, collection: Collection) {
        if self.playlist_editor.is_deleted(&collection.id) {
            return;
        }
        self.remember_album_artist_url(&collection);
        self.library.upsert_collection(collection, false);
    }

    fn remember_album_artist_url(&mut self, collection: &Collection) {
        if let Some(id) = &collection.artist_id
            && let Some(url) = collection
                .album_details
                .as_ref()
                .and_then(|details| details.artist_url.as_ref())
        {
            self.live
                .as_mut()
                .unwrap()
                .artist_url_hints
                .insert(id.clone(), url.clone());
        }
    }

    pub(crate) fn demand_cover(
        &self,
        id: &str,
        url: Option<&str>,
        width: Pixels,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (request, location) = self.live.as_ref()?.cover_request(url?, width);
        self.demand_artwork_request(id, request, location, cx.weak_entity())
    }

    pub(super) fn demand_browse_card(
        &self,
        id: &str,
        url: &str,
        size: CardArtworkSize,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let live = self.live.as_ref()?;
        let (request, location) = live.artwork_request(url, ArtworkKind::Card(size));
        self.demand_artwork_request(id, request, location, cx.weak_entity())
    }

    pub(crate) fn demand_registered_cover(
        &self,
        id: &str,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        let (request, location) = self.registered_cover_request(id)?;
        self.demand_artwork_request(id, request, location, cx.weak_entity())
    }

    fn registered_cover_request(&self, id: &str) -> Option<(ArtworkRequest, Arc<str>)> {
        let live = self.live.as_ref()?;
        let source = live.artwork_sources.get(id)?.clone();
        let location = live.artwork_locations.get(&source)?;
        let side = if live.deferred_artist_releases.contains(id) {
            location
                .cover_side
                .max(CoverUse::Card.side(live.artwork_scale))
        } else {
            location.cover_side
        };
        if side == 0 {
            return None;
        }
        Some((
            ArtworkRequest {
                source,
                kind: ArtworkKind::Cover(side),
            },
            location.url.clone(),
        ))
    }

    fn evicted_cover_request(&self, id: &str) -> Option<(ArtworkRequest, Arc<str>)> {
        let live = self.live.as_ref()?;
        let (request, location) = self.registered_cover_request(id)?;
        (!live.artwork_cached(&request) && !live.artwork_waiting(&request, &location))
            .then_some((request, location))
    }

    fn track_release_requests<'a>(
        &'a self,
        track: &'a Track,
        demand: ArtworkDemand,
    ) -> impl Iterator<Item = (ArtworkRequest, Arc<str>)> + 'a {
        let live = self.live.as_ref();
        let available = live.is_some_and(|live| {
            self.cached_cover(&track.id).is_none() && !live.cover_pending(&track.id)
        });
        self.track_album_cover_ids(track)
            .take_while(move |id| available && self.cached_cover(id).is_none())
            .filter_map(|id| self.registered_cover_request(id))
            .filter(move |(request, location)| {
                live.is_some_and(|live| {
                    !live.artwork_waiting(request, location)
                        || demand == ArtworkDemand::Persistent
                            && live.viewport_artwork.contains(request)
                })
            })
    }

    pub(crate) fn demand_track_cover(
        &self,
        track: &Track,
        width: Pixels,
        app: WeakEntity<Self>,
    ) -> Option<AnyElement> {
        let live = self.live.as_ref()?;
        // Queue tracks may become visible before any catalog surface registers their covers.
        track
            .artwork_url
            .as_deref()
            .and_then(|url| {
                let (request, location) = live.cover_request(url, width);
                self.demand_artwork_request(&track.id, request, location, app.clone())
            })
            .or_else(|| self.demand_track_release_covers(track, app))
    }

    fn demand_track_release_covers(
        &self,
        track: &Track,
        app: WeakEntity<Self>,
    ) -> Option<AnyElement> {
        if self.evicted_cover_request(&track.id).is_none() {
            self.track_release_requests(track, ArtworkDemand::Viewport)
                .next()?;
        }
        let id = track.id.clone();
        let draw = self.live.as_ref()?.artwork_draw;
        let epoch = self.navigation_epoch;
        Some(
            prioritized_viewport_intent(rems(4.), move |cx| {
                let _ = app.update(cx, |app, cx| {
                    let live = app.live.as_ref().unwrap();
                    if app.navigation_epoch != epoch
                        || live.artwork_draw != draw
                        || live.artwork.len() >= ARTWORK_CONCURRENCY * 4
                    {
                        return;
                    }
                    let Some(track) = app.library_track(&id) else {
                        return;
                    };
                    let requests = if let Some(reload) = app.evicted_cover_request(&track.id) {
                        vec![reload]
                    } else {
                        // A direct cover may have been queued by an earlier viewport intent.
                        app.track_release_requests(track, ArtworkDemand::Viewport)
                            .collect()
                    };
                    if app.queue_release_requests(requests, ArtworkDemand::Viewport) {
                        app.start_artwork(cx);
                    }
                });
            })
            .into_any_element(),
        )
    }

    pub(crate) fn demand_song_release_covers(
        &self,
        id: &str,
        artwork_id: &str,
        cx: &Context<Self>,
    ) -> Option<AnyElement> {
        if self.cached_cover(artwork_id).is_some() {
            return None;
        }
        if let Some(demand) = self.demand_registered_cover(artwork_id, cx) {
            return Some(demand);
        }
        self.demand_track_release_covers(self.library_track(id)?, cx.weak_entity())
    }

    fn queue_release_requests(
        &mut self,
        requests: Vec<(ArtworkRequest, Arc<str>)>,
        demand: ArtworkDemand,
    ) -> bool {
        let live = self.live.as_mut().unwrap();
        let mut queued = false;
        for (request, _) in requests {
            queued |= live.queue_artwork(request, demand).is_some();
        }
        queued
    }

    fn queue_playing_release_fallback(&mut self) {
        let requests = self
            .current_track()
            .into_iter()
            .flat_map(|track| self.track_release_requests(track, ArtworkDemand::Persistent))
            .collect::<Vec<_>>();
        self.queue_release_requests(requests, ArtworkDemand::Persistent);
    }

    fn demand_artwork_request(
        &self,
        id: &str,
        request: ArtworkRequest,
        location: impl AsRef<str> + Into<Arc<str>>,
        app: WeakEntity<Self>,
    ) -> Option<AnyElement> {
        let live = self.live.as_ref()?;
        if live.artwork_sources.get(id) == Some(&request.source) {
            if live.artwork_cached(&request) {
                if !matches!(request.kind, ArtworkKind::Cover(_)) {
                    return None;
                }
                let image = live.cover(id)?.image.clone();
                return Some(
                    observe_viewport(rems(4.), move |_, _| image.mark_visible()).into_any_element(),
                );
            }
            if live.artwork_waiting(&request, location.as_ref()) {
                return None;
            }
        }
        let location = location.into();
        let id = id.to_owned();
        let draw = live.artwork_draw;
        let epoch = self.navigation_epoch;
        Some(
            prioritized_viewport_intent(rems(4.), move |cx| {
                let _ = app.update(cx, |app, cx| {
                    let live = app.live.as_mut().unwrap();
                    if app.navigation_epoch != epoch
                        || live.artwork_draw != draw
                        || live.artwork.len() >= ARTWORK_CONCURRENCY * 4
                    {
                        return;
                    }
                    let previous = live
                        .artwork_sources
                        .insert(id.clone(), request.source.clone());
                    if let ArtworkKind::Card(size) = request.kind {
                        live.artwork_card_sizes.insert(id.clone(), size);
                    }
                    live.remember_artwork_location(&request.source, location.clone());
                    if !live.artwork_waiting(&request, &location)
                        && live
                            .queue_artwork(request.clone(), ArtworkDemand::Viewport)
                            .is_some()
                    {
                        app.start_artwork(cx);
                    } else if previous.as_ref() != Some(&request.source)
                        && live.artwork_cached(&request)
                    {
                        cx.notify();
                    }
                });
            })
            .into_any_element(),
        )
    }

    pub(super) fn browse_card_art(&self, id: &str) -> Option<&CoverArt> {
        let live = self.live.as_ref()?;
        let request = ArtworkRequest {
            source: live.artwork_sources.get(id)?.clone(),
            kind: ArtworkKind::Card(*live.artwork_card_sizes.get(id)?),
        };
        live.artwork_cards.get(&request, self.navigation_epoch)
    }

    fn cache_collection(&mut self, collection: Collection, full: bool, usage: CoverUse) {
        self.remember_album_artist_url(&collection);
        self.cache_collection_artwork(&collection.id, collection.artwork_url.as_deref(), usage);
        for track in &collection.tracks {
            remember_track(&mut self.live.as_mut().unwrap().tracks, track);
        }
        self.library.upsert_collection(collection, full);
    }

    fn cache_collection_artwork(&mut self, id: &str, url: Option<&str>, usage: CoverUse) {
        let active = self.stage_view == StageView::Collection && self.active_collection_id == id;
        let usage = if active { CoverUse::Hero } else { usage };
        self.enqueue_collection_artwork(id, url, usage, active);
    }

    fn enqueue_collection_artwork(
        &mut self,
        id: &str,
        url: Option<&str>,
        usage: CoverUse,
        backdrop: bool,
    ) {
        self.enqueue_cover(id, url, usage);
        if backdrop {
            // Share the hero transfer and use the cached rendition on subsequent visits.
            let side = usage.side(self.live.as_ref().unwrap().artwork_scale);
            self.enqueue_artwork(id, url, ArtworkKind::Backdrop(side));
        }
    }

    fn cache_artist(&mut self, artist: Artist, full: bool) {
        self.library.upsert_artist(artist, full);
    }

    fn cache_track(&mut self, track: Track) {
        self.enqueue_cover(&track.id, track.artwork_url.as_deref(), CoverUse::Thumbnail);
        remember_track(&mut self.live.as_mut().unwrap().tracks, &track);
    }

    pub(super) fn enqueue_cover(&mut self, id: &str, url: Option<&str>, usage: CoverUse) {
        let side = usage.side(self.live.as_ref().unwrap().artwork_scale);
        self.enqueue_artwork(id, url, ArtworkKind::Cover(side));
    }

    fn enqueue_artwork(&mut self, id: &str, url: Option<&str>, kind: ArtworkKind) {
        if let Some(url) = url {
            self.live.as_mut().unwrap().request_artwork(id, url, kind);
        }
    }

    pub(crate) fn artwork_intent(
        &mut self,
        destination: ArtworkDestination,
        id: &str,
        entered: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = &mut self.live else { return };
        let same = live
            .artwork_intent
            .as_ref()
            .is_some_and(|intent| intent.destination == destination && intent.id.as_ref() == id);
        if !entered {
            if same {
                live.artwork_intent = None;
            }
            return;
        }
        let eligible = match destination {
            ArtworkDestination::Collection => {
                (self.stage_view != StageView::Collection || self.active_collection_id != id)
                    && self.library.collection(id).is_some()
            }
            ArtworkDestination::Artist => {
                (self.stage_view != StageView::Artist || self.active_artist_id != id)
                    && (self.artist_web_url(id).is_some() || self.library.artist(id).is_some())
            }
        };
        if same || !eligible {
            return;
        }
        let id: Arc<str> = id.into();
        let expected = id.clone();
        let dwell = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAGE_INTENT_DWELL).await;
            let _ = this.update(cx, |app, cx| {
                let Some(intent) = app
                    .live
                    .as_mut()
                    .unwrap()
                    .artwork_intent
                    .as_mut()
                    .filter(|intent| Arc::ptr_eq(&intent.id, &expected))
                else {
                    return;
                };
                intent.dwell = None;
                app.prefetch_page(destination, &expected, cx);
                app.start_artwork(cx);
            });
        });
        self.live.as_mut().unwrap().artwork_intent = Some(ArtworkIntent {
            destination,
            id,
            dwell: Some(dwell),
            spent: false,
        });
    }

    fn prefetch_page(&mut self, destination: ArtworkDestination, id: &str, cx: &Context<Self>) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let item = match destination {
            ArtworkDestination::Collection if !live.collections.contains_key(id) => {
                let Some(collection) = self.library.collection(id) else {
                    return;
                };
                SearchResultId::collection(collection)
            }
            ArtworkDestination::Artist if !live.artists.contains_key(id) => {
                SearchResultId::Artist(id.to_owned())
            }
            _ => return,
        };
        let personal = matches!(item, SearchResultId::Playlist(_)) && live.is_personal_playlist(id);
        live.warm_page(cx, move |provider| provider.prefetch_page(&item, personal));
    }

    pub(crate) fn sidebar_intent(
        &mut self,
        nav: SidebarNav,
        entered: bool,
        cx: &mut Context<Self>,
    ) {
        let Some(live) = &mut self.live else { return };
        if !entered {
            live.sidebar_dwell.take_if(|(target, _)| *target == nav);
            return;
        }
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PAGE_INTENT_DWELL).await;
            let _ = this.update(cx, |app, cx| {
                if app.active_nav == nav {
                    return;
                }
                let stage = StageView::from_sidebar(nav);
                match stage {
                    StageView::Discovery(page) if !app.discovery_requested(page) => {}
                    StageView::Library(section) if !app.library_requested(section) => {}
                    _ => return,
                }
                if let Some(live) = &mut app.live {
                    live.warm_page(cx, move |provider| match stage {
                        StageView::Discovery(page) => provider.prefetch_discovery(page),
                        StageView::Library(section) => provider.prefetch_library(section),
                        _ => {}
                    });
                }
            });
        });
        live.sidebar_dwell = Some((nav, task));
    }
}

impl LiveCatalog {
    // One speculative page across both cards and sidebar. Navigation joins the
    // provider's request and remains the only path that publishes UI state.
    fn warm_page(
        &mut self,
        cx: &Context<CortlandApp>,
        request: impl FnOnce(&dyn CatalogProvider) + Send + 'static,
    ) {
        if self.page_prefetch.strong_count() != 0 {
            return;
        }
        let provider = self.provider.clone();
        let active = Arc::new(());
        self.page_prefetch = Arc::downgrade(&active);
        cx.background_executor()
            .spawn(async move {
                let _active = active;
                request(provider.as_ref());
            })
            .detach();
    }
}

impl CortlandApp {
    pub(super) fn begin_stage_artwork_draw(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            live.artwork_draw = cover_usage_stamp();
            // Let prepaint mark the new viewport before trimming the previous one.
            live.discard_viewport_artwork();
            if live.artwork_covers.bytes > COVER_ARTWORK_BUDGET {
                let app = cx.weak_entity();
                let draw = live.artwork_draw;
                window.defer(cx, move |_, cx| {
                    let _ = app.update(cx, |app, cx| {
                        if app
                            .live
                            .as_ref()
                            .is_some_and(|live| live.artwork_draw == draw)
                            && app.trim_covers(cx)
                        {
                            cx.notify();
                        }
                    });
                });
            }
        }
    }

    pub(super) fn discard_stage_artwork_demand(&mut self) {
        if let Some(live) = &mut self.live {
            live.discard_viewport_artwork();
        }
    }

    pub(crate) fn cancel_artwork_intent(&mut self) {
        if let Some(live) = &mut self.live {
            live.artwork_intent = None;
        }
    }

    fn enqueue_artwork_prefetch(&mut self, cx: &mut Context<Self>) -> bool {
        let live = self.live.as_mut().unwrap();
        let Some(intent) = live.artwork_prefetch_intent() else {
            return false;
        };
        if intent.destination == ArtworkDestination::Artist {
            let id = intent.id.clone();
            return self.enqueue_artist_prefetch(id, cx);
        }
        let id = &intent.id;
        let Some(url) = self
            .library
            .collection(id)
            .and_then(|collection| collection.artwork_url.as_deref())
        else {
            live.artwork_intent.as_mut().unwrap().spent = true;
            return false;
        };
        let side = CoverUse::Hero.side(live.artwork_scale);
        let (mut request, location) = live.artwork_request(url, ArtworkKind::Cover(side));
        if live.artwork_cached(&request) {
            // Backdrop preparation stays idle-only because it bakes multiple materials.
            if live.artwork_in_flight > 0 {
                return false;
            }
            request.kind = ArtworkKind::Backdrop(side);
        }
        let spent = live.artwork_cached(&request) || live.artwork_waiting(&request, &location);
        let id = id.clone();
        live.artwork_intent.as_mut().unwrap().spent =
            spent || matches!(request.kind, ArtworkKind::Backdrop(_));
        if spent {
            return false;
        }
        live.remember_artwork(&id, &request.source, location.into());
        live.queue_artwork(request, ArtworkDemand::Persistent)
            .is_some()
    }

    fn enqueue_artist_prefetch(&mut self, id: Arc<str>, cx: &mut Context<Self>) -> bool {
        let web_url = self.artist_web_url(&id).map(str::to_owned);
        let live = self.live.as_mut().unwrap();
        if matches!(
            live.artist_hero_loads.get(id.as_ref()),
            Some(ArtistHeroLoad::Loading)
        ) {
            return false;
        }
        let preloaded = live
            .prefetched_presentation
            .as_ref()
            .filter(|entry| entry.id == id);
        let presentation = live
            .artist_presentations
            .get(id.as_ref())
            .or_else(|| preloaded.map(|entry| &entry.page));
        let has_wide = preloaded.is_some_and(|entry| entry.hero.is_some())
            || live.artist_wide_heroes.entries.contains_key(&id)
            || live.cold_artist_heroes.entries.contains_key(&id)
            || live.compacting_artist_heroes.contains_key(&id);
        let still =
            presentation.and_then(|page| page.motion_poster.as_ref().or(page.wide_image.as_ref()));
        let wordmark = presentation.and_then(|page| page.logo_url.as_deref());
        let request = match (presentation, still) {
            (None, _) => {
                let Some(web_url) = web_url else {
                    live.artwork_intent.as_mut().unwrap().spent = true;
                    return false;
                };
                ArtistPrefetchRequest::Presentation(web_url)
            }
            (Some(page), Some(still)) if !has_wide => {
                ArtistPrefetchRequest::Wide(still.clone(), page.motion_url.clone())
            }
            _ => {
                live.artwork_intent.as_mut().unwrap().spent = true;
                let artwork = wordmark
                    .map(|url| (url, url, ArtworkKind::Wordmark))
                    .or_else(|| {
                        if still.is_some() {
                            return None;
                        }
                        let artist = self.library.artist(&id)?;
                        Some((
                            artist.portrait_id.as_str(),
                            artist.artwork_url.as_deref()?,
                            ArtworkKind::Portrait,
                        ))
                    });
                let Some((asset, url, kind)) = artwork else {
                    return false;
                };
                let asset = asset.to_owned();
                let (request, location) = live.artwork_request(url, kind);
                if live.artwork_waiting(&request, &location) {
                    return false;
                }
                live.remember_artwork(&asset, &request.source, location.into());
                return live
                    .queue_artwork(request, ArtworkDemand::Persistent)
                    .is_some();
            }
        };
        // Each step yields the same slot before another source can start.
        live.artist_prefetch = Some(id.clone());
        live.artwork_prefetch_in_flight = true;
        live.artwork_in_flight += 1;
        let stamp = live.artist_wide_heroes.stamp();
        let reserved = live
            .prefetched_presentation
            .as_ref()
            .and_then(|entry| entry.hero.as_ref())
            .map_or(0, |(hero, _)| hero.pixel_bytes());
        let remaining = ARTIST_HERO_BUDGET.saturating_sub(live.artist_wide_heroes.bytes + reserved);
        let requested = id.clone();
        self.catalog_request(
            cx,
            move |provider| match request {
                ArtistPrefetchRequest::Presentation(url) => provider
                    .artist_presentation_at(&requested, Some(&url))
                    .map(PrefetchedArtistArtwork::Presentation),
                ArtistPrefetchRequest::Wide(url, motion) => {
                    let result = match provider.artwork_shared(&url) {
                        Ok(bytes) if crate::artwork::hero_fits_budget(&bytes, remaining) => {
                            bake_artist_hero_still(&bytes, motion)
                                .map(|hero| PrefetchedArtistArtwork::Wide(Box::new(hero)))
                                .unwrap_or(PrefetchedArtistArtwork::FailedStill(url))
                        }
                        Ok(_) => PrefetchedArtistArtwork::OverBudget,
                        Err(_) => PrefetchedArtistArtwork::FailedStill(url),
                    };
                    Ok(result)
                }
            },
            move |app, result, cx| {
                let selected =
                    app.stage_view == StageView::Artist && app.active_artist_id == id.as_ref();
                let live = app.live.as_mut().unwrap();
                live.artist_prefetch = None;
                live.artwork_prefetch_in_flight = false;
                live.artwork_in_flight -= 1;
                let intent = live.artwork_intent.as_mut().filter(|intent| {
                    intent.destination == ArtworkDestination::Artist && intent.id == id
                });
                if selected || intent.is_some() {
                    match result {
                        Ok(PrefetchedArtistArtwork::Presentation(page)) => {
                            live.prefetched_presentation = Some(PrefetchedArtistPresentation {
                                id: id.clone(),
                                page,
                                hero: None,
                            });
                        }
                        Ok(PrefetchedArtistArtwork::Wide(hero)) => {
                            if !selected
                                && live.artist_wide_heroes.bytes + hero.pixel_bytes()
                                    > ARTIST_HERO_BUDGET
                            {
                                if let Some(intent) = intent {
                                    intent.spent = true;
                                }
                                app.start_artwork(cx);
                                return;
                            }
                            if let Some(entry) = live
                                .prefetched_presentation
                                .as_mut()
                                .filter(|entry| entry.id == id)
                            {
                                entry.hero = Some((hero, stamp));
                            } else {
                                let bytes = hero.pixel_bytes();
                                live.artist_hero_loads.remove(id.as_ref());
                                live.artist_wide_heroes
                                    .store(id.clone(), *hero, bytes, stamp);
                                app.trim_artist_heroes(cx);
                            }
                        }
                        Ok(PrefetchedArtistArtwork::FailedStill(url)) => {
                            live.rejected_artist_still = Some((id.clone(), url));
                            if let Some(intent) = intent {
                                intent.spent = true;
                            }
                        }
                        Ok(PrefetchedArtistArtwork::OverBudget) | Err(_) => {
                            if let Some(intent) = intent {
                                intent.spent = true;
                            }
                        }
                    }
                }
                if selected {
                    app.load_artist_hero(cx);
                }
                app.start_artwork(cx);
            },
        );
        false
    }

    pub(super) fn canonical_album_for_track(&self, track: &Track) -> Option<&Collection> {
        self.live
            .as_ref()?
            .recording_albums
            .get(self.recording_track(&track.id)?.isrc.as_deref()?)?
            .as_ref()
    }

    fn load_recording_album(&mut self, cx: &mut Context<Self>) {
        let Some(isrc) = self
            .playback
            .current_track_id
            .as_deref()
            .and_then(|id| self.recording_track(id)?.isrc.as_deref())
            .map(str::to_owned)
        else {
            return;
        };
        let live = self.live.as_mut().unwrap();
        if live.recording_albums.contains_key(&isrc) {
            return;
        }
        live.recording_albums.insert(isrc.clone(), None);
        let code = isrc.clone();
        self.catalog_request(
            cx,
            move |provider| provider.recording_album(&code),
            move |app, result, cx| {
                if let Ok(Some(album)) = result {
                    if app.cached_cover(&album.id).is_none() {
                        app.enqueue_cover(
                            &album.id,
                            album.artwork_url.as_deref(),
                            CoverUse::Thumbnail,
                        );
                    }
                    app.live
                        .as_mut()
                        .unwrap()
                        .recording_albums
                        .insert(isrc, Some(album));
                    app.load_fullscreen_artwork(cx);
                    app.start_artwork(cx);
                } else if result.is_err() {
                    app.live.as_mut().unwrap().recording_albums.remove(&isrc);
                }
            },
        );
    }

    pub(super) fn load_playing_artwork(&mut self, cx: &mut Context<Self>) {
        self.load_fullscreen_artwork(cx);
        if self.live.is_none() {
            return;
        }
        if let Some((id, url)) = self
            .current_track()
            .filter(|track| self.cached_cover(&track.id).is_none())
            .and_then(|track| Some((track.id.clone(), track.artwork_url.clone()?)))
        {
            self.enqueue_cover(&id, Some(&url), CoverUse::Thumbnail);
        }
        self.queue_playing_release_fallback();
        self.load_recording_album(cx);
        self.start_artwork(cx);
    }

    pub(super) fn load_fullscreen_artwork(&mut self, cx: &mut Context<Self>) {
        if self.fullscreen_player.is_open()
            && self.is_live()
            && let Some(album_id) = self
                .current_track()
                .and_then(|track| self.track_album_id(track))
                .map(str::to_owned)
        {
            self.load_album_presentation(&album_id, cx);
        }
        let source = self.current_track().and_then(|track| {
            let album = self
                .playing_album()
                .or_else(|| self.canonical_album_for_track(track));
            if self.is_live() {
                track
                    .artwork_url
                    .clone()
                    .or_else(|| album?.artwork_url.clone())
                    .map(FullscreenArtwork::Remote)
            } else {
                album.map(|album| FullscreenArtwork::Bundled(album.id.clone()))
            }
        });
        if self.fullscreen_player.artwork_source == source {
            return;
        }
        self.fullscreen_player.artwork_source = source.clone();
        self.fullscreen_player.artwork = None;
        let Some(source) = source else { return };
        let requested = source.clone();
        let finish = move |app: &mut Self, image: Option<crate::artwork::FullscreenCover>| {
            if app.fullscreen_player.artwork_source.as_ref() == Some(&requested) {
                if image.is_none() {
                    app.fullscreen_player.artwork_source = None;
                }
                app.fullscreen_player.artwork = image;
            }
        };
        match source {
            FullscreenArtwork::Remote(url) => self.catalog_request(
                cx,
                move |provider| {
                    let url = provider.artwork_rendition(&url, 1024);
                    let bytes = provider.artwork_shared(&url)?;
                    Ok(crate::artwork::bake_remote_fullscreen_artwork(&bytes))
                },
                move |app, result, _| finish(app, result.ok().flatten()),
            ),
            FullscreenArtwork::Bundled(id) => cx
                .spawn(async move |this, cx| {
                    let image = cx
                        .background_executor()
                        .spawn(async move { crate::artwork::load_fullscreen_artwork(&id) })
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        finish(app, image);
                        cx.notify();
                    });
                })
                .detach(),
        }
    }

    fn trim_covers(&mut self, cx: &mut Context<Self>) -> bool {
        let live = self.live.as_ref().unwrap();
        if live.artwork_covers.bytes <= COVER_ARTWORK_BUDGET {
            return false;
        }
        let stage = if self.stage_view == StageView::Collection {
            Some(self.active_collection_id.as_str())
        } else if self.stage_view.is_artist() {
            self.active_artist()
                .map(|artist| artist.portrait_id.as_str())
        } else {
            None
        };
        let playing = self.current_track().into_iter().flat_map(|track| {
            std::iter::once(track.id.as_str()).chain(self.track_album_cover_ids(track))
        });
        let protected: Vec<_> = stage
            .into_iter()
            .chain(playing)
            .filter_map(|id| live.artwork_sources.get(id).cloned())
            .collect();
        let live = self.live.as_mut().unwrap();
        let mut jobs = Vec::new();
        let draw = live.artwork_draw;
        let before = live.artwork_covers.bytes;
        live.artwork_covers.trim_where(
            |source, entry| {
                if entry.artwork.image.last_visible() > draw
                    || protected
                        .iter()
                        .any(|candidate| candidate.as_ref() == source)
                {
                    return None;
                }
                Some(
                    entry
                        .last_used
                        .get()
                        .max(entry.artwork.image.last_visible()),
                )
            },
            |source, cover| {
                cover.image.mark_evicted();
                let side = cover.image.size().width.0 as u32;
                if side > 144
                    && live.compacting_covers.len()
                        + live.compacting_artist_heroes.len()
                        + live.compacting_wordmarks.len()
                        < COVER_COMPACTION_LIMIT
                    && !live.compacting_covers.contains_key(&source)
                    && !live
                        .cold_covers
                        .get(&source)
                        .is_some_and(|cover| cover.side() == side)
                {
                    live.compacting_covers
                        .insert(source.clone(), (side, cover.clone()));
                    jobs.push((source, side, cover));
                }
            },
        );
        let trimmed = live.artwork_covers.bytes < before;
        // Run compaction only under decoded pressure, away from artwork requests and paints.
        for (source, side, cover) in jobs {
            cx.spawn(async move |this, cx| {
                let cold = cx
                    .background_executor()
                    .spawn(async move { ColdCover::encode(&cover) })
                    .await;
                let _ = this.update(cx, |app, _| {
                    let live = app.live.as_mut().unwrap();
                    live.compacting_covers.remove(&source);
                    if let Some(cold) = cold
                        && live.artwork_locations[&source].cover_side == side
                    {
                        let bytes = cold.bytes();
                        let access = live.cold_covers.stamp();
                        live.cold_covers
                            .insert(source, Arc::new(cold), bytes, access, None);
                    }
                });
            })
            .detach();
        }
        trimmed
    }

    pub(super) fn start_artwork(&mut self, cx: &mut Context<Self>) {
        let live = self.live.as_ref().unwrap();
        if live.artwork_in_flight >= ARTWORK_CONCURRENCY
            || (live.artwork.is_empty() && live.artwork_prefetch_intent().is_none())
        {
            return;
        }
        let stage_id = match self.stage_view {
            StageView::Collection => Some(self.active_collection_id.as_str()),
            stage if stage.is_artist() => self
                .active_artist()
                .map(|artist| artist.portrait_id.as_str()),
            _ => None,
        };
        let stage_source = stage_id
            .and_then(|id| live.artwork_sources.get(id))
            .cloned();
        let stage_logo_source = self.active_artist_logo_source();
        let playback_source = self
            .playback
            .current_track_id
            .as_ref()
            .and_then(|id| live.artwork_sources.get(id))
            .cloned();
        let playback_album_source = self
            .current_track()
            .and_then(|track| self.canonical_album_for_track(track))
            .and_then(|album| live.artwork_sources.get(&album.id))
            .cloned();
        let (focus_query, focus_ids) = &live.artwork_search_focus;
        let search_focused = (self.search_preview_open && &live.preview_query == focus_query)
            || (self.stage_view.is_search() && self.search_query.as_ref() == focus_query);
        let search_sources: HashSet<_> = focus_ids
            .iter()
            .filter(|_| search_focused)
            .filter_map(|id| live.artwork_sources.get(id).cloned())
            .collect();
        let song_sources: HashSet<_> = match self.stage_view {
            StageView::Artist | StageView::TopSongs => self
                .active_artist()
                .into_iter()
                .flat_map(|artist| artist.top_songs.iter())
                .take(9)
                .filter_map(|song| live.artwork_sources.get(&song.id))
                .cloned()
                .collect(),
            StageView::Collection => self
                .active_collection()
                .filter(|collection| collection.kind == CollectionKind::Playlist)
                .into_iter()
                .flat_map(|collection| collection.tracks.iter())
                .take(10)
                .filter_map(|track| live.artwork_sources.get(&track.id))
                .cloned()
                .collect(),
            _ => HashSet::new(),
        };
        loop {
            let speculative = self.enqueue_artwork_prefetch(cx);
            let live = self.live.as_mut().unwrap();
            if live.artwork_in_flight == ARTWORK_CONCURRENCY {
                return;
            }
            let is_stage = |item: &ArtworkRequest| {
                Some(&item.source) == stage_source.as_ref()
                    || Some(&item.source) == stage_logo_source.as_ref()
            };
            let priority_index = live
                .artwork
                .iter()
                .enumerate()
                .filter(|(_, item)| {
                    is_stage(item) && !matches!(item.kind, ArtworkKind::Backdrop(_))
                })
                .max_by_key(|(_, item)| match item.kind {
                    ArtworkKind::Cover(side) => side,
                    ArtworkKind::Card(size) => size.longest_side(),
                    ArtworkKind::Portrait | ArtworkKind::Wordmark => u32::MAX,
                    ArtworkKind::Backdrop(_) => 0,
                })
                .map(|(index, _)| index)
                .or_else(|| live.artwork.iter().position(is_stage))
                .or_else(|| {
                    live.artwork.iter().position(|item| {
                        Some(&item.source) == playback_source.as_ref()
                            || Some(&item.source) == playback_album_source.as_ref()
                    })
                })
                .or_else(|| {
                    live.artwork
                        .iter()
                        .position(|item| search_sources.contains(&item.source))
                })
                .or_else(|| {
                    live.artwork
                        .iter()
                        .position(|item| song_sources.contains(&item.source))
                })
                .or_else(|| {
                    live.artwork.iter().position(|item| {
                        let is_cold = match item.kind {
                            ArtworkKind::Cover(side) => {
                                live.compacting_covers
                                    .get(&item.source)
                                    .is_some_and(|(stored, _)| *stored == side)
                                    || live
                                        .cold_covers
                                        .get(&item.source)
                                        .is_some_and(|cover| cover.side() == side)
                            }
                            ArtworkKind::Wordmark => {
                                live.compacting_wordmarks.contains_key(&item.source)
                                    || live.cold_wordmarks.get(&item.source).is_some()
                            }
                            _ => false,
                        };
                        if is_cold {
                            return true;
                        }
                        let Some(loc) = live.artwork_locations.get(&item.source) else {
                            return false;
                        };
                        let resolved = match item.kind {
                            ArtworkKind::Cover(side) | ArtworkKind::Backdrop(side) => {
                                live.provider.artwork_rendition(&loc.url, side)
                            }
                            ArtworkKind::Card(size) => live
                                .provider
                                .artwork_rendition(&loc.url, size.longest_side()),
                            ArtworkKind::Portrait => live.provider.artwork_rendition(&loc.url, 640),
                            ArtworkKind::Wordmark => loc.url.to_string(),
                        };
                        live.provider.has_cached_artwork(&resolved)
                    })
                });
            // Keep room for a selected cover or search hit while the shelves fill in.
            let item = match priority_index {
                Some(index) => live.artwork.remove(index),
                None if live.artwork_in_flight < BACKGROUND_ARTWORK_CONCURRENCY => {
                    live.artwork.pop_front()
                }
                None => return,
            };
            let Some(item) = item else { return };
            let viewport_demand = live.viewport_artwork.remove(&item);
            if live.artwork_cached(&item) {
                live.artwork_pending.remove(&item);
                continue;
            }
            let request = item.clone();
            let location = live.artwork_locations[&item.source].url.clone();
            let (cold_wordmark, compacting_wordmark) = if matches!(item.kind, ArtworkKind::Wordmark)
            {
                (
                    live.cold_wordmarks.get(&item.source).cloned(),
                    live.compacting_wordmarks.get(&item.source).cloned(),
                )
            } else {
                (None, None)
            };
            let cold = match item.kind {
                ArtworkKind::Cover(side) => live
                    .cold_covers
                    .get(&item.source)
                    .filter(|cover| cover.side() == side)
                    .cloned(),
                _ => None,
            };
            let compacting = match item.kind {
                ArtworkKind::Cover(side) => live
                    .compacting_covers
                    .get(&item.source)
                    .filter(|(stored, _)| *stored == side)
                    .map(|(_, cover)| cover.clone()),
                _ => None,
            };
            if let Some(image) = compacting_wordmark {
                live.artwork_pending.remove(&item);
                let bytes = image.image.pixel_bytes();
                let access = live.artwork_wordmarks.stamp();
                live.artwork_wordmarks
                    .store(item.source, image, bytes, access);
                cx.notify();
                continue;
            }
            if let (ArtworkKind::Cover(side), Some(cover)) = (item.kind, compacting) {
                live.artwork_pending.remove(&item);
                let location = live.artwork_locations.get_mut(&item.source).unwrap();
                if side >= location.cover_side {
                    location.cover_side = side;
                    let access = if viewport_demand {
                        cover.image.mark_visible();
                        cover.image.last_visible()
                    } else {
                        cover_usage_stamp()
                    };
                    cover.image.mark_resident();
                    let bytes = cover.image.pixel_bytes();
                    live.artwork_covers.store(item.source, cover, bytes, access);
                }
                cx.notify();
                continue;
            }
            let requested_location = location.clone();
            live.artwork_in_flight += 1;
            if speculative {
                live.artwork_prefetch_in_flight = true;
            }
            let artwork_epoch = self.navigation_epoch;
            let requested_at = match item.kind {
                ArtworkKind::Cover(_) => cover_usage_stamp(),
                ArtworkKind::Backdrop(_) => live.artwork_backdrops.stamp(),
                ArtworkKind::Wordmark => live.artwork_wordmarks.stamp(),
                ArtworkKind::Portrait => live.artwork_portraits.stamp(),
                _ => 0,
            };
            self.catalog_request(
                cx,
                move |provider| {
                    if let Some(image) = cold_wordmark.and_then(|image| image.restore()) {
                        return Ok(BakedArtwork::Wordmark(image));
                    }
                    if let Some(cover) = cold.and_then(|cover| cover.restore()) {
                        return Ok(BakedArtwork::Cover(Box::new(cover)));
                    }
                    let location = match request.kind {
                        ArtworkKind::Cover(side) | ArtworkKind::Backdrop(side) => {
                            provider.artwork_rendition(&location, side)
                        }
                        ArtworkKind::Card(size) => {
                            provider.artwork_rendition(&location, size.longest_side())
                        }
                        ArtworkKind::Portrait => provider.artwork_rendition(&location, 640),
                        ArtworkKind::Wordmark => location.to_string(),
                    };
                    let bytes = provider.artwork_shared(&location)?;
                    match request.kind {
                        ArtworkKind::Cover(side) => bake_remote_cover(&bytes, side)
                            .map(|cover| BakedArtwork::Cover(Box::new(cover))),
                        ArtworkKind::Card(size) => bake_remote_card(&bytes, size)
                            .map(|card| BakedArtwork::Card(Box::new(card))),
                        ArtworkKind::Wordmark => {
                            crate::artwork::bake_remote_wordmark(&bytes).map(BakedArtwork::Wordmark)
                        }
                        ArtworkKind::Backdrop(_) => bake_remote_backdrops(&bytes)
                            .map(|backdrops| BakedArtwork::Backdrops(Box::new(backdrops))),
                        ArtworkKind::Portrait => {
                            bake_remote_portrait(&bytes).map(BakedArtwork::Portrait)
                        }
                    }
                    .ok_or(CoreError::Unavailable("Artwork"))
                },
                move |app, result, cx| {
                    let logo_source = matches!(item.kind, ArtworkKind::Wordmark)
                        .then(|| app.active_artist_logo_source())
                        .flatten();
                    let portrait_source = matches!(item.kind, ArtworkKind::Portrait)
                        .then(|| app.active_artist_portrait_source())
                        .flatten();
                    let live = app.live.as_mut().unwrap();
                    live.artwork_pending.remove(&item);
                    live.artwork_in_flight -= 1;
                    if speculative {
                        live.artwork_prefetch_in_flight = false;
                    }
                    // A hover failure does not consume the selected artist's normal attempt.
                    if result.is_err()
                        && speculative
                        && matches!(item.kind, ArtworkKind::Portrait | ArtworkKind::Wordmark)
                    {
                        if [portrait_source, logo_source].contains(&Some(item.source.clone())) {
                            live.queue_artwork(item, ArtworkDemand::Persistent);
                        }
                        app.start_artwork(cx);
                        return;
                    }
                    if result.is_err()
                        && live
                            .artwork_locations
                            .get(&item.source)
                            .map(|location| &location.url)
                            != Some(&requested_location)
                        && !live.artwork_cached(&item)
                    {
                        live.queue_artwork(item, ArtworkDemand::Persistent);
                        app.start_artwork(cx);
                        return;
                    }
                    let failed_cover =
                        result.is_err() && matches!(item.kind, ArtworkKind::Cover(_));
                    if result.is_err() {
                        live.artwork_failures.insert(
                            item.clone(),
                            (requested_location, std::time::Instant::now()),
                        );
                    } else {
                        live.artwork_failures.remove(&item);
                    }
                    match (item.kind, result) {
                        (ArtworkKind::Cover(side), Ok(BakedArtwork::Cover(cover))) => {
                            let location = live.artwork_locations.get_mut(&item.source).unwrap();
                            if side >= location.cover_side {
                                location.cover_side = side;
                                let access =
                                    if viewport_demand && artwork_epoch == app.navigation_epoch {
                                        cover.image.mark_visible();
                                        cover.image.last_visible()
                                    } else {
                                        requested_at
                                    };
                                cover.image.mark_resident();
                                let bytes = cover.image.pixel_bytes();
                                live.artwork_covers
                                    .store(item.source, *cover, bytes, access);
                            }
                            app.trim_covers(cx);
                        }
                        (_, Ok(BakedArtwork::Card(card))) => {
                            live.artwork_cards.insert(item, *card, artwork_epoch);
                            live.artwork_cards.trim(app.navigation_epoch);
                        }
                        (_, Ok(BakedArtwork::Wordmark(image))) => {
                            let bytes = image.image.pixel_bytes();
                            live.artwork_wordmarks
                                .store(item.source, image, bytes, requested_at);
                            app.trim_wordmarks(logo_source.as_deref(), cx);
                        }
                        (_, Ok(BakedArtwork::Portrait(portrait))) => {
                            let bytes = portrait.pixel_bytes();
                            live.artwork_portraits.insert(
                                item.source,
                                portrait,
                                bytes,
                                requested_at,
                                portrait_source.as_deref(),
                            );
                        }
                        (_, Ok(BakedArtwork::Backdrops(backdrops))) => {
                            let bytes = backdrop_pixel_bytes(&backdrops);
                            let active = (app.stage_view == StageView::Collection)
                                .then(|| live.artwork_sources.get(&app.active_collection_id))
                                .flatten()
                                .map(AsRef::as_ref);
                            live.artwork_backdrops.insert(
                                item.source,
                                *backdrops,
                                bytes,
                                requested_at,
                                active,
                            );
                        }
                        _ => {}
                    }
                    if failed_cover {
                        app.queue_playing_release_fallback();
                    }
                    app.start_artwork(cx);
                },
            );
        }
    }
}

fn load_artist_still(
    provider: &dyn CatalogProvider,
    presentation: &ArtistPresentation,
    rejected: Option<&str>,
) -> CoreResult<Option<ArtistHero>> {
    let mut stills = [&presentation.motion_poster, &presentation.wide_image]
        .into_iter()
        .flatten()
        .peekable();
    if stills.peek().is_none() {
        return Ok(None);
    }
    // A speculative failure leaves the alternate still and refreshed URLs eligible.
    let hero = stills
        .filter(|url| Some(url.as_str()) != rejected)
        .find_map(|url| {
            let bytes = provider.artwork_shared(url).ok()?;
            bake_artist_hero_still(&bytes, presentation.motion_url.clone())
        })
        .ok_or(CoreError::Unavailable("Artist artwork"))?;
    Ok(Some(hero))
}

fn bake_artist_hero_still(bytes: &[u8], motion_url: Option<String>) -> Option<ArtistHero> {
    let (still, backdrops) = crate::artwork::bake_remote_hero(bytes)?;
    Some(ArtistHero {
        still,
        backdrops,
        motion_url,
    })
}

fn remember_track(tracks: &mut HashMap<String, Track>, track: &Track) {
    let cached = tracks
        .entry(track.id.clone())
        .or_insert_with(|| track.clone());
    if cached.web_url.is_none() {
        cached.web_url.clone_from(&track.web_url);
    }
    if cached.isrc.is_none() {
        cached.isrc.clone_from(&track.isrc);
    }
    if cached.artist_id.is_none() {
        cached.artist_id.clone_from(&track.artist_id);
    }
    cached.merge_artist_credits(&track.artist_credits);
    if cached.album_id.is_none() {
        cached.album_id.clone_from(&track.album_id);
    }
    if cached.artwork_url.is_none() {
        cached.artwork_url.clone_from(&track.artwork_url);
    }
}

fn combine_search_results(
    catalog: CoreResult<CatalogResults>,
    mut library: CatalogResults,
    scope: cortland_core::SearchScope,
) -> CoreResult<CatalogResults> {
    if scope == cortland_core::SearchScope::AppleMusic
        && let Ok(mut catalog) = catalog
    {
        catalog.apply_library_prior(library);
        return Ok(catalog);
    }
    let ids = library
        .artists
        .iter()
        .map(|item| SearchResultId::Artist(item.id.clone()))
        .chain(library.collections.iter().map(SearchResultId::collection))
        .chain(
            library
                .tracks
                .iter()
                .map(|item| SearchResultId::Song(item.id.clone())),
        );
    library.library_matches.extend(ids);
    if let Ok(catalog) = catalog {
        // Keep the library's category order and include catalog-only matches after it.
        let saved = &library.library_matches;
        library.artists.extend(
            catalog
                .artists
                .into_iter()
                .filter(|item| !saved.contains(&SearchResultId::Artist(item.id.clone()))),
        );
        library.collections.extend(
            catalog
                .collections
                .into_iter()
                .filter(|item| !saved.contains(&SearchResultId::collection(item))),
        );
        library.tracks.extend(
            catalog
                .tracks
                .into_iter()
                .filter(|item| !saved.contains(&SearchResultId::Song(item.id.clone()))),
        );
        // An enriched library preview may already be part of the catalog snapshot.
        library.next.extend(
            catalog
                .next
                .into_iter()
                .filter(|cursor| cursor.source != cortland_core::model::SearchSource::Library),
        );
        library.top_results = catalog.top_results;
    }
    Ok(library)
}

#[cfg(test)]
mod artwork_tests {
    use super::{
        ArtistHero, ArtworkDemand, ArtworkIntent, ArtworkKind, BACKDROP_ARTWORK_BUDGET,
        BACKGROUND_ARTWORK_CONCURRENCY, CARD_ARTWORK_BUDGET, CoverUse, LiveCatalog,
        ResidentArtwork, WORDMARK_ARTWORK_BUDGET,
    };
    use crate::{
        artwork::{
            CardArtworkSize, bake_remote_backdrops, bake_remote_hero, bake_remote_wordmark,
            load_cover_image,
        },
        theme::SEARCH_PALETTE,
    };
    use cortland_core::SampleCatalogProvider;
    use std::sync::Arc;

    #[test]
    fn wordmark_residency_pins_the_active_source_and_requeues_an_evicted_alias() {
        let bake = || bake_remote_wordmark(include_bytes!("../assets/artwork/angel.jpg")).unwrap();
        let artwork = bake();
        let bytes = artwork.image.pixel_bytes();
        assert_eq!(bytes, 752 * 752 * 4);
        assert_eq!(artwork.bleed, 46);
        let capacity = WORDMARK_ARTWORK_BUDGET / bytes;
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let kind = ArtworkKind::Wordmark;
        let active_url = "https://example.test/active";
        let active = live.request_artwork(active_url, active_url, kind).unwrap();
        assert!(live.artwork.pop_front() == Some(active.clone()));
        let active_stamp = live.artwork_wordmarks.stamp();
        let late_url = "https://example.test/late";
        let late = live.request_artwork(late_url, late_url, kind).unwrap();
        assert!(live.artwork.pop_front() == Some(late.clone()));
        let late_stamp = live.artwork_wordmarks.stamp();
        assert!(live.artwork_pending.remove(&active));
        live.artwork_wordmarks.insert(
            active.source.clone(),
            artwork,
            bytes,
            active_stamp,
            Some(&active.source),
        );

        for index in 0..capacity - 1 {
            let url = format!("https://example.test/logos/{index}");
            let (request, _) = live.artwork_request(&url, kind);
            let stamp = live.artwork_wordmarks.stamp();
            live.artwork_wordmarks.insert(
                request.source,
                bake(),
                bytes,
                stamp,
                Some(&active.source),
            );
        }
        assert!(live.artwork_pending.remove(&late));
        live.artwork_wordmarks.insert(
            late.source.clone(),
            bake(),
            bytes,
            late_stamp,
            Some(&active.source),
        );
        assert!(!live.artwork_cached(&late));
        assert!(live.artwork_cached(&active));
        assert_eq!(live.artwork_sources.get(late_url), Some(&late.source));
        let revisit = live.request_artwork(late_url, late_url, kind).unwrap();
        assert!(revisit == late);
        assert!(live.request_artwork("alias", late_url, kind).is_none());

        assert!(live.artwork.pop_front() == Some(revisit.clone()));
        assert!(live.artwork_pending.remove(&revisit));
        let revisit_stamp = live.artwork_wordmarks.stamp();
        live.artwork_wordmarks.insert(
            revisit.source.clone(),
            bake(),
            bytes,
            revisit_stamp,
            Some(&revisit.source),
        );
        assert!(live.artwork_cached(&revisit));
        assert!(!live.artwork_cached(&active));
        assert_eq!(live.artwork_sources.get("alias"), Some(&revisit.source));
        assert_eq!(live.artwork_wordmarks.bytes, capacity * bytes);
    }

    #[test]
    fn wide_hero_residency_accounts_for_the_poster_and_releases_oversized_art_after_navigation() {
        const ONE_MIB: usize = 1024 * 1024;
        let (still, backdrops) =
            bake_remote_hero(include_bytes!("../assets/artwork/angel.jpg")).unwrap();
        let hero = ArtistHero {
            still,
            backdrops,
            motion_url: None,
        };
        let bytes = hero.pixel_bytes();
        assert_eq!(bytes, 600 * 600 * 4 + 2 * 96 * 60 * 3 * 4);

        let mut cache = ResidentArtwork::<_, ONE_MIB>::default();
        let stamp = cache.stamp();
        cache.insert("artist".into(), hero, bytes, stamp, Some("artist"));
        assert_eq!(cache.bytes, bytes);
        assert!(cache.get("artist").is_some());
        cache.trim(None);
        assert_eq!(cache.bytes, 0);
        assert!(cache.get("artist").is_none());
    }

    #[test]
    fn collection_backdrop_budget_keeps_active_fields_and_reloads_cold_revisits() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let bytes = include_bytes!("../assets/artwork/angel.jpg");
        let sample = bake_remote_backdrops(bytes).unwrap();
        let pair_bytes: usize = sample
            .iter()
            .map(|asset| size_of_val(asset.rgb.as_slice()))
            .sum();
        let capacity = BACKDROP_ARTWORK_BUDGET / pair_bytes;
        let kind = ArtworkKind::Backdrop(480);
        let active_url = "https://example.test/active.jpg";
        let active = live.request_artwork("active", active_url, kind).unwrap();
        let active_source = Some(active.source.as_ref());
        let active_stamp = live.artwork_backdrops.stamp();
        let outgoing = sample[0].clone();
        live.artwork_backdrops.insert(
            active.source.clone(),
            sample.clone(),
            pair_bytes,
            active_stamp,
            active_source,
        );
        live.artwork.clear();
        live.artwork_pending.clear();
        let late_stamp = live.artwork_backdrops.stamp();
        let independent_pair = || {
            sample.clone().map(|mut asset| {
                asset.rgb = Arc::new((*asset.rgb).clone());
                asset
            })
        };

        for index in 0..capacity + 8 {
            let url = format!("https://example.test/{index}.jpg");
            let (request, _) = live.artwork_request(&url, kind);
            let stamp = live.artwork_backdrops.stamp();
            live.artwork_backdrops.insert(
                request.source,
                independent_pair(),
                pair_bytes,
                stamp,
                active_source,
            );
        }
        let late = "https://example.test/late.jpg";
        let (late_request, _) = live.artwork_request(late, kind);
        live.artwork_backdrops.insert(
            late_request.source.clone(),
            independent_pair(),
            pair_bytes,
            late_stamp,
            active_source,
        );
        assert!(
            !live
                .artwork_backdrops
                .entries
                .contains_key(&late_request.source)
        );
        assert!(live.artwork_backdrops.entries.contains_key(&active.source));
        assert_eq!(live.artwork_backdrops.bytes, capacity * pair_bytes);

        let revisit_url = "https://example.test/0.jpg";
        let revisit = live.request_artwork("revisit", revisit_url, kind).unwrap();
        let revisit_stamp = live.artwork_backdrops.stamp();
        live.artwork_pending.remove(&revisit);
        let baked = bake_remote_backdrops(bytes).unwrap();
        live.artwork_backdrops.insert(
            revisit.source.clone(),
            baked,
            pair_bytes,
            revisit_stamp,
            Some(revisit.source.as_ref()),
        );
        let current = &live.artwork_backdrops.get(&revisit.source).unwrap()[0];
        assert!(!live.artwork_backdrops.entries.contains_key(&active.source));
        assert_eq!(outgoing.id, current.id);
        assert_eq!(outgoing.rgb, current.rgb);
        assert_eq!(live.artwork_backdrops.bytes, capacity * pair_bytes);
        assert!(live.request_artwork("revisit", revisit_url, kind).is_none());
    }

    #[test]
    fn discovery_card_budget_protects_active_art_and_requeues_evicted_cards() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let template = load_cover_image("angel", SEARCH_PALETTE);
        let kind = ArtworkKind::Card(CardArtworkSize::Natural(640));
        let bytes_per_card = template.image.pixel_bytes();
        let warm_capacity = CARD_ARTWORK_BUDGET / bytes_per_card;
        let urls: Vec<_> = (0..warm_capacity + 8)
            .map(|index| format!("https://example.test/{index}.jpg"))
            .collect();

        for (index, url) in urls.iter().enumerate() {
            let (request, _) = live.artwork_request(url, kind);
            live.artwork_cards.insert(request, template.clone(), 1);
            assert_eq!(live.artwork_cards.cards.len(), index + 1);
        }
        live.artwork_cards.trim(1);
        assert_eq!(live.artwork_cards.bytes, urls.len() * bytes_per_card);

        let (recent, _) = live.artwork_request(&urls[0], kind);
        assert!(live.artwork_cards.get(&recent, 1).is_some());
        live.artwork_cards.trim(2);
        assert_eq!(live.artwork_cards.bytes, warm_capacity * bytes_per_card);
        assert!(live.request_artwork("recent", &urls[0], kind).is_none());

        let missing = live.request_artwork("revisit", &urls[1], kind).unwrap();
        assert!(live.artwork.pop_front() == Some(missing.clone()));
        assert!(live.artwork_pending.remove(&missing));
        live.artwork_cards.insert(missing.clone(), template, 2);
        live.artwork_cards.trim(2);
        assert!(live.artwork_cards.get(&missing, 2).is_some());
        assert_eq!(live.artwork_cards.bytes, warm_capacity * bytes_per_card);
    }

    #[test]
    fn artwork_prefetch_uses_spare_background_capacity_after_demand_and_survives_retargeting() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let ready_intent = |id: &str| ArtworkIntent {
            destination: super::ArtworkDestination::Collection,
            id: id.into(),
            dwell: None,
            spent: false,
        };
        live.artwork_intent = Some(ready_intent("first"));
        live.artwork_in_flight = BACKGROUND_ARTWORK_CONCURRENCY - 1;
        assert!(live.artwork_prefetch_intent().is_some());

        let (visible, _) =
            live.artwork_request("https://example.test/visible", ArtworkKind::Cover(192));
        assert!(
            live.queue_artwork(visible, ArtworkDemand::Viewport)
                .is_some()
        );
        assert!(live.artwork_prefetch_intent().is_none());
        live.discard_viewport_artwork();
        assert!(live.artwork_prefetch_intent().is_some());

        live.artwork_in_flight = BACKGROUND_ARTWORK_CONCURRENCY;
        assert!(live.artwork_prefetch_intent().is_none());

        live.artwork_in_flight = 1;
        live.artwork_prefetch_in_flight = true;
        live.artwork_intent = Some(ready_intent("second"));
        assert!(live.artwork_prefetch_intent().is_none());
        live.artwork_prefetch_in_flight = false;
        assert_eq!(
            live.artwork_prefetch_intent().unwrap().id.as_ref(),
            "second"
        );
    }

    #[test]
    fn changing_stage_discards_only_unstarted_viewport_artwork() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let kind = ArtworkKind::Cover(192);
        let (in_flight, _) = live.artwork_request("https://example.test/in-flight", kind);
        let (stale, _) = live.artwork_request("https://example.test/stale", kind);
        let shared_url = "https://example.test/shared";
        let (shared, _) = live.artwork_request(shared_url, kind);

        assert!(
            live.queue_artwork(in_flight.clone(), ArtworkDemand::Viewport)
                .is_some()
        );
        assert!(live.artwork.pop_front() == Some(in_flight.clone()));
        live.viewport_artwork.remove(&in_flight);
        assert!(
            live.queue_artwork(stale.clone(), ArtworkDemand::Viewport)
                .is_some()
        );
        assert!(
            live.queue_artwork(stale.clone(), ArtworkDemand::Viewport)
                .is_none()
        );
        assert!(
            live.queue_artwork(shared.clone(), ArtworkDemand::Viewport)
                .is_some()
        );
        assert!(
            live.queue_artwork(shared.clone(), ArtworkDemand::Persistent)
                .is_none()
        );

        live.discard_viewport_artwork();

        assert!(live.artwork.iter().eq([&shared]));
        assert!(live.artwork_pending.contains(&in_flight));
        assert!(live.artwork_pending.contains(&shared));
        assert!(!live.artwork_pending.contains(&stale));
        assert!(live.queue_artwork(stale, ArtworkDemand::Viewport).is_some());
    }

    #[test]
    fn track_aliases_share_downloads_and_reuse_a_sharper_cover() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let url = "https://example.test/shared.jpg";
        for id in ["track-a", "track-b", "album"] {
            live.request_artwork(id, url, ArtworkKind::Cover(96));
        }
        assert_eq!(live.artwork.len(), 1);
        assert_eq!(live.artwork_pending.len(), 1);
        let request = live.artwork.pop_front().unwrap();
        live.artwork_pending.remove(&request);
        let cover = load_cover_image("angel", SEARCH_PALETTE);
        live.artwork_locations
            .get_mut(&request.source)
            .unwrap()
            .cover_side = 480;
        let bytes = cover.image.pixel_bytes();
        live.artwork_covers
            .store(request.source.clone(), cover, bytes, 0);
        live.request_artwork("track-c", url, ArtworkKind::Cover(96));
        assert!(live.artwork.is_empty());
        assert!(live.cover("album").unwrap().image == live.cover("track-c").unwrap().image);

        live.artwork_covers = ResidentArtwork::default();
        assert!(live.cover("album").is_none());
        let reload = live
            .request_artwork("track-c", url, ArtworkKind::Cover(96))
            .unwrap();
        assert_eq!(reload.source, request.source);
        assert!(matches!(reload.kind, ArtworkKind::Cover(480)));
        assert!(
            live.request_artwork("album", url, ArtworkKind::Cover(96))
                .is_none()
        );
        assert_eq!(CoverUse::Thumbnail.side(1.), 48);
        assert_eq!(CoverUse::Thumbnail.side(2.), 96);
    }
}

#[cfg(test)]
mod search_tests {
    use super::{LiveCatalog, MAX_SEARCH_QUERIES};
    use cortland_core::SampleCatalogProvider;
    use std::sync::Arc;

    #[test]
    fn library_first_search_can_enrich_before_or_after_the_catalog() {
        use cortland_core::{CatalogResults, SearchScope, sample_library};
        let mut track = sample_library().collections()[0].tracks[0].clone();
        let mut state = super::SearchLoad {
            paging: Default::default(),
            dispatch: Default::default(),
            pending: 2,
            last_used: 0,
            catalog_failed: false,
            catalog: None,
            library: None,
        };
        for (i, name) in ["first", "linked", "final"].into_iter().enumerate() {
            track.title = name.into();
            let rows = CatalogResults {
                tracks: vec![track.clone()],
                ..Default::default()
            };
            if i == 2 {
                state.library = None;
            }
            assert!(state.merge_library(rows, "track", SearchScope::Library));
            let shown = &state
                .catalog
                .as_ref()
                .unwrap()
                .as_ref()
                .unwrap()
                .results
                .tracks;
            assert_eq!(shown.len(), 1);
            assert_eq!(shown[0].title, name);
        }
    }

    #[test]
    fn library_search_keeps_personal_results_and_deduplicates_catalog_matches() {
        use cortland_core::{CatalogResults, SearchResultId, SearchScope, sample_library};
        let sample = sample_library();
        let saved = sample.collections()[0].tracks[0].clone();
        let mut extra = saved.clone();
        extra.id = "catalog-only".into();
        let mut personal = saved.clone();
        personal.id = "personal-only".into();
        let catalog = CatalogResults {
            tracks: vec![extra, saved.clone()],
            ..Default::default()
        };
        let library = CatalogResults {
            tracks: vec![personal, saved.clone()],
            ..Default::default()
        };
        let results =
            super::combine_search_results(Ok(catalog), library, SearchScope::Library).unwrap();
        assert_eq!(
            results
                .tracks
                .iter()
                .map(|item| item.id.as_str())
                .collect::<Vec<_>>(),
            ["personal-only", &saved.id, "catalog-only"]
        );
        assert!(
            results
                .library_matches
                .contains(&SearchResultId::Song(saved.id))
        );
    }

    #[test]
    fn search_reuse_preserves_the_submitted_query_and_discards_evicted_completions() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let submitted = live.begin_search("submitted", "").unwrap();
        let evicted = live.begin_search("evicted", "submitted").unwrap();
        let hot = live.begin_search("hot", "submitted").unwrap();
        for index in 0..MAX_SEARCH_QUERIES {
            assert!(live.begin_search("hot", "submitted").is_none());
            live.begin_search(&index.to_string(), "submitted");
        }

        assert_eq!(live.searches.len(), MAX_SEARCH_QUERIES);
        assert!(live.current_search("submitted", &submitted).is_some());
        assert!(live.current_search("hot", &hot).is_some());
        let replacement = live.begin_search("evicted", "submitted").unwrap();
        assert!(live.current_search("evicted", &evicted).is_none());
        assert!(live.current_search("evicted", &replacement).is_some());
    }

    #[test]
    fn a_failed_search_can_be_retried_without_reusing_in_flight_results() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        let first = live.begin_search("query", "").unwrap();
        assert!(live.begin_search("query", "").is_none());
        live.current_search("query", &first).unwrap().catalog_failed = true;

        let retry = live.begin_search("query", "").unwrap();
        assert!(live.current_search("query", &first).is_none());
        assert!(!live.current_search("query", &retry).unwrap().catalog_failed);
    }
    #[test]
    fn changed_preview_cancels_pending_work_and_keeps_completed_and_submitted_searches() {
        let mut live = LiveCatalog::new(Arc::new(SampleCatalogProvider::default()));
        live.update_search_preview("obsolete", "");
        let obsolete = live.begin_search("obsolete", "").unwrap();
        assert!(obsolete.active());
        live.current_search("obsolete", &obsolete).unwrap().pending = 1;

        live.update_search_preview("completed", "");
        assert!(!obsolete.active());
        assert!(live.current_search("obsolete", &obsolete).is_none());
        let completed = live.begin_search("completed", "").unwrap();
        live.current_search("completed", &completed)
            .unwrap()
            .pending = 0;

        live.update_search_preview("submitted", "");
        assert!(live.begin_search("completed", "").is_none());
        let submitted = live.begin_search("submitted", "submitted").unwrap();
        live.update_search_preview("next", "submitted");
        assert!(submitted.active());
        assert!(live.current_search("submitted", &submitted).is_some());
    }
}
