#[path = "app_menu.rs"]
mod app_menu;
pub use app_menu::{AccountAction, install_app_menu};
#[path = "autoplay.rs"]
mod autoplay;
#[path = "browse_page.rs"]
mod browse_page;
#[path = "discovery.rs"]
mod discovery;
#[path = "fullscreen_player.rs"]
mod fullscreen_player;
#[path = "item_actions.rs"]
mod item_actions;
#[path = "item_library.rs"]
mod item_library;
#[path = "library_pages.rs"]
mod library_pages;
#[path = "live_catalog.rs"]
mod live_catalog;
#[path = "mini_player.rs"]
mod mini_player;
#[path = "music_video.rs"]
mod music_video;
pub use music_video::{MusicVideoHost, MusicVideoPlayback, MusicVideoSource};
#[path = "player.rs"]
mod player;
pub use player::PlaybackCheckpoint;
#[path = "playlist_editor.rs"]
mod playlist_editor;
#[path = "playlist_footer.rs"]
mod playlist_footer;
#[path = "playlist_pages.rs"]
mod playlist_pages;
#[path = "queue.rs"]
mod queue;
#[path = "settings.rs"]
mod settings;
#[path = "song_action_bar.rs"]
mod song_action_bar;
#[path = "song_drag.rs"]
pub(crate) mod song_drag;
#[path = "song_edits.rs"]
mod song_edits;
#[path = "song_selection.rs"]
pub(crate) mod song_selection;
#[path = "song_source.rs"]
mod song_source;
use song_drag::{SongDropTarget, drop_highlight, song_drop_zone};
pub(crate) use song_selection::{SongRow, SongScope};
use song_source::QueueSource;
pub(crate) use song_source::{SongList, SongOrigin};
#[path = "station.rs"]
mod station;

use crate::{
    artwork::{
        BackdropAsset, CoverArt, CoverImage, PaletteBackdropKey, generate_ambient_backdrop,
        load_artist_portrait_hero, load_cover_image, load_cover_with_artist_portrait,
        load_cover_with_backdrop,
    },
    components::{
        item_menu::{ItemMenu, render_item_menu},
        lyrics_panel::{CompanionTab, companion_expansion, render_companion_with_bounds},
        now_playing_dock::{ScrubSample, render_now_playing_dock_with_bounds},
        scroll_edge_blur::CanvasGradient,
        sidebar::{SidebarNav, render_sidebar},
        toolbar::render_toolbar,
        tooltip::Tooltips,
    },
    theme::{AppearanceMode, CortlandTheme, SEARCH_PALETTE, ViewportMetrics, ui_font},
    views::{
        artist::{
            hero::ArtistScene, render_artist_bio_sheet, render_artist_section, render_artist_stage,
        },
        collection::{render_collection_stage, render_editorial_sheet},
        search::{SearchSection, render_search_preview, render_search_results},
    },
};
use autoplay::Autoplay;
use cortland_core::{
    AppSettings, Artist, ArtistTopSong, ArtworkPalette, CatalogCache, CatalogProvider, Collection,
    CollectionKind, CompanionDefaultTab, CoreResult, DiscoveryPage, LibrarySection, LyricLine,
    PlaybackCollection, PlaybackEngine, PlaybackSession, PlaybackState, QueuePlacement,
    QueuedTrack, RepeatMode, SearchResultId, SidebarDefaultState, ThemePreference, Track,
    TrackClickBehavior, TrackPlayback, sample_library,
};
use gpui_kit::{
    base::{
        Spring,
        input::{InputAccessibility, InputEvent, InputState},
        slider::{SliderEvent, SliderState, SliderValue},
        spring,
    },
    prelude::FluentBuilder as _,
    *,
};
use live_catalog::LiveCatalog;
use player::{LivePlayer, PlayerCommand};
use queue::{HistoryEntry, QueuePlayback, merge_manual_picks, shuffle_upcoming};
pub(crate) use queue::{QueueAvailability, QueueSection};
use rand::seq::SliceRandom as _;
use serde::{Deserialize, Serialize};
use settings::{SaveSettings, SettingsState, SettingsWriter};
use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    collections::{HashMap, HashSet, hash_map::Entry},
    rc::Rc,
    sync::{Arc, Mutex, OnceLock},
    time::Duration,
};

const LIVE_PLAYBACK_TICK_MS: u64 = 100;
const DEMO_PLAYBACK_TICK: Duration = Duration::from_millis(250);

/// Views that follow the playhead read this instead of redrawing the player.
pub struct PlaybackProgress;

fn only_position_changed(before: &PlaybackState, after: &PlaybackState) -> bool {
    *before
        == PlaybackState {
            position: before.position,
            ..after.clone()
        }
}

const BACKDROP_SPRING: Spring = Spring::new(Duration::from_millis(520)).with_damping(0.96);
/// The toolbar floats over the top of each page.
const STAGE_SCROLL_TOP: Pixels = px(48.);
const SEARCH_BACKDROP_ID: &str = "stage:search";
const NEUTRAL_BACKDROP_ID: &str = "stage:neutral";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum StageView {
    Collection,
    Artist,
    TopSongs,
    UpcomingConcerts,
    Albums,
    SinglesAndEps,
    SimilarArtists,
    FeaturedPlaylists,
    TopMusicVideos,
    FeaturedMusicVideos,
    FeaturedAlbums,
    LiveAlbums,
    CompilationAlbums,
    AppearsOn,
    Search,
    SearchSection(SearchSection),
    Discovery(DiscoveryPage),
    Library(LibrarySection),
    AllPlaylists,
    FavoriteSongs,
    PlaylistFolder,
}

impl StageView {
    fn from_sidebar(nav: SidebarNav) -> Self {
        match nav {
            SidebarNav::Home => Self::Discovery(DiscoveryPage::Home),
            SidebarNav::New => Self::Discovery(DiscoveryPage::New),
            SidebarNav::Radio => Self::Discovery(DiscoveryPage::Radio),
            SidebarNav::MadeForYou => Self::Discovery(DiscoveryPage::MadeForYou),
            SidebarNav::RecentlyAdded => Self::Library(LibrarySection::RecentlyAdded),
            SidebarNav::Artists => Self::Library(LibrarySection::Artists),
            SidebarNav::Albums => Self::Library(LibrarySection::Albums),
            SidebarNav::Songs => Self::Library(LibrarySection::Songs),
            SidebarNav::AllPlaylists => Self::AllPlaylists,
            SidebarNav::FavoriteSongs => Self::FavoriteSongs,
            SidebarNav::Collection => Self::Collection,
        }
    }

    fn is_artist(self) -> bool {
        matches!(
            self,
            Self::Artist
                | Self::TopSongs
                | Self::UpcomingConcerts
                | Self::Albums
                | Self::SinglesAndEps
                | Self::SimilarArtists
                | Self::FeaturedPlaylists
                | Self::TopMusicVideos
                | Self::FeaturedMusicVideos
                | Self::FeaturedAlbums
                | Self::LiveAlbums
                | Self::CompilationAlbums
                | Self::AppearsOn
        )
    }

    fn is_search(self) -> bool {
        matches!(self, Self::Search | Self::SearchSection(_))
    }
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Destination {
    stage: StageView,
    collection_id: String,
    artist_id: String,
    #[serde(default)]
    playlist_folder_id: String,
    nav: SidebarNav,
}

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SavedPage {
    destination: Destination,
    search_query: Option<String>,
    #[serde(default)]
    recent_searches: Vec<String>,
    collection: Option<PlaybackCollection>,
}

impl SavedPage {
    /// Whether searches were removed since `previous`, rather than replaced.
    pub fn forgets_searches(&self, previous: &Self) -> bool {
        self.recent_searches.len() < previous.recent_searches.len()
    }

    pub fn sanitize_links(&mut self) -> bool {
        let count = self.recent_searches.len();
        self.recent_searches.retain(|query| !query.contains("://"));
        let mut changed = self.recent_searches.len() != count;
        if self
            .search_query
            .as_ref()
            .is_some_and(|query| query.contains("://"))
        {
            changed |= cortland_core::MusicLink::sanitize_saved_url(&mut self.search_query);
            if self.search_query.is_none() && self.destination.stage.is_search() {
                self.destination.nav = SidebarNav::Home;
                self.destination.stage = StageView::from_sidebar(SidebarNav::Home);
            }
        }
        changed
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum PlaylistQueueProgress {
    Loading,
    Waiting,
}

struct NavigationEntry {
    destination: Destination,
    scroll: ScrollHandle,
    search_query: Option<SharedString>,
}

#[derive(Clone)]
pub(crate) struct TrackJump {
    pub id: String,
    pub isrc: Option<String>,
    pub source_index: Option<usize>,
}

impl TrackJump {
    pub(crate) fn index_in(&self, tracks: &[Track]) -> Option<usize> {
        self.source_index
            .filter(|&index| tracks.get(index).is_some_and(|track| track.id == self.id))
            .or_else(|| tracks.iter().position(|track| track.id == self.id))
            .or_else(|| {
                let isrc = self.isrc.as_deref().filter(|isrc| !isrc.is_empty())?;
                tracks
                    .iter()
                    .position(|track| track.isrc.as_deref() == Some(isrc))
            })
    }
}

pub struct CortlandApp {
    library: CatalogCache,
    live: Option<LiveCatalog>,
    discovery: discovery::DiscoveryState,
    library_pages: library_pages::LibraryPages,
    playlist_pages: playlist_pages::PlaylistPages,
    playlist_footers: HashMap<String, playlist_footer::PlaylistFooter>,
    playlist_writes: HashSet<String>,
    song_selection: song_selection::SongSelection,
    song_edits: song_edits::SongEdits,
    song_drag: song_drag::SongDragState,
    playlist_editor: playlist_editor::PlaylistEditorState,
    item_library: item_library::ItemLibrary,
    live_player: Option<LivePlayer>,
    stations: station::StationPlayback,
    music_video_host: Option<Box<dyn MusicVideoHost>>,
    music_video_playback: Option<(String, Entity<MusicVideoPlayback>)>,
    playback_error: Option<player::PlaybackNotice>,
    preferences: SettingsState,
    account_name: Option<String>,
    account_avatar: Option<crate::artwork::ArtworkWithBleed>,
    fallback_cover: CoverArt,
    cover_cache: HashMap<String, CoverArt>,
    artist_portrait_cache: HashMap<String, CoverImage>,
    backdrop_cache: HashMap<PaletteBackdropKey, BackdropAsset>,
    ambient_gradient: Option<AmbientGradient>,
    stage_view: StageView,
    active_collection_id: String,
    active_artist_id: String,
    active_playlist_folder_id: String,
    active_nav: SidebarNav,
    back_history: Vec<NavigationEntry>,
    forward_history: Vec<NavigationEntry>,
    navigation_epoch: u64,
    stage_scroll: ScrollHandle,
    pub(crate) track_jump: RefCell<Option<TrackJump>>,
    pins_expanded: bool,
    sidebar_expanded: bool,
    sidebar_expansion: f32,
    tooltips: Rc<Tooltips>,
    mini_player: Option<mini_player::MiniPlayerHandle>,
    companion_open: bool,
    companion_expansion: f32,
    companion_tab: CompanionTab,
    fullscreen_player: fullscreen_player::FullscreenPlayer,
    notes_expanded: bool,
    artist_bio_open: bool,
    search_input: Option<Entity<InputState>>,
    search_query: SharedString,
    recent_searches: Vec<String>,
    search_preview_open: bool,
    saved_collections: HashSet<String>,
    favorite_tracks: HashSet<String>,
    favorite_artists: HashSet<String>,
    favorite_collections: HashSet<SearchResultId>,
    added_items: HashSet<SearchResultId>,
    suggested_less: HashSet<SearchResultId>,
    queued_track_details: HashMap<String, Track>,
    pub(crate) item_menu: ItemMenu,
    account_handler: Option<app_menu::AccountHandler>,
    share_handler: Option<item_actions::ShareHandler>,
    ad_hoc_playing_track: Option<Track>,
    playback: PlaybackState,
    playback_sampled_at: std::time::Instant,
    playback_progress: Entity<PlaybackProgress>,
    playback_position_epoch: u64,
    playback_occurrence: u64,
    window_visible: bool,
    transport_slide_steps: [u32; 2],
    scrub_epoch: Rc<Cell<u64>>,
    scrub_active: bool,
    seek_task: Option<Task<()>>,
    playback_order: Arc<Vec<QueuedTrack>>,
    queue_source: Option<QueueSource>,
    playlist_queue_progress: Option<PlaylistQueueProgress>,
    playing_collection: Option<(PlaybackCollection, usize)>,
    queue_cursor: Option<usize>,
    queue_generation: u64,
    skip_momentum: player::SkipMomentum,
    autoplay: Autoplay,
    queue_pins: HashSet<usize>,
    playlist_queue_loaded: usize,
    queue_stopped: bool,
    playback_history: Arc<Vec<HistoryEntry>>,
    history_cursor: Option<usize>,
    history_pending: bool,
    last_nonzero_volume: u8,
    scrub_slider: Entity<SliderState>,
    volume_slider: Entity<SliderState>,
    theme: CortlandTheme,
    system_appearance: AppearanceMode,
    focus_handle: FocusHandle,
}

fn remember_search(recent: &mut Vec<String>, query: &str) {
    let query = query.trim();
    if query.is_empty() || query.len() > 256 || query.contains("://") {
        return;
    }
    let key = query.to_lowercase();
    recent.retain(|previous| previous.to_lowercase() != key);
    recent.insert(0, query.to_owned());
    recent.truncate(8);
}

fn queue_rows<'a>(
    scope: TrackPlayback,
    tracks: impl IntoIterator<Item = &'a Track>,
    loaded: usize,
) -> impl Iterator<Item = QueuedTrack> {
    tracks
        .into_iter()
        .enumerate()
        .skip(loaded)
        .filter(move |(_, track)| scope.allows(track))
        .map(|(source_index, track)| QueuedTrack {
            id: track.id.clone(),
            source_index,
            placement: None,
        })
}

fn collect_queue<'a>(
    scope: TrackPlayback,
    tracks: impl IntoIterator<Item = &'a Track>,
) -> Vec<QueuedTrack> {
    queue_rows(scope, tracks, 0).collect()
}

#[cfg(test)]
fn append_playlist_tracks(queue: &mut Vec<QueuedTrack>, tracks: &[Track]) -> bool {
    let loaded = queue
        .iter()
        .filter(|entry| entry.placement.is_none())
        .count();
    append_playlist_page(TrackPlayback::Standard, queue, tracks, loaded, 0)
}

fn append_playlist_page(
    scope: TrackPlayback,
    queue: &mut Vec<QueuedTrack>,
    tracks: &[Track],
    loaded: usize,
    upcoming_start: usize,
) -> bool {
    // Removed occurrences leave holes in the loaded prefix.
    if tracks.len() < loaded
        || queue
            .iter()
            .filter(|entry| entry.placement.is_none())
            .any(|entry| entry.source_index >= loaded || tracks[entry.source_index].id != entry.id)
    {
        return false;
    }
    let insert_at = queue::collection_tail_start(queue).max(upcoming_start);
    queue.splice(insert_at..insert_at, queue_rows(scope, tracks, loaded));
    true
}

fn reorder_playback(
    queue: &mut [QueuedTrack],
    shuffle: bool,
    current: Option<usize>,
) -> Option<usize> {
    if queue.iter().any(|entry| entry.placement.is_some()) {
        let mut source: Vec<_> = queue
            .iter()
            .filter(|entry| entry.placement.is_none())
            .cloned()
            .collect();
        reorder_playback(&mut source, shuffle, current);
        for (slot, entry) in queue
            .iter_mut()
            .filter(|entry| entry.placement.is_none())
            .zip(source)
        {
            *slot = entry;
        }
        return current
            .and_then(|current| queue.iter().position(|entry| entry.source_index == current));
    }
    if shuffle {
        queue.shuffle(&mut rand::rng());
        let current = current?;
        let index = queue
            .iter()
            .position(|track| track.source_index == current)?;
        queue.swap(0, index);
        Some(0)
    } else {
        queue.sort_unstable_by_key(|track| track.source_index);
        current.and_then(|current| queue.iter().position(|track| track.source_index == current))
    }
}

impl CortlandApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        Self::build(None, None, AppSettings::default(), None, cx)
    }

    pub fn with_demo_settings(
        settings: AppSettings,
        save: impl Fn(AppSettings) -> CoreResult<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let save = Arc::new(Mutex::new(Box::new(save) as SaveSettings));
        Self::build(None, None, settings, Some(save), cx)
    }

    pub fn with_catalog(
        catalog: Arc<dyn CatalogProvider>,
        engine: Option<Box<dyn PlaybackEngine>>,
        settings: AppSettings,
        save: impl Fn(AppSettings) -> CoreResult<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let save = Arc::new(Mutex::new(Box::new(save) as SaveSettings));
        let player = engine.map(|engine| LivePlayer::new(engine, None, cx));
        Self::build(
            Some(LiveCatalog::new(catalog)),
            player,
            settings,
            Some(save),
            cx,
        )
    }

    pub fn with_apple_music(
        catalog: Arc<dyn CatalogProvider>,
        engine: Box<dyn PlaybackEngine>,
        settings: AppSettings,
        save: impl Fn(AppSettings) -> CoreResult<()> + Send + 'static,
        cx: &mut Context<Self>,
    ) -> Self {
        let save = Arc::new(Mutex::new(Box::new(save) as SaveSettings));
        let player = LivePlayer::new(engine, Some(save.clone()), cx);
        Self::build(
            Some(LiveCatalog::new(catalog)),
            Some(player),
            settings,
            Some(save),
            cx,
        )
    }

    fn build(
        live: Option<LiveCatalog>,
        live_player: Option<LivePlayer>,
        settings: AppSettings,
        save: Option<SettingsWriter>,
        cx: &mut Context<Self>,
    ) -> Self {
        if let Some(live) = &live {
            live.provider
                .set_lrclib_enabled(settings.lyrics.lrclib_enabled);
        }
        let demo = live.is_none();
        let library = if demo {
            sample_library()
        } else {
            CatalogCache::default()
        };
        let default_collection = library.collections().first();
        let default_collection_id = default_collection
            .map(|item| item.id.clone())
            .unwrap_or_default();
        let queue_collection = default_collection.map(|item| PlaybackCollection {
            id: item.id.clone(),
            kind: item.kind,
            personal: false,
        });
        let default_palette = default_collection.map_or(SEARCH_PALETTE, |item| item.palette);
        let initial_tracks = default_collection.map_or(&[][..], |item| item.tracks.as_slice());
        let initial_track = initial_tracks
            .iter()
            .find(|track| track.id == "angel-9")
            .or_else(|| initial_tracks.first());

        let initial_index = initial_track
            .and_then(|track| initial_tracks.iter().position(|item| item.id == track.id));
        let playing_collection = queue_collection.clone().zip(initial_index);
        let (track_id, duration) = initial_track
            .as_ref()
            .map_or((None, Duration::ZERO), |t| (Some(t.id.clone()), t.duration));
        let initial_quality = initial_track
            .as_ref()
            .and_then(|track| track.qualities.first().copied());
        let initial_position = if demo {
            Duration::from_secs(7)
        } else {
            Duration::ZERO
        };
        let initial_ratio = if duration.is_zero() {
            0.0
        } else {
            (initial_position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
        };

        let (initial_cover, initial_backdrop) =
            load_cover_with_backdrop(&default_collection_id, default_palette);
        let mut cover_cache = HashMap::with_capacity(library.collections().len() + 8);
        let fallback_cover = if default_collection.is_some() {
            cover_cache.insert(default_collection_id.clone(), initial_cover);
            load_cover_image("", SEARCH_PALETTE)
        } else {
            initial_cover
        };
        for collection in library.collections().iter().skip(1) {
            cover_cache.insert(
                collection.id.clone(),
                load_cover_image(&collection.id, collection.palette),
            );
        }
        let mut artist_portrait_cache = HashMap::with_capacity(library.artists().len());
        for artist in library.artists() {
            let hero = match cover_cache.entry(artist.portrait_id.clone()) {
                Entry::Vacant(entry) => {
                    let (cover, hero) =
                        load_cover_with_artist_portrait(&artist.portrait_id, artist.palette);
                    entry.insert(cover);
                    hero
                }
                Entry::Occupied(_) => load_artist_portrait_hero(&artist.portrait_id),
            };
            if let Some(hero) = hero {
                artist_portrait_cache.insert(artist.portrait_id.clone(), hero);
            }
            for album in artist.releases() {
                cover_cache
                    .entry(album.id.clone())
                    .or_insert_with(|| load_cover_image(&album.id, artist.palette));
            }
            for song in &artist.top_songs {
                cover_cache
                    .entry(song.album_id.clone())
                    .or_insert_with(|| load_cover_image(&song.album_id, artist.palette));
            }
        }
        let default_artist_id = library
            .artists()
            .first()
            .map(|item| item.id.clone())
            .unwrap_or_default();

        let backdrop_cache = HashMap::from([(
            PaletteBackdropKey::new(
                &default_collection_id,
                default_palette,
                AppearanceMode::Dark,
            ),
            initial_backdrop,
        )]);
        let (saved_collections, favorite_tracks) = if demo {
            (
                HashSet::from([default_collection_id.clone()]),
                HashSet::from(["angel-1".into(), "angel-12".into()]),
            )
        } else {
            (HashSet::new(), HashSet::new())
        };
        let playback_order = collect_queue(TrackPlayback::Standard, initial_tracks);

        let scrub_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(1.0)
                .step(0.001)
                .default_value(initial_ratio)
        });
        let volume_slider = cx.new(|_| {
            SliderState::new()
                .min(0.0)
                .max(100.0)
                .step(1.0)
                .default_value(80.0)
        });

        cx.subscribe(&scrub_slider, |this, _, event: &SliderEvent, cx| {
            if this.playback.duration.is_zero() {
                return;
            }
            let (SliderEvent::Change(val) | SliderEvent::Release(val)) = event;
            let ratio = match *val {
                SliderValue::Single(v) => v,
                SliderValue::Range(_, end) => end,
            }
            .clamp(0.0, 1.0);
            if this.live.is_none() {
                this.seek_to(this.playback.duration.mul_f32(ratio), cx);
            } else if matches!(event, SliderEvent::Change(_)) {
                this.seek_task = None;
                this.scrub_active = this.can_seek();
            } else if this.scrub_active {
                this.seek_to(this.playback.duration.mul_f32(ratio), cx);
            }
        })
        .detach();

        cx.subscribe(&volume_slider, |this, _, event: &SliderEvent, cx| {
            let SliderEvent::Change(val) = event else {
                return;
            };
            let level = match *val {
                SliderValue::Single(v) => v,
                SliderValue::Range(_, end) => end,
            }
            .clamp(0.0, 100.0)
            .round() as u8;
            this.set_volume(level, cx);
        })
        .detach();

        let system_appearance = AppearanceMode::Dark;
        let theme =
            CortlandTheme::from_settings(&settings.appearance, system_appearance, default_palette);
        let sidebar_expanded =
            settings.appearance.sidebar_default != SidebarDefaultState::Collapsed;
        let companion_tab = match settings.lyrics.default_companion_tab {
            CompanionDefaultTab::Queue => CompanionTab::Queue,
            CompanionDefaultTab::Lyrics | CompanionDefaultTab::RememberLast => CompanionTab::Lyrics,
        };

        let mut app = Self {
            library,
            live,
            discovery: Default::default(),
            library_pages: Default::default(),
            playlist_pages: Default::default(),
            playlist_footers: HashMap::new(),
            playlist_writes: HashSet::new(),
            song_selection: song_selection::SongSelection::default(),
            song_edits: song_edits::SongEdits::default(),
            song_drag: song_drag::SongDragState::default(),
            playlist_editor: playlist_editor::PlaylistEditorState::default(),
            item_library: item_library::ItemLibrary::default(),
            live_player,
            preferences: SettingsState::new(settings, demo, save, cx),
            account_name: None,
            account_avatar: None,
            playback_error: None,
            music_video_host: None,
            music_video_playback: None,
            fallback_cover,
            cover_cache,
            artist_portrait_cache,
            backdrop_cache,
            ambient_gradient: None,
            stage_view: if demo {
                StageView::Collection
            } else {
                StageView::Discovery(DiscoveryPage::Home)
            },
            active_collection_id: default_collection_id,
            active_artist_id: default_artist_id,
            active_playlist_folder_id: String::new(),
            active_nav: if demo {
                SidebarNav::Collection
            } else {
                SidebarNav::Home
            },
            back_history: Vec::new(),
            forward_history: Vec::new(),
            navigation_epoch: 0,
            stage_scroll: ScrollHandle::new(),
            track_jump: RefCell::new(None),
            pins_expanded: true,
            sidebar_expanded,
            sidebar_expansion: if sidebar_expanded { 1.0 } else { 0.0 },
            tooltips: Rc::new(Tooltips::new(cx)),
            mini_player: None,
            companion_open: true,
            companion_expansion: 1.,
            companion_tab,
            fullscreen_player: fullscreen_player::FullscreenPlayer::default(),
            notes_expanded: false,
            artist_bio_open: false,
            search_input: None,
            search_query: SharedString::default(),
            recent_searches: Vec::new(),
            search_preview_open: false,
            saved_collections,
            favorite_tracks,
            favorite_artists: HashSet::new(),
            favorite_collections: HashSet::new(),
            added_items: HashSet::new(),
            suggested_less: HashSet::new(),
            queued_track_details: HashMap::new(),
            stations: station::StationPlayback::default(),
            item_menu: ItemMenu::default(),
            account_handler: None,
            share_handler: None,
            ad_hoc_playing_track: None,
            playback_sampled_at: std::time::Instant::now(),
            playback_progress: cx.new(|_| PlaybackProgress),
            playback_position_epoch: 0,
            playback_occurrence: 0,
            playback: PlaybackState {
                current_track_id: track_id,
                is_playing: false,
                is_buffering: false,
                finished: false,
                position: initial_position,
                duration,
                volume: 80,
                shuffle: false,
                repeat: RepeatMode::Off,
                active_quality: initial_quality,
                pcm_rate: None,
            },
            window_visible: false,
            transport_slide_steps: [0; 2],
            scrub_epoch: Rc::default(),
            scrub_active: false,
            seek_task: None,
            playback_order: Arc::new(playback_order),
            queue_source: queue_collection.map(QueueSource::Collection),
            playlist_queue_progress: None,
            playing_collection,
            queue_cursor: initial_index,
            queue_generation: 0,
            skip_momentum: player::SkipMomentum::default(),
            autoplay: Autoplay::default(),
            queue_pins: HashSet::new(),
            playlist_queue_loaded: 0,
            queue_stopped: false,
            playback_history: Arc::default(),
            history_cursor: None,
            history_pending: true,
            last_nonzero_volume: 80,
            scrub_slider,
            volume_slider,
            theme,
            system_appearance,
            focus_handle: cx.focus_handle(),
        };

        if demo || app.live_player.is_some() {
            app.start_playback_clock(cx);
        }

        if app.live.is_some() {
            // Home needs no window geometry. Start it ahead of sidebar work and first paint.
            if let StageView::Discovery(page) = app.stage_view {
                app.load_discovery(page, cx);
            }
            app.load_account_profile(cx);
            app.load_personal_playlists(cx);
            app.load_playlist_pins(cx);
            return app;
        }

        // Pre-warm all other album & artist backdrops on a background thread so even the
        // very first click on another album or artist is instant with zero main-thread stall.
        let mut prewarm_items: Vec<(String, ArtworkPalette)> = app
            .library
            .collections()
            .iter()
            .filter(|c| c.id != app.active_collection_id)
            .map(|c| (c.id.clone(), c.palette))
            .collect();
        for artist in app.library.artists() {
            prewarm_items.push((artist.portrait_id.clone(), artist.palette));
        }
        cx.spawn(async move |this, cx| {
            let baked: Vec<_> = cx
                .background_executor()
                .spawn(async move {
                    prewarm_items
                        .into_iter()
                        .map(|(id, palette)| {
                            let asset = generate_ambient_backdrop(&id, palette, true);
                            (
                                PaletteBackdropKey::new(&id, palette, AppearanceMode::Dark),
                                asset,
                            )
                        })
                        .collect()
                })
                .await;
            let _ = this.update(cx, |app, _| {
                for (key, asset) in baked {
                    app.backdrop_cache.entry(key).or_insert(asset);
                }
            });
        })
        .detach();

        app
    }

    fn playback_tick(&self) -> Option<Duration> {
        if let Some(player) = &self.live_player {
            if self.playback.current_track_id.is_none() && !self.playback.is_buffering {
                return None;
            }
            if player.notifies_state_changes && !self.playback.is_playing {
                return None;
            }
            let millis = if self.playback_pending() && !player.notifies_state_changes {
                33
            } else {
                LIVE_PLAYBACK_TICK_MS
            };
            return Some(Duration::from_millis(millis));
        }
        (self.live.is_none() && self.playback.is_playing).then_some(DEMO_PLAYBACK_TICK)
    }

    fn start_playback_clock(&self, cx: &mut Context<Self>) {
        let mut tick = self.playback_tick();
        let mut active = tick.is_some();
        let (wake, waking) = async_channel::bounded(1);
        cx.observe_self(move |app, _| {
            let next = app.playback_tick().is_some();
            if next && !active {
                let _ = wake.try_send(());
            }
            active = next;
        })
        .detach();
        cx.spawn(async move |this, cx| {
            loop {
                if let Some(delay) = tick {
                    cx.background_executor().timer(delay).await;
                } else if waking.recv().await.is_err() {
                    return;
                }
                let Ok(next) = this.update(cx, |app, cx| {
                    if tick.is_some() && app.playback_tick().is_some() {
                        if app.live_player.is_some() {
                            app.refresh_player(cx);
                        } else {
                            let now = std::time::Instant::now();
                            let elapsed = now.saturating_duration_since(app.playback_sampled_at);
                            app.playback_sampled_at = now;
                            let before = (app.playback.clone(), app.playback_position_epoch);
                            app.advance_playback(elapsed, cx);
                            if before.1 == app.playback_position_epoch
                                && only_position_changed(&before.0, &app.playback)
                            {
                                app.notify_progress(before.0.position, cx);
                            } else {
                                cx.notify();
                            }
                        }
                    }
                    app.playback_tick()
                }) else {
                    return;
                };
                tick = next;
            }
        })
        .detach();
    }

    pub fn theme(&self) -> CortlandTheme {
        self.theme
    }

    pub fn library(&self) -> &CatalogCache {
        &self.library
    }

    pub fn active_collection(&self) -> Option<&Collection> {
        self.library.collection(&self.active_collection_id)
    }

    pub fn active_artist(&self) -> Option<&Artist> {
        self.library.artist(&self.active_artist_id)
    }

    pub fn artist_portrait(&self, portrait_id: &str) -> Option<CoverImage> {
        self.live
            .as_ref()
            .and_then(|live| live.portrait(portrait_id))
            .or_else(|| self.artist_portrait_cache.get(portrait_id))
            .cloned()
    }

    pub fn artist_bio_open(&self) -> bool {
        self.artist_bio_open
    }

    pub fn is_artist_favorited(&self, id: &str) -> bool {
        self.favorite_artists.contains(id)
    }

    pub fn cover_for(&self, collection_id: &str) -> CoverImage {
        self.cover_art(collection_id).image.clone()
    }

    pub(crate) fn cover_art(&self, collection_id: &str) -> &CoverArt {
        self.cached_cover(collection_id)
            .unwrap_or(&self.fallback_cover)
    }

    fn cached_cover(&self, id: &str) -> Option<&CoverArt> {
        self.live
            .as_ref()
            .and_then(|live| live.cover(id))
            .or_else(|| self.cover_cache.get(id))
    }

    pub(crate) fn is_current_track(&self, playback_id: &str) -> bool {
        let Some(current_id) = self.playback.current_track_id.as_deref() else {
            return false;
        };
        current_id == playback_id
            || self
                .recording_track(current_id)
                .zip(self.recording_track(playback_id))
                .is_some_and(|(current, candidate)| current.same_recording(candidate))
    }

    fn recording_track(&self, id: &str) -> Option<&Track> {
        self.live
            .as_ref()
            .and_then(|live| live.track(id))
            .or_else(|| self.library_track(id))
    }

    pub fn playing_cover(&self) -> CoverImage {
        self.current_track()
            .map_or(&self.fallback_cover, |track| self.track_cover_art(track))
            .image
            .clone()
    }

    pub(crate) fn track_cover_art(&self, track: &Track) -> &CoverArt {
        self.cached_cover(&track.id)
            .or_else(|| {
                self.track_album_cover_ids(track)
                    .find_map(|id| self.cached_cover(id))
            })
            .unwrap_or(&self.fallback_cover)
    }

    fn track_album_cover_ids<'a>(&'a self, track: &'a Track) -> impl Iterator<Item = &'a str> {
        track
            .album_id
            .as_deref()
            .into_iter()
            .chain(
                std::iter::once_with(|| {
                    self.library
                        .album_for_track(track)
                        .map(|album| album.id.as_str())
                })
                .flatten(),
            )
            .chain(
                std::iter::once_with(|| {
                    self.canonical_album_for_track(track)
                        .map(|album| album.id.as_str())
                })
                .flatten(),
            )
    }

    pub(crate) fn song_cover_art(&self, id: &str, artwork_id: &str) -> &CoverArt {
        self.cached_cover(artwork_id)
            .or_else(|| {
                self.library_track(id)
                    .map(|track| self.track_cover_art(track))
            })
            .unwrap_or(&self.fallback_cover)
    }

    pub(crate) fn track_artist_id<'a>(&'a self, track: &'a Track) -> Option<&'a str> {
        track
            .artist_id
            .as_deref()
            .or_else(|| self.live.as_ref()?.track(&track.id)?.artist_id.as_deref())
            .or_else(|| {
                let album = self
                    .library
                    .album_for_track(track)
                    .or_else(|| self.canonical_album_for_track(track))?;
                album
                    .artist_credits
                    .iter()
                    .find(|artist| artist.name.eq_ignore_ascii_case(&track.artist))
                    .map(|artist| artist.id.as_str())
                    .or_else(|| {
                        (album.subtitle == track.artist)
                            .then_some(album.artist_id.as_deref())
                            .flatten()
                    })
            })
            .or_else(|| {
                self.library
                    .artist_by_name(&track.artist)
                    .map(|artist| artist.id.as_str())
            })
            .or_else(|| {
                self.editorial_artist_credit(&track.artist)
                    .map(|artist| artist.id.as_str())
            })
    }

    pub(crate) fn track_artist_name_target(&self, name: &str) -> Option<Option<String>> {
        if name.trim().is_empty() {
            return None;
        }
        self.library
            .artist_by_name(name)
            .map(|artist| Some(artist.id.clone()))
            .or_else(|| self.live.as_ref().map(|_| None))
    }

    pub(crate) fn cached_track_artist_credits(
        &self,
        track: &Track,
    ) -> &[cortland_core::ArtistCredit] {
        self.live
            .as_ref()
            .and_then(|live| live.track(&track.id))
            .map_or(&[], |track| track.artist_credits.as_slice())
    }

    pub(crate) fn track_album_id<'a>(&'a self, track: &'a Track) -> Option<&'a str> {
        track
            .album_id
            .as_deref()
            .or_else(|| self.live.as_ref()?.track(&track.id)?.album_id.as_deref())
            .filter(|id| self.live.is_some() || self.library.collection(id).is_some())
            .or_else(|| {
                self.library
                    .album_for_track(track)
                    .map(|album| album.id.as_str())
            })
            .or_else(|| {
                self.canonical_album_for_track(track)
                    .map(|album| album.id.as_str())
            })
    }

    pub(crate) fn can_open_playing_context(&self, track: &Track) -> bool {
        self.playing_collection.is_some() || self.track_album_id(track).is_some()
    }

    pub(crate) fn open_playing_context(&mut self, cx: &mut Context<Self>) {
        let Some(track) = self.current_track() else {
            return;
        };
        let source = self.playing_collection.as_ref();
        let Some(id) = source
            .map(|(collection, _)| collection.id.as_str())
            .or_else(|| self.track_album_id(track))
            .map(str::to_owned)
        else {
            return;
        };
        let jump = self.track_jump_for(track, source.map(|(_, index)| *index));
        self.open_collection_at_track(&id, jump, cx);
    }

    pub(crate) fn track_jump_for(&self, track: &Track, source_index: Option<usize>) -> TrackJump {
        TrackJump {
            id: track.id.clone(),
            isrc: track.isrc.clone().or_else(|| {
                self.recording_track(&track.id)
                    .and_then(|track| track.isrc.clone())
            }),
            source_index,
        }
    }

    pub(crate) fn open_collection_at_track(
        &mut self,
        id: &str,
        mut jump: TrackJump,
        cx: &mut Context<Self>,
    ) {
        let destination = self.editable_playlist_id(id).unwrap_or(id).to_owned();
        self.select_collection(&destination, cx);
        if self.stage_view == StageView::Collection && self.active_collection_id == destination {
            if destination != id {
                jump.source_index = None;
            }
            self.track_jump.replace(Some(jump));
            cx.notify();
        }
    }

    pub(crate) fn jump_to_track(&self, id: &str) {
        self.track_jump.replace(Some(TrackJump {
            id: id.to_owned(),
            isrc: None,
            source_index: None,
        }));
    }

    fn playing_album(&self) -> Option<&Collection> {
        self.library.album_for_track(self.current_track()?)
    }

    pub fn scrub_slider(&self) -> &Entity<SliderState> {
        &self.scrub_slider
    }

    pub(crate) fn scrub_epoch(&self) -> Rc<Cell<u64>> {
        self.scrub_epoch.clone()
    }

    pub fn volume_slider(&self) -> &Entity<SliderState> {
        &self.volume_slider
    }

    pub fn active_nav(&self) -> SidebarNav {
        self.active_nav
    }

    pub(crate) fn account_name(&self) -> Option<&str> {
        self.account_name.as_deref()
    }

    pub(crate) fn account_label(&self) -> &'static str {
        if self.is_live() {
            "Apple Music"
        } else if self.is_demo_mode() {
            crate::labels::DEMO.text()
        } else {
            crate::labels::LOCAL.text()
        }
    }

    pub(crate) fn account_avatar(&self) -> Option<crate::artwork::ArtworkWithBleed> {
        self.account_avatar.clone()
    }

    pub fn pins_expanded(&self) -> bool {
        self.pins_expanded
    }

    pub fn companion_open(&self) -> bool {
        self.companion_open
    }

    pub fn companion_tab(&self) -> CompanionTab {
        self.companion_tab
    }

    pub fn notes_expanded(&self) -> bool {
        self.notes_expanded
    }

    pub(crate) fn search_input(&self) -> &Entity<InputState> {
        self.search_input
            .as_ref()
            .expect("search initialized before render")
    }

    pub(crate) fn tooltips(&self) -> &Tooltips {
        &self.tooltips
    }

    pub(crate) fn sidebar_expanded(&self) -> bool {
        self.sidebar_expanded
    }

    pub(crate) fn sidebar_expansion(&self) -> f32 {
        self.sidebar_expansion
    }

    pub(crate) fn viewport_metrics(&self, window: &Window) -> ViewportMetrics {
        ViewportMetrics::from_window(window, self.companion_expansion, self.sidebar_expansion)
    }

    pub(crate) fn toggle_sidebar(&mut self, cx: &mut Context<Self>) {
        self.tooltips.dismiss(cx);
        self.dismiss_search_preview(cx);
        self.sidebar_expanded = !self.sidebar_expanded;
        cx.notify();
    }

    pub(crate) fn stage_view(&self) -> StageView {
        self.stage_view
    }

    pub(crate) fn stage_scroll(&self) -> &ScrollHandle {
        &self.stage_scroll
    }

    pub(crate) fn can_go_back(&self) -> bool {
        !self.back_history.is_empty()
    }

    pub(crate) fn can_go_forward(&self) -> bool {
        !self.forward_history.is_empty()
    }

    pub fn playback_state(&self) -> &PlaybackState {
        &self.playback
    }

    pub fn is_collection_saved(&self, id: &str) -> bool {
        self.saved_collections.contains(id)
    }

    pub fn is_track_favorited(&self, id: &str) -> bool {
        self.favorite_tracks.contains(id)
    }

    pub fn current_track(&self) -> Option<&Track> {
        let current_id = self.playback.current_track_id.as_deref()?;
        if let Some(track) = &self.ad_hoc_playing_track
            && track.id == current_id
        {
            return Some(track);
        }
        self.library_track(current_id)
    }

    pub fn current_lyrics(&self) -> &[LyricLine] {
        if let Some(Ok(lyrics)) = self.playing_lyrics_result() {
            return lyrics;
        }
        self.playback
            .current_track_id
            .as_deref()
            .map_or(&[], |id| self.library.lyrics_for(id))
    }

    /// The playing song's lyrics, reusing `held` while it is still that document.
    pub(crate) fn shared_lyrics(&self, held: &Arc<Vec<LyricLine>>) -> Arc<Vec<LyricLine>> {
        if let Some(Ok(lyrics)) = self.playing_lyrics_result() {
            return lyrics.clone();
        }
        let lyrics = self.current_lyrics();
        if held.as_slice() == lyrics {
            held.clone()
        } else {
            Arc::new(lyrics.to_vec())
        }
    }

    pub(crate) fn lyrics_playhead(&self) -> Duration {
        self.playback_playhead()
    }

    /// Notified for every position sample. The app itself is notified when a
    /// sample changes more than the position or reaches another second, which
    /// is all that the clock labels show.
    pub fn playback_progress(&self) -> &Entity<PlaybackProgress> {
        &self.playback_progress
    }

    fn notify_progress(&self, previous: Duration, cx: &mut Context<Self>) {
        if previous.as_secs() == self.playback.position.as_secs() {
            self.playback_progress.update(cx, |_, cx| cx.notify());
        } else {
            cx.notify();
        }
    }

    pub(crate) fn scrub_sample(&self) -> Option<ScrubSample> {
        let interval = self.playback_interpolation_interval()?;
        if self.playback.duration.is_zero() {
            return None;
        }
        Some(ScrubSample {
            ratio: (self.playback.position.as_secs_f32() / self.playback.duration.as_secs_f32())
                .clamp(0., 1.),
            sampled_at: self.playback_sampled_at,
            interval,
            epoch: self.playback_position_epoch,
        })
    }

    fn playback_interpolation_interval(&self) -> Option<Duration> {
        if !self.playback.is_playing
            || self.playback_pending()
            || self.transport_pending()
            || self.scrub_active
            || self.seek_task.is_some()
        {
            return None;
        }
        self.playback_tick()
    }

    fn playback_playhead(&self) -> Duration {
        let position = self.playback.position;
        let Some(interval) = self.playback_interpolation_interval() else {
            return position;
        };
        // Lyrics and demo transport follow the current playback time.
        let elapsed = self.playback_sampled_at.elapsed();
        let interval = if self.live_player.is_some() {
            interval + Duration::from_millis(20)
        } else {
            interval
        };
        (position + elapsed.min(interval)).min(self.playback.duration)
    }

    pub fn upcoming_queue(&self) -> Vec<Track> {
        self.upcoming_queue_entries()
            .map(|(_, track)| track.clone())
            .collect()
    }

    pub(crate) fn upcoming_queue_entries(&self) -> impl Iterator<Item = (&QueuedTrack, &Track)> {
        self.playback_order[self.upcoming_queue_start()..]
            .iter()
            .filter_map(|entry| Some((entry, self.library_track(&entry.id)?)))
    }

    fn upcoming_queue_start(&self) -> usize {
        self.queue_index().map_or(0, |index| index + 1)
    }

    fn active_backdrop_source(&self) -> (String, ArtworkPalette) {
        match self.stage_view {
            StageView::Collection => self.active_collection().map(|collection| {
                let palette =
                    if self.live.is_some() && collection.palette == ArtworkPalette::default() {
                        SEARCH_PALETTE
                    } else {
                        collection.palette
                    };
                (collection.id.clone(), palette)
            }),
            stage if stage.is_artist() => self
                .active_artist()
                .map(|a| (a.portrait_id.clone(), a.palette)),
            _ => None,
        }
        .unwrap_or_else(|| (SEARCH_BACKDROP_ID.to_owned(), SEARCH_PALETTE))
    }

    pub fn active_backdrop(&self) -> (BackdropAsset, u64) {
        if !self.app_settings().appearance.ambient_backdrop {
            let asset = neutral_backdrop(self.theme);
            let stable_id = stable_backdrop_id(NEUTRAL_BACKDROP_ID, self.theme.mode, asset.id);
            return (asset, stable_id);
        }

        let (source_id, palette) = self.active_backdrop_source();
        let mut asset = if let Some(backdrop) = self.artist_stage_backdrop() {
            backdrop.clone()
        } else if self.stage_view == StageView::Collection
            && let Some(live) = &self.live
        {
            live.backdrop(&self.active_collection_id, self.theme.mode)
                .cloned()
                .unwrap_or_else(|| neutral_backdrop(self.theme))
        } else {
            self.artwork_backdrop(&source_id, palette)
        };
        if let Some(gradient) = &self.ambient_gradient {
            [asset.gradient_top, asset.gradient_bottom] = gradient.displayed;
        }
        // Include the color field ID so downloaded artwork invalidates placeholder glass lenses.
        let stable_id = stable_backdrop_id(&source_id, self.theme.mode, asset.id);
        (asset, stable_id)
    }

    pub(crate) fn artwork_backdrop(
        &self,
        source_id: &str,
        palette: ArtworkPalette,
    ) -> BackdropAsset {
        self.live
            .as_ref()
            .and_then(|live| live.backdrop(source_id, self.theme.mode))
            .or_else(|| {
                self.backdrop_cache.get(&PaletteBackdropKey::new(
                    source_id,
                    palette,
                    self.theme.mode,
                ))
            })
            .cloned()
            .unwrap_or_else(|| {
                if self.live.is_some()
                    && self.stage_view == StageView::Collection
                    && self.active_collection_id == source_id
                {
                    return neutral_backdrop(self.theme);
                }
                generate_ambient_backdrop(
                    source_id,
                    palette,
                    self.theme.mode == AppearanceMode::Dark,
                )
            })
    }

    fn ensure_backdrop(&mut self) -> BackdropAsset {
        if let Some(backdrop) = self.artist_stage_backdrop() {
            return backdrop.clone();
        }
        let (source_id, palette) = self.active_backdrop_source();
        let key = PaletteBackdropKey::new(&source_id, palette, self.theme.mode);
        if let Some(existing) = self
            .live
            .as_ref()
            .and_then(|live| live.backdrop(&source_id, self.theme.mode))
            .or_else(|| self.backdrop_cache.get(&key))
        {
            return existing.clone();
        }
        let dark = self.theme.mode == AppearanceMode::Dark;
        let generated = generate_ambient_backdrop(&source_id, palette, dark);
        self.backdrop_cache.insert(key, generated.clone());
        generated
    }

    fn artist_stage_backdrop(&self) -> Option<&BackdropAsset> {
        (self.stage_view == StageView::Artist)
            .then(|| {
                self.artist_hero()
                    .map(|hero| hero.backdrop(self.theme.mode))
            })
            .flatten()
    }

    pub(crate) fn displayed_ambient_stops(&self) -> CanvasGradient {
        let gradient = self.ambient_gradient.as_ref();
        CanvasGradient {
            stops: gradient
                .map_or([self.theme.background; 2], |gradient| gradient.displayed)
                .map(|stop| self.theme.background.blend(stop)),
            artwork_field: gradient.is_some_and(|gradient| gradient.artwork_field),
        }
    }

    fn ambient_stops(&mut self, enabled: bool) -> (Hsla, Hsla) {
        if !enabled {
            return (self.theme.background, self.theme.background);
        }
        if self.stage_view == StageView::Collection
            && let Some(live) = &self.live
        {
            if let Some(backdrop) = live.backdrop(&self.active_collection_id, self.theme.mode) {
                return (backdrop.gradient_top, backdrop.gradient_bottom);
            }
            // Keep the canvas while a new collection or its cover is pending.
            let pending = live.backdrop_loading(&self.active_collection_id)
                || (self.active_collection().is_none() && self.stage_loading().is_none());
            if pending && let Some(gradient) = &self.ambient_gradient {
                return (gradient.target[0], gradient.target[1]);
            }
            return (self.theme.background, self.theme.background);
        }
        let backdrop = self.ensure_backdrop();
        (backdrop.gradient_top, backdrop.gradient_bottom)
    }

    fn destination(&self) -> Destination {
        Destination {
            stage: self.stage_view,
            collection_id: self.active_collection_id.clone(),
            artist_id: self.active_artist_id.clone(),
            playlist_folder_id: self.active_playlist_folder_id.clone(),
            nav: self.active_nav,
        }
    }

    pub fn saved_page(&self) -> SavedPage {
        let collection = if self.stage_view == StageView::Collection {
            self.active_collection()
                .map(|collection| self.collection_source(collection))
                .or_else(|| {
                    self.collection_source_hint(&self.active_collection_id)
                        .cloned()
                })
        } else {
            None
        };
        SavedPage {
            recent_searches: self.recent_searches.clone(),
            destination: self.destination(),
            search_query: self
                .stage_view
                .is_search()
                .then(|| self.search_query.to_string()),
            collection,
        }
    }

    pub fn restore_recent_searches(&mut self, page: &SavedPage) {
        self.recent_searches.clear();
        for query in page.recent_searches.iter().take(8).rev() {
            remember_search(&mut self.recent_searches, query);
        }
    }

    pub(crate) fn recent_searches(&self) -> &[String] {
        if self.private_session() {
            &[]
        } else {
            &self.recent_searches
        }
    }

    pub(crate) fn remove_recent_search(&mut self, query: Option<&str>, cx: &mut Context<Self>) {
        self.recent_searches
            .retain(|item| query.is_some_and(|query| item != query));
        cx.notify();
    }

    pub fn restore_page(&mut self, mut page: SavedPage, cx: &mut Context<Self>) {
        if page.destination.stage == StageView::Collection {
            if page.destination.nav == SidebarNav::Collection
                && page.destination.collection_id.is_empty()
            {
                page.destination.nav = SidebarNav::Home;
            }
            // Older sidebar shortcuts saved the collection that happened to be open.
            page.destination.stage = StageView::from_sidebar(page.destination.nav);
        }
        if let Some(live) = &mut self.live {
            live.restore_collection_source(page.collection);
        } else {
            let destination = &page.destination;
            let available = match destination.stage {
                StageView::Collection => self
                    .library
                    .collection(&destination.collection_id)
                    .is_some(),
                stage if stage.is_artist() => self.library.artist(&destination.artist_id).is_some(),
                _ => true,
            };
            if !available {
                return;
            }
        }
        self.apply_navigation(
            NavigationEntry {
                destination: page.destination,
                scroll: ScrollHandle::new(),
                search_query: page.search_query.map(Into::into),
            },
            cx,
        );
    }

    fn navigate(&mut self, destination: Destination, cx: &mut Context<Self>) {
        self.navigate_with_query(destination, None, cx);
    }

    fn navigation_entry(&self) -> NavigationEntry {
        NavigationEntry {
            destination: self.destination(),
            scroll: self.stage_scroll.clone(),
            search_query: self
                .stage_view
                .is_search()
                .then(|| self.search_query.clone()),
        }
    }

    fn navigate_with_query(
        &mut self,
        destination: Destination,
        search_query: Option<SharedString>,
        cx: &mut Context<Self>,
    ) {
        let current = self.navigation_entry();
        if current.destination != destination
            || search_query
                .as_ref()
                .is_some_and(|q| current.search_query.as_ref() != Some(q))
        {
            self.back_history.push(current);
            self.forward_history.clear();
            self.apply_navigation(
                NavigationEntry {
                    destination,
                    scroll: ScrollHandle::new(),
                    search_query,
                },
                cx,
            );
        }
    }

    fn apply_navigation(&mut self, mut entry: NavigationEntry, cx: &mut Context<Self>) {
        if let Some(live) = &mut self.live {
            let keep = entry
                .destination
                .stage
                .is_search()
                .then(|| entry.search_query.as_deref().unwrap_or(&self.search_query));
            live.leave_search(keep);
        }
        self.reset_library_filter();
        if entry.destination.stage == StageView::Collection
            && let Some(id) = self.editable_playlist_id(&entry.destination.collection_id)
        {
            entry.destination.collection_id = id.to_owned();
        }
        self.item_menu.open = false;
        self.cancel_artwork_intent();
        self.discard_stage_artwork_demand();
        self.tooltips.dismiss(cx);
        self.search_preview_open = false;
        let old_source = self.active_backdrop_source().0;
        let destination = entry.destination;
        self.stage_view = destination.stage;
        self.active_collection_id = destination.collection_id;
        self.active_artist_id = destination.artist_id;
        self.active_playlist_folder_id = destination.playlist_folder_id;
        self.active_nav = destination.nav;
        self.stage_scroll = entry.scroll;
        if let Some(query) = entry.search_query {
            self.search_query = query;
        }
        self.track_jump.replace(None);
        self.notes_expanded = false;
        self.artist_bio_open = false;
        self.navigation_epoch += 1;
        let (source, palette) = self.active_backdrop_source();
        if source != old_source {
            self.apply_stage_palette(palette, cx);
        }
        self.load_current_stage(cx);
        cx.notify();
    }

    pub fn select_collection(&mut self, id: &str, cx: &mut Context<Self>) {
        let id = self.editable_playlist_id(id).unwrap_or(id).to_owned();
        if !id.is_empty()
            && !self.playlist_editor.is_deleted(&id)
            && (self.live.is_some() || self.library.collection(&id).is_some())
        {
            self.navigate(
                Destination {
                    stage: StageView::Collection,
                    collection_id: id,
                    nav: SidebarNav::Collection,
                    ..self.destination()
                },
                cx,
            );
        }
    }

    pub(super) fn prefer_open_library_playlist(&mut self, cx: &mut Context<Self>) {
        if self.stage_view != StageView::Collection {
            return;
        }
        let Some(id) = self.editable_playlist_id(&self.active_collection_id) else {
            return;
        };
        let mut entry = self.navigation_entry();
        entry.destination.collection_id = id.to_owned();
        let jump = self.track_jump.take().map(|mut jump| {
            jump.source_index = None;
            jump
        });
        // The library copy replaces this history entry.
        self.apply_navigation(entry, cx);
        self.track_jump.replace(jump);
    }

    pub fn select_artist(&mut self, id: &str, cx: &mut Context<Self>) {
        if !id.is_empty() && (self.live.is_some() || self.library.artist(id).is_some()) {
            self.navigate(
                Destination {
                    stage: StageView::Artist,
                    artist_id: id.to_owned(),
                    nav: SidebarNav::Artists,
                    ..self.destination()
                },
                cx,
            );
        }
    }

    pub(crate) fn artist_id_for(&self, collection: &Collection) -> Option<String> {
        if collection.kind != CollectionKind::Album {
            return None;
        }
        collection.artist_id.clone().or_else(|| {
            self.library
                .artist_by_name(&collection.subtitle)
                .map(|artist| artist.id.clone())
        })
    }

    pub(crate) fn open_section(&mut self, stage: StageView, cx: &mut Context<Self>) {
        self.navigate(
            Destination {
                stage,
                ..self.destination()
            },
            cx,
        );
    }

    pub fn navigate_back(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.back_history.pop() {
            self.forward_history.push(self.navigation_entry());
            self.restore_navigation_entry(entry, window, cx);
        }
    }

    pub(crate) fn navigate_forward(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(entry) = self.forward_history.pop() {
            self.back_history.push(self.navigation_entry());
            self.restore_navigation_entry(entry, window, cx);
        }
    }

    fn restore_navigation_entry(
        &mut self,
        entry: NavigationEntry,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(query) = &entry.search_query {
            self.search_input().update(cx, |input, cx| {
                if input.value() != *query {
                    input.set_value(query.clone(), window, cx);
                }
            });
        }
        self.apply_navigation(entry, cx);
    }

    pub fn toggle_artist_bio(&mut self, cx: &mut Context<Self>) {
        self.artist_bio_open = !self.artist_bio_open;
        cx.notify();
    }

    pub fn close_artist_bio(&mut self, cx: &mut Context<Self>) {
        if self.artist_bio_open {
            self.artist_bio_open = false;
            cx.notify();
        }
    }

    pub fn toggle_favorite_artist(&mut self, cx: &mut Context<Self>) {
        let target = crate::components::item_menu::MenuTarget::artist(&self.active_artist_id);
        self.set_item_favorite(
            &target,
            !self.is_artist_favorited(&self.active_artist_id),
            cx,
        );
    }

    pub(crate) fn play_artist_song(
        &mut self,
        artist_id: &str,
        song: &ArtistTopSong,
        cx: &mut Context<Self>,
    ) {
        if let Some(track_id) = &song.track_id {
            self.ad_hoc_playing_track = None;
            self.play_or_toggle_track(track_id, cx);
            return;
        }
        let Some(track) = self.artist_song_metadata(artist_id, song) else {
            return;
        };
        let id = track.id.clone();
        self.queued_track_details.insert(id.clone(), track);
        self.play_or_toggle_track(&id, cx);
    }

    fn artist_song_metadata(&self, artist_id: &str, song: &ArtistTopSong) -> Option<Track> {
        let artist_name = self.library.artist(artist_id)?.name.clone();
        Some(Track {
            unavailable: false,
            cloud_upload: false,
            id: song.playback_id().to_owned(),
            isrc: None,
            web_url: None,
            number: 1,
            disc_number: None,
            title: song.title.clone(),
            artist: artist_name.clone(),
            artist_id: Some(artist_id.to_owned()),
            artist_credits: vec![cortland_core::ArtistCredit {
                id: artist_id.to_owned(),
                name: artist_name,
            }],
            album: song.album_title.clone(),
            album_id: Some(song.album_id.clone()),
            artwork_url: None,
            duration: song.duration,
            explicit: song.explicit,
            is_popular: true,
            qualities: Vec::new(),
            writers: Vec::new(),
        })
    }

    pub fn toggle_save_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.saved_collections.remove(id) {
            self.saved_collections.insert(id.to_owned());
        }
        cx.notify();
    }

    pub fn select_nav(&mut self, nav: SidebarNav, cx: &mut Context<Self>) {
        if nav == SidebarNav::FavoriteSongs && self.active_nav == nav {
            return;
        }
        if nav == SidebarNav::FavoriteSongs
            && let Some(id) = self.favorite_playlist_id()
            && !self.collection_loading(id)
        {
            self.refresh_edited_playlist(id.to_owned(), cx);
        }
        self.navigate(
            Destination {
                stage: StageView::from_sidebar(nav),
                nav,
                ..self.destination()
            },
            cx,
        );
    }

    fn open_favorite_playlist(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.stage_view != StageView::FavoriteSongs {
            return;
        }
        self.apply_navigation(
            NavigationEntry {
                destination: Destination {
                    stage: StageView::Collection,
                    collection_id: id.to_owned(),
                    ..self.destination()
                },
                scroll: self.stage_scroll.clone(),
                search_query: None,
            },
            cx,
        );
    }

    pub fn toggle_pins(&mut self, cx: &mut Context<Self>) {
        self.pins_expanded = !self.pins_expanded;
        cx.notify();
    }

    pub fn toggle_notes_expanded(&mut self, cx: &mut Context<Self>) {
        self.notes_expanded = !self.notes_expanded;
        if self.notes_expanded {
            self.load_editorial_artists(cx);
        }
        cx.notify();
    }

    pub fn close_notes(&mut self, cx: &mut Context<Self>) {
        if self.notes_expanded {
            self.notes_expanded = false;
            cx.notify();
        }
    }

    pub fn toggle_save_collection(&mut self, cx: &mut Context<Self>) {
        let id = self.active_collection_id.clone();
        if !self.saved_collections.remove(&id) {
            self.saved_collections.insert(id);
        }
        cx.notify();
    }

    pub fn play_collection(&mut self, cx: &mut Context<Self>) {
        self.play_collection_by_id(&self.active_collection_id.clone(), cx);
    }

    fn play_collection_by_id(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if let Some(collection) = self
            .library
            .collection(id)
            .filter(|collection| self.can_play_collection_tracks(collection))
        {
            let queue = collect_queue(self.track_playback(), &collection.tracks);
            let source = self.collection_source(collection);
            self.play_collection_sequence(queue, source, None, cx);
            true
        } else {
            false
        }
    }

    pub(crate) fn track_playback(&self) -> TrackPlayback {
        match &self.live_player {
            Some(player) => player.track_playback,
            None if self.live.is_some() => TrackPlayback::Unavailable,
            None => TrackPlayback::Standard,
        }
    }

    pub(crate) fn can_play_song(&self, track: &Track) -> bool {
        self.track_playback().allows(track)
    }

    pub(crate) fn supports_song_id(&self, id: &str) -> bool {
        self.track_playback() == TrackPlayback::Standard
            || self
                .library_track(id)
                .is_some_and(|t| self.can_play_song(t))
    }

    pub(crate) fn can_play_collection_tracks(&self, collection: &Collection) -> bool {
        self.track_playback().any(collection)
            && (self.collection_load_complete(&collection.id)
                || (collection.kind == CollectionKind::Playlist
                    && !self.playback.shuffle
                    && (!self.skips_explicit()
                        || collection
                            .tracks
                            .iter()
                            .any(|track| self.can_play_song(track) && !track.explicit))))
    }

    pub(crate) fn can_play_collection_row(&self, collection: &Collection) -> bool {
        self.can_play_collection_tracks(collection)
            || (self.track_playback().any(collection)
                && collection.kind == CollectionKind::Playlist
                && self.app_settings().playback_behavior.track_click_behavior
                    == TrackClickBehavior::PlaySongOnly)
    }

    fn collection_source(&self, collection: &Collection) -> PlaybackCollection {
        PlaybackCollection {
            id: collection.id.clone(),
            kind: collection.kind,
            personal: self.is_personal_playlist(&collection.id),
        }
    }

    fn collection_source_hint(&self, id: &str) -> Option<&PlaybackCollection> {
        self.live
            .as_ref()
            .and_then(|live| live.restored_collection(id))
            .or_else(|| self.queue_collection().filter(|source| source.id == id))
            .or_else(|| {
                self.playing_collection
                    .as_ref()
                    .map(|(source, _)| source)
                    .filter(|source| source.id == id)
            })
    }

    fn play_collection_sequence(
        &mut self,
        queue: Vec<QueuedTrack>,
        source: PlaybackCollection,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        let progressive = !queue.is_empty()
            && !self.playback.shuffle
            && source.kind == CollectionKind::Playlist
            && !self.collection_load_complete(&source.id);
        // The paging cursor counts source rows, including disabled entries.
        let loaded = self
            .library
            .collection(&source.id)
            .map_or(queue.len(), |list| list.tracks.len());
        let generation = self.queue_generation;
        self.play_queue(queue, Some(QueueSource::Collection(source)), current, cx);
        if progressive && generation != self.queue_generation {
            self.playlist_queue_loaded = loaded;
            self.playlist_queue_progress = Some(PlaylistQueueProgress::Loading);
        }
    }

    pub(crate) fn skips_explicit(&self) -> bool {
        self.general_settings().explicit_content == cortland_core::ExplicitContentMode::Hide
    }

    fn skips_song(&self, id: &str) -> bool {
        self.skips_explicit() && self.library_track(id).is_some_and(|song| song.explicit)
    }

    fn report_explicit(&mut self, cx: &mut Context<Self>) {
        self.playback_error = Some("Explicit songs are skipped in General settings.".into());
        cx.notify();
    }

    pub(super) fn can_play_queue(&self) -> bool {
        self.track_playback() != TrackPlayback::Unavailable
    }

    fn play_queue(
        &mut self,
        mut queue: Vec<QueuedTrack>,
        source: Option<QueueSource>,
        current: Option<usize>,
        cx: &mut Context<Self>,
    ) {
        if queue.is_empty() || !self.can_play_queue() {
            return;
        }
        let selected = reorder_playback(&mut queue, self.playback.shuffle, current);
        let Some(index) = selected
            .filter(|&i| !self.skips_song(&queue[i].id))
            .or_else(|| {
                if current.is_some() {
                    None
                } else {
                    queue.iter().position(|entry| !self.skips_song(&entry.id))
                }
            })
        else {
            self.report_explicit(cx);
            return;
        };
        merge_manual_picks(&mut queue, index, self.take_upcoming_manual());
        self.stations.reset();
        self.replace_queue(queue, source);
        self.start_queued_track(index, cx);
        cx.notify();
    }

    pub fn shuffle_collection(&mut self, cx: &mut Context<Self>) {
        self.shuffle_collection_by_id(&self.active_collection_id.clone(), cx);
    }

    fn shuffle_collection_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if let Some(collection) = self.library.collection(id).filter(|collection| {
            self.track_playback().any(collection) && self.collection_load_complete(id)
        }) {
            let queue = collect_queue(self.track_playback(), &collection.tracks);
            let source = self.collection_source(collection);
            self.playback.shuffle = true;
            self.play_collection_sequence(queue, source, None, cx);
        }
    }

    pub fn play_or_toggle_track(&mut self, track_id: &str, cx: &mut Context<Self>) {
        let standalone = self.queue_source.is_none()
            && !self.stations.has_queue()
            && self
                .current_source_row()
                .is_some_and(|row| row.id == track_id);
        if standalone {
            self.toggle_transport(cx);
        } else {
            self.play_track_by_id(track_id, cx);
        }
    }

    pub(crate) fn play_active_collection_track(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(collection) = self.active_collection().filter(|collection| {
            collection
                .tracks
                .get(index)
                .is_some_and(|track| self.can_play_song(track))
                && self.can_play_collection_row(collection)
        }) else {
            return;
        };
        if self
            .playing_collection
            .as_ref()
            .is_some_and(|(source, occurrence)| {
                source.id == collection.id && *occurrence == index && self.history_cursor.is_none()
            })
        {
            self.toggle_transport(cx);
        } else {
            let collection_id = collection.id.clone();
            self.play_collection_track(&collection_id, index, cx);
        }
    }

    pub(super) fn play_collection_track(
        &mut self,
        collection_id: &str,
        index: usize,
        cx: &mut Context<Self>,
    ) {
        let Some(collection) = self.library.collection(collection_id) else {
            return;
        };
        if !collection
            .tracks
            .get(index)
            .is_some_and(|track| self.can_play_song(track))
        {
            return;
        }
        let source = self.collection_source(collection);
        match self.app_settings().playback_behavior.track_click_behavior {
            TrackClickBehavior::ReplaceQueue => {
                let queue = collect_queue(self.track_playback(), &collection.tracks);
                self.play_collection_sequence(queue, source, Some(index), cx);
            }
            TrackClickBehavior::PlaySongOnly => {
                let track = QueuedTrack {
                    id: collection.tracks[index].id.clone(),
                    source_index: index,
                    placement: None,
                };
                self.play_queue(
                    vec![track],
                    Some(QueueSource::Collection(source)),
                    Some(index),
                    cx,
                );
            }
        }
    }

    pub fn play_track_by_id(&mut self, track_id: &str, cx: &mut Context<Self>) {
        if let Some(track) = self.library_track(track_id).cloned() {
            self.play_single_track(track, cx);
        }
    }

    pub(super) fn play_single_track(&mut self, track: Track, cx: &mut Context<Self>) {
        if !self.can_play_song(&track) {
            return;
        }
        let queue = collect_queue(self.track_playback(), std::iter::once(&track));
        self.queued_track_details.insert(track.id.clone(), track);
        self.play_queue(queue, None, Some(0), cx);
    }

    pub fn toggle_play_pause(&mut self, cx: &mut Context<Self>) {
        if self.playback_pending() {
            return;
        }
        if (self.queue_stopped
            || self.playback.finished
            || self.playback.current_track_id.is_none())
            && self.stations.broadcast_track().is_none()
            && self.step_queue(false, cx)
        {
            cx.notify();
            return;
        }
        if self.playback.current_track_id.is_some() {
            self.toggle_transport(cx);
        } else {
            self.play_collection(cx);
        }
    }

    pub(crate) fn library_track(&self, id: &str) -> Option<&Track> {
        self.library
            .track(id)
            .or_else(|| self.live.as_ref().and_then(|live| live.track(id)))
            .or_else(|| self.queued_track_details.get(id))
            .or_else(|| self.stations.track(id))
    }

    fn extend_playlist_queue(&mut self, id: &str, complete: bool, cx: &mut Context<Self>) {
        let Some(progress) = self.playlist_queue_progress else {
            return;
        };
        if self.queue_collection().is_none_or(|source| source.id != id) {
            return;
        }
        let Some(playlist) = self.library.collection(id) else {
            return;
        };
        let current = self
            .queue_index()
            .map(|index| self.playback_order[index].source_index);
        let start = self.upcoming_queue_start();
        let extended = append_playlist_page(
            self.track_playback(),
            Arc::make_mut(&mut self.playback_order),
            &playlist.tracks,
            self.playlist_queue_loaded,
            start,
        );
        if extended {
            self.playlist_queue_loaded = playlist.tracks.len();
        }
        if !extended || complete {
            self.playlist_queue_progress = None;
        }
        self.queue_cursor = current.and_then(|id| {
            self.playback_order
                .iter()
                .position(|entry| entry.source_index == id)
        });
        self.source_page_applied(progress, cx);
    }

    fn source_page_applied(&mut self, progress: PlaylistQueueProgress, cx: &mut Context<Self>) {
        self.prepare_playback_boundary();
        if progress == PlaylistQueueProgress::Waiting
            && (self.playback.finished || self.queue_stopped)
        {
            self.advance_after_track(cx);
        }
    }

    fn queue_index(&self) -> Option<usize> {
        self.queue_cursor
            .filter(|&index| index < self.playback_order.len())
    }

    fn start_queued_track(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(track) = self.playback_order.get(index) else {
            return;
        };
        let source = self
            .queue_collection()
            .filter(|_| track.placement.is_none())
            .cloned();
        self.start_queue_playback(
            track.id.clone(),
            track.source_index,
            source,
            QueuePlayback::Entry(self.queue_generation),
            cx,
        );
        self.refill_station_queue(index, false, cx);
    }

    pub(crate) fn play_queue_entry(
        &mut self,
        source_index: usize,
        track_id: &str,
        cx: &mut Context<Self>,
    ) {
        if self.playback_pending() {
            return;
        }
        if let Some(index) = self.playback_order[self.upcoming_queue_start()..]
            .iter()
            .position(|entry| entry.source_index == source_index && entry.id == track_id)
            .map(|index| self.upcoming_queue_start() + index)
        {
            self.start_queued_track(index, cx);
            cx.notify();
        }
    }

    fn next_queue_step(&self, repeat: RepeatMode) -> Option<queue::QueueStep> {
        let history_next = self.history_cursor.and_then(|index| {
            (index + 1..self.playback_history.len())
                .find(|&i| !self.skips_explicit() || !self.playback_history[i].track.explicit)
        });
        let repeat = if repeat == RepeatMode::All && self.stations.has_queue() {
            RepeatMode::Off
        } else {
            repeat
        };
        queue::plan_queue_step(
            &self.playback_order,
            self.upcoming_queue_start(),
            history_next,
            repeat,
            self.playlist_queue_progress.is_some(),
            |entry| !self.skips_song(&entry.id),
        )
    }

    fn step_queue(&mut self, wrap: bool, cx: &mut Context<Self>) -> bool {
        let repeat = if wrap {
            RepeatMode::All
        } else {
            RepeatMode::Off
        };
        self.apply_queue_step(self.next_queue_step(repeat), cx)
    }

    fn apply_queue_step(&mut self, step: Option<queue::QueueStep>, cx: &mut Context<Self>) -> bool {
        match step {
            Some(queue::QueueStep::RepeatCurrent) => self.restart_repeating_track(cx),
            Some(queue::QueueStep::History(index)) => self.play_history_entry(index, cx),
            Some(queue::QueueStep::Entry(index)) => self.start_queued_track(index, cx),
            Some(queue::QueueStep::Wrap(index)) => {
                let index = self.playback_order[..index]
                    .iter()
                    .filter(|entry| entry.placement.is_none())
                    .count();
                Arc::make_mut(&mut self.playback_order).retain(|entry| entry.placement.is_none());
                self.queue_cursor = None;
                self.start_queued_track(index, cx);
            }
            None => return false,
        }
        true
    }

    pub fn next_track(&mut self, cx: &mut Context<Self>) {
        if self.playback_pending() || self.stations.broadcast_track().is_some() {
            return;
        }
        self.skip_momentum
            .record(player::SkipDirection::Forward, std::time::Instant::now());
        if self.step_queue(self.playback.repeat == RepeatMode::All, cx) {
            self.record_transport_slide(Ordering::Greater);
            self.prefetch_upcoming_track();
        } else {
            self.stop_at_queue_end(cx);
            self.continue_after_queue(cx);
        }
        cx.notify();
    }

    pub fn prev_track(&mut self, cx: &mut Context<Self>) {
        if self.playback_pending() || self.stations.broadcast_track().is_some() {
            return;
        }
        if self
            .app_settings()
            .playback_behavior
            .previous_restarts_track
            && self.playback.position >= Duration::from_secs(3)
        {
            self.seek_to(Duration::ZERO, cx);
        } else if !self.app_settings().integrations.records_local_history()
            && self.history_cursor.is_none()
        {
            if let Some(index) = self.queue_index().and_then(|index| {
                (0..index)
                    .rev()
                    .find(|&i| !self.skips_song(&self.playback_order[i].id))
            }) {
                self.start_queued_track(index, cx);
                self.record_transport_slide(Ordering::Less);
            } else {
                self.seek_to(Duration::ZERO, cx);
            }
        } else if let Some(index) = self
            .history_cursor
            .or_else(|| {
                self.playback_history
                    .len()
                    .checked_sub(usize::from(!self.history_pending))
            })
            .and_then(|index| {
                (0..index)
                    .rev()
                    .find(|&i| !self.skips_explicit() || !self.playback_history[i].track.explicit)
            })
        {
            self.skip_momentum
                .record(player::SkipDirection::Backward, std::time::Instant::now());
            self.play_history_entry(index, cx);
            self.record_transport_slide(Ordering::Less);
        } else {
            self.seek_to(Duration::ZERO, cx);
        }
        cx.notify();
    }

    pub(crate) fn scroll_seek(&mut self, ratio: f32, cx: &mut Context<Self>) {
        if !self.can_seek() || self.scrub_active {
            return;
        }
        let position = self.playback.duration.mul_f32(ratio);
        if self.live.is_none() {
            self.seek_to(position, cx);
            return;
        }
        let track = self.playback.current_track_id.clone();
        self.seek_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(35))
                .await;
            let _ = this.update(cx, |app, cx| {
                app.seek_task = None;
                if app.playback.current_track_id == track && app.can_seek() {
                    app.seek_to(position, cx);
                }
            });
        }));
    }

    pub fn seek_to(&mut self, position: Duration, cx: &mut Context<Self>) {
        self.scrub_active = false;
        self.seek_task = None;
        if !self.can_seek() {
            cx.notify();
            return;
        }
        let position = position.min(self.playback.duration);
        if self.live.is_some() {
            self.send_player(PlayerCommand::Seek(position), cx);
            if self.live_player.is_some() {
                self.playback.position = position;
            }
        } else {
            self.playback.position = position;
            self.playback_sampled_at = std::time::Instant::now();
            self.playback_position_epoch = self.playback_position_epoch.wrapping_add(1);
        }
        cx.notify();
    }

    fn record_transport_slide(&mut self, direction: Ordering) {
        if !self.window_visible || self.theme.reduce_motion {
            return;
        }
        let steps = match direction {
            Ordering::Less => &mut self.transport_slide_steps[0],
            Ordering::Greater => &mut self.transport_slide_steps[1],
            Ordering::Equal => return,
        };
        *steps = steps.wrapping_add(1);
    }

    pub(crate) fn transport_slide_steps(&self) -> [u32; 2] {
        self.transport_slide_steps
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        if self.playlist_queue_progress.is_some() || self.stations.has_queue() {
            return;
        }
        self.playback.shuffle = !self.playback.shuffle;
        let start = self.upcoming_queue_start();
        shuffle_upcoming(
            &mut Arc::make_mut(&mut self.playback_order)[start..],
            &self.queue_pins,
            self.playback.shuffle,
        );
        self.prefetch_upcoming_track();
        cx.notify();
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        let repeat = match self.playback.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
        self.set_repeat(repeat, cx);
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        let volume = if self.playback.volume > 0 {
            0
        } else {
            self.last_nonzero_volume
        };
        self.set_volume(volume, cx);
    }

    pub fn toggle_companion(&mut self, tab: CompanionTab, cx: &mut Context<Self>) {
        if self.fullscreen_player.is_open() {
            self.toggle_fullscreen_companion(tab, cx);
            return;
        }
        if self.companion_open && self.companion_tab == tab {
            self.companion_open = false;
        } else {
            self.companion_open = true;
            self.companion_tab = tab;
            self.load_playing_lyrics(true, cx);
        }
        cx.notify();
    }

    pub fn toggle_appearance(&mut self, cx: &mut Context<Self>) {
        let mut next = self.app_settings().clone();
        next.appearance.theme_mode = match self.theme.mode {
            AppearanceMode::Dark => ThemePreference::Light,
            AppearanceMode::Light => ThemePreference::Dark,
        };
        self.update_app_settings(next, cx);
    }

    fn apply_app_settings(&mut self, previous: &AppSettings, cx: &mut Context<Self>) {
        let enabled = self.app_settings().lyrics.lrclib_enabled;
        if previous.lyrics.lrclib_enabled != enabled
            && let Some(live) = &mut self.live
        {
            live.set_lrclib_enabled(enabled);
            self.load_playing_lyrics(false, cx);
        }
        let behavior = &self.app_settings().playback_behavior;
        if previous.playback_behavior.crossfade_enabled != behavior.crossfade_enabled
            || previous.playback_behavior.crossfade_secs != behavior.crossfade_secs
        {
            self.prepare_playback_boundary();
        }
        if previous.library.default_sort != self.app_settings().library.default_sort
            || previous.library.group_compilations != self.app_settings().library.group_compilations
            || previous.library.ignore_leading_articles
                != self.app_settings().library.ignore_leading_articles
        {
            self.reorder_library(cx);
        }
        if previous.library.default_search_scope != self.app_settings().library.default_search_scope
        {
            self.reset_search_scope(cx);
        }
        let filter_changed =
            previous.general.explicit_content != self.general_settings().explicit_content;
        if filter_changed
            && self.skips_explicit()
            && self.playback.is_playing
            && self.current_track().is_some_and(|track| track.explicit)
        {
            self.stop_at_queue_end(cx);
        }
        if filter_changed
            || previous.playback_behavior.autoplay_similar
                != self.app_settings().playback_behavior.autoplay_similar
        {
            self.reset_autoplay(cx);
        }
        if previous.appearance != self.app_settings().appearance {
            self.apply_appearance(cx);
        }
        if previous.lyrics.default_companion_tab != self.app_settings().lyrics.default_companion_tab
        {
            match self.app_settings().lyrics.default_companion_tab {
                CompanionDefaultTab::Lyrics => self.companion_tab = CompanionTab::Lyrics,
                CompanionDefaultTab::Queue => self.companion_tab = CompanionTab::Queue,
                CompanionDefaultTab::RememberLast => {}
            }
            self.load_playing_lyrics(false, cx);
        }
        cx.notify();
    }

    fn apply_appearance(&mut self, cx: &mut Context<Self>) {
        let (_, palette) = self.active_backdrop_source();
        let appearance = &self.app_settings().appearance;
        let next = CortlandTheme::from_settings(appearance, self.system_appearance, palette);
        self.theme = next;
        cx.set_reduce_motion(next.reduce_motion);
        app_menu::style_in_window_menu(next, cx);
        self.restyle_search_inputs(cx);
    }

    fn apply_stage_palette(&mut self, palette: ArtworkPalette, cx: &mut Context<Self>) {
        self.theme = self.theme.with_palette(palette);
        self.restyle_search_inputs(cx);
    }

    fn restyle_search_inputs(&self, cx: &mut Context<Self>) {
        for input in [
            &self.search_input,
            &self.preferences.search_input,
            &self.library_pages.filter,
        ]
        .into_iter()
        .flatten()
        {
            input.update(cx, |input, cx| {
                input.set_editor_style(self.theme.search_input_style());
                cx.notify();
            });
        }
    }

    fn update_system_appearance(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.system_appearance = AppearanceMode::from_window(window.appearance());
        if self.app_settings().appearance.theme_mode == ThemePreference::System
            && self.system_appearance != self.theme.mode
        {
            self.apply_appearance(cx);
            cx.notify();
        }
    }

    pub(crate) fn focus_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_item_menu(window, cx);
        self.sidebar_expanded = true;
        self.search_preview_open = true;
        self.search_input()
            .update(cx, |input, cx| input.focus(window, cx));
        cx.notify();
    }

    pub(crate) fn search_query(&self) -> &str {
        &self.search_query
    }

    pub(crate) fn search_preview_open(&self) -> bool {
        self.search_preview_open
    }

    pub(crate) fn dismiss_search_preview(&mut self, cx: &mut Context<Self>) {
        if self.search_preview_open {
            self.cancel_artwork_intent();
            self.search_preview_open = false;
            // A suggestion can submit this same query during the activation.
            // Wait for navigation before deciding which request to cancel.
            let app = cx.weak_entity();
            cx.defer(move |cx| {
                let _ = app.update(cx, |app, _| {
                    if !app.search_preview_open {
                        app.cancel_search_preview();
                    }
                });
            });
            cx.notify();
        }
    }

    pub fn open_music_link(
        &mut self,
        link: cortland_core::MusicLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_live() {
            self.submit_search(&link.canonical_url(), window, cx);
        } else {
            self.playback_error = Some(crate::labels::CONNECT_LINK.text().into());
            cx.notify();
        }
    }

    pub(crate) fn submit_search(
        &mut self,
        query: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let query = query.trim();
        if query.is_empty() {
            return;
        }
        if self.is_live()
            && let Some(link) = cortland_core::MusicLink::parse(query)
            && !matches!(link, cortland_core::MusicLink::Song(_))
        {
            use cortland_core::MusicLink;
            self.dismiss_search_preview(cx);
            self.focus_handle.focus(window, cx);
            self.search_input()
                .update(cx, |input, cx| input.replace_all("", window, cx));
            match link {
                MusicLink::Artist(id) => self.select_artist(&id, cx),
                MusicLink::Album {
                    id,
                    song: Some(song),
                } => {
                    self.open_collection_at_track(
                        &id,
                        TrackJump {
                            id: song.clone(),
                            isrc: None,
                            source_index: None,
                        },
                        cx,
                    );
                    let album = id.clone();
                    self.with_collection_loaded(&id, cx, move |app, result, cx| {
                        if app.stage_view != StageView::Collection
                            || app.active_collection_id != album
                        {
                            return;
                        }
                        let missing = match result {
                            Err(cortland_core::CoreError::NotFound(_)) => true,
                            Ok(()) => app.library.collection(&album).is_some_and(|collection| {
                                !collection.tracks.iter().any(|track| track.id == song)
                            }),
                            _ => false,
                        };
                        if missing {
                            app.navigate_with_query(
                                Destination {
                                    stage: StageView::Search,
                                    ..app.destination()
                                },
                                Some(MusicLink::Song(song).canonical_url().into()),
                                cx,
                            );
                        }
                    });
                }
                MusicLink::Album { id, .. } | MusicLink::Playlist(id) => {
                    self.select_collection(&id, cx)
                }
                MusicLink::Station(_) | MusicLink::MusicVideo(_) => {
                    self.confirm_linked_media(link, window, cx)
                }
                MusicLink::Song(_) => unreachable!(),
            }
            return;
        }
        let canonical = cortland_core::MusicLink::parse(query).map(|link| link.canonical_url());
        let query = canonical.as_deref().unwrap_or(query);
        if !self.private_session() {
            remember_search(&mut self.recent_searches, query);
        }
        self.search_input().update(cx, |input, cx| {
            if input.value().as_ref() != query {
                input.set_value(query.to_owned(), window, cx);
            }
        });
        self.dismiss_search_preview(cx);
        self.focus_handle.focus(window, cx);
        if self.stage_view == StageView::Search && self.search_query.as_ref() == query {
            self.load_search(query.to_owned(), cx);
        } else {
            self.navigate_with_query(
                Destination {
                    stage: StageView::Search,
                    ..self.destination()
                },
                Some(query.into()),
                cx,
            );
        }
        cx.notify();
        let app = cx.weak_entity();
        window.defer(cx, move |_, cx| {
            let _ = app.update(cx, |_, cx| cx.notify());
        });
    }

    pub(crate) fn clear_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input()
            .update(cx, |input, cx| input.replace_all("", window, cx));
        self.focus_search(window, cx);
    }

    fn initialize_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.system_appearance = AppearanceMode::from_window(window.appearance());
        let (_, palette) = self.active_backdrop_source();
        self.theme = CortlandTheme::from_settings(
            &self.app_settings().appearance,
            self.system_appearance,
            palette,
        );
        cx.set_reduce_motion(self.theme.reduce_motion);
        app_menu::style_in_window_menu(self.theme, cx);
        cx.observe_window_appearance(window, Self::update_system_appearance)
            .detach();
        let theme = self.theme;
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx)
                .placeholder(crate::labels::SEARCH.text())
                .default_value(self.search_query.clone());
            input.set_editor_style(theme.search_input_style());
            input.set_accessibility(
                InputAccessibility::new(Some(Role::SearchInput))
                    .with_label(Some(crate::labels::SEARCH_MUSIC.text().into())),
            );
            input
        });
        let input_focus = input.read(cx).focus_handle(cx);
        cx.on_focus_in(&input_focus, window, |this, _, cx| {
            this.sidebar_expanded = true;
            this.search_preview_open = true;
            let term = this.search_input().read(cx).value().to_string();
            if !term.trim().is_empty() {
                this.debounce_search(term, cx);
            }
            cx.notify();
        })
        .detach();
        cx.on_blur(&input_focus, window, |_, _, cx| cx.notify())
            .detach();
        cx.subscribe_in(
            &input,
            window,
            |this, input, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.search_preview_open = input.read(cx).focus_handle(cx).is_focused(window);
                    if this.search_preview_open {
                        this.debounce_search(input.read(cx).value().to_string(), cx);
                    }
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    let query = input.read(cx).value();
                    this.submit_search(&query, window, cx);
                }
                _ => {}
            },
        )
        .detach();
        self.search_input = Some(input);
    }

    fn start_track(&mut self, track: &Track) {
        self.ad_hoc_playing_track = None;
        self.playback.current_track_id = Some(track.id.clone());
        self.playback.is_playing = true;
        self.restart_track_position();
        self.playback.duration = track.duration;
        self.playback.active_quality = track.qualities.first().copied();
    }

    fn restart_track_position(&mut self) {
        self.playback.finished = false;
        self.playback.position = Duration::ZERO;
        self.playback_sampled_at = std::time::Instant::now();
        self.playback_position_epoch = self.playback_position_epoch.wrapping_add(1);
        self.scrub_epoch.set(self.scrub_epoch.get().wrapping_add(1));
    }

    fn advance_playback(&mut self, delta: Duration, cx: &mut Context<Self>) {
        if self.playback.duration.is_zero() {
            return;
        }
        let next = self.playback.position + delta;
        if next >= self.playback.duration {
            self.playback.position = self.playback.duration;
            self.playback.is_playing = false;
            self.playback.finished = true;
            self.advance_after_track(cx);
        } else {
            self.playback.position = next;
        }
    }

    /// The scrub slider and the value it should adopt from playback, if it is behind.
    pub(crate) fn scrub_slider_update(&self, cx: &App) -> Option<(Entity<SliderState>, f32)> {
        let target_ratio = if self.playback.duration.is_zero() {
            0.0
        } else {
            (self.playback.position.as_secs_f32() / self.playback.duration.as_secs_f32())
                .clamp(0.0, 1.0)
        };
        let current_ratio = match self.scrub_slider.read(cx).value() {
            SliderValue::Single(v) => v,
            SliderValue::Range(_, end) => end,
        };
        // Slider release reads the current value, so let user input own it until commit.
        (!self.scrub_active && self.seek_task.is_none() && current_ratio != target_ratio)
            .then(|| (self.scrub_slider.clone(), target_ratio))
    }

    fn sync_sliders(&self, window: &mut Window, cx: &mut Context<Self>) {
        let target_vol = f32::from(self.playback.volume);
        let current_vol = match self.volume_slider.read(cx).value() {
            SliderValue::Single(v) => v,
            SliderValue::Range(_, end) => end,
        };
        if (current_vol - target_vol).abs() >= 1.0 {
            self.volume_slider
                .update(cx, |state, cx| state.set_value(target_vol, window, cx));
        }
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        if self.handle_item_menu_key(event, window, cx) {
            return;
        }

        if self.playlist_editor.is_open() {
            return;
        }

        if self.settings_open() {
            if key == "escape" {
                self.close_settings(window, cx);
            }
            return;
        }

        if let Some(input) = &self.library_pages.filter
            && input.read(cx).focus_handle(cx).is_focused(window)
        {
            if key == "escape" {
                input.update(cx, |field, cx| field.replace_all("", window, cx));
                self.focus_handle.focus(window, cx);
                cx.stop_propagation();
            }
            return;
        }

        if key == "escape" {
            if self.cancel_song_drag(window, cx) {
            } else if self.fullscreen_player.is_open() {
                self.toggle_fullscreen_player(window, cx);
            } else if self.artist_bio_open {
                self.close_artist_bio(cx);
            } else if self.notes_expanded {
                self.close_notes(cx);
            } else if self.search_preview_open {
                self.dismiss_search_preview(cx);
                self.focus_handle.focus(window, cx);
            } else if self.has_song_selection() {
                self.clear_song_selection();
                self.focus_handle.focus(window, cx);
                cx.notify();
            } else {
                self.focus_handle.focus(window, cx);
                if self.stage_view.is_search() {
                    self.navigate_back(window, cx);
                }
            }
            return;
        }

        if self
            .search_input()
            .read(cx)
            .focus_handle(cx)
            .is_focused(window)
        {
            return;
        }

        if self.handle_selection_key(event, window, cx) {
            return;
        }
        self.handle_playback_key(event, window, cx);
    }

    fn handle_playback_key(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        use cortland_core::Shortcut::*;
        let Some(key) = settings::shortcut_key(&event.keystroke) else {
            return;
        };
        let Some(action) = self.app_settings().keybindings.action(&key) else {
            return;
        };
        cx.stop_propagation();
        if event.is_held && !matches!(action, SeekBack | SeekForward | VolumeDown | VolumeUp) {
            return;
        }
        match action {
            SeekBack | SeekForward => self.step_seek(action == SeekForward, cx),
            VolumeDown | VolumeUp => self.step_volume(action == VolumeUp, cx),
            PlayPause => self.toggle_play_pause(cx),
            Mute => self.toggle_mute(cx),
            // Follow the same window-local actions as the View menu.
            Lyrics => window.dispatch_action(Box::new(app_menu::Lyrics), cx),
            Queue => window.dispatch_action(Box::new(app_menu::Queue), cx),
            Shuffle => self.toggle_shuffle(cx),
            Repeat => self.cycle_repeat(cx),
            Appearance => self.toggle_appearance(cx),
        }
    }
}

fn neutral_backdrop(theme: CortlandTheme) -> BackdropAsset {
    static DARK: OnceLock<BackdropAsset> = OnceLock::new();
    static LIGHT: OnceLock<BackdropAsset> = OnceLock::new();
    let cache = match theme.mode {
        AppearanceMode::Dark => &DARK,
        AppearanceMode::Light => &LIGHT,
    };
    cache
        .get_or_init(|| {
            let color = theme.background;
            let Rgba { r, g, b, .. } = color.to_rgb();
            let waveform = theme.text_secondary;
            BackdropAsset {
                id: BackdropAsset::color_field_id(1, 1, &[[r, g, b]]),
                width: 1,
                height: 1,
                rgb: Arc::new(vec![[r, g, b]]),
                gradient_top: color,
                gradient_bottom: color,
                artwork_tones: [color; 2],
                waveform_gradient: [(waveform, waveform); 6],
            }
        })
        .clone()
}

fn stable_backdrop_id(collection_id: &str, mode: AppearanceMode, field_id: u64) -> u64 {
    use std::{
        collections::hash_map::DefaultHasher,
        hash::{Hash, Hasher},
    };
    let mut hasher = DefaultHasher::new();
    collection_id.hash(&mut hasher);
    mode.hash(&mut hasher);
    field_id.hash(&mut hasher);
    hasher.finish()
}

struct AmbientGradient {
    artwork_field: bool,
    from: [Hsla; 2],
    target: [Hsla; 2],
    displayed: [Hsla; 2],
    position: f32,
    from_position: f32,
    epoch: u64,
}

impl AmbientGradient {
    fn new(stops: [Hsla; 2]) -> Self {
        Self {
            artwork_field: false,
            from: stops,
            target: stops,
            displayed: stops,
            position: 0.,
            from_position: 0.,
            epoch: 0,
        }
    }

    fn retarget(&mut self, stops: [Hsla; 2]) {
        if stops != self.target {
            // An artwork update can interrupt navigation while its backdrop is still fading.
            self.from = self.displayed;
            self.from_position = self.position;
            self.target = stops;
            self.epoch += 1;
        }
    }

    fn sample(&mut self, position: f32) -> [Hsla; 2] {
        let position = position.max(self.position).min(self.epoch as f32);
        self.position = position;
        let progress = if self.epoch == 0 {
            1.
        } else {
            ((position - self.from_position) / (self.epoch as f32 - self.from_position))
                .clamp(0., 1.)
        };
        self.displayed =
            std::array::from_fn(|i| self.from[i].blend(self.target[i].alpha(progress)));
        self.displayed
    }
}

#[cfg(test)]
mod ambient_gradient_tests {
    use super::AmbientGradient;
    use gpui_kit::hsla;

    #[test]
    fn a_late_backdrop_starts_at_the_colors_already_on_screen() {
        let old = [hsla(0., 0., 0.1, 1.); 2];
        let placeholder = [hsla(0., 0., 0.7, 1.); 2];
        let artwork = [hsla(0., 0., 0.4, 1.); 2];
        let mut gradient = AmbientGradient::new(old);
        gradient.retarget(placeholder);
        let in_flight = gradient.sample(0.5);
        assert_ne!(in_flight, placeholder);
        gradient.retarget(artwork);
        assert_eq!(gradient.sample(0.5), in_flight);
        assert_eq!(gradient.sample(2.), artwork);
        assert_eq!(gradient.sample(1.9), artwork);
    }
}

impl Render for CortlandApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.tooltips.bind_window(window, cx);
        self.begin_drag_scroll_frame();
        self.sync_fullscreen_player(window, cx);
        self.begin_stage_artwork_draw(window, cx);
        self.sync_sliders(window, cx);
        let first_render = self.search_input.is_none();
        if self
            .live
            .as_mut()
            .is_some_and(|live| live.set_artwork_scale(window.scale_factor()))
            || first_render && (self.is_live() || self.stage_view == StageView::Collection)
        {
            let app = cx.weak_entity();
            window.defer(cx, move |_, cx| {
                let _ = app.update(cx, |app, cx| {
                    app.load_current_stage(cx);
                    app.load_playing_artwork(cx);
                });
            });
        }
        if first_render {
            self.window_visible = window.is_visible();
            let app = cx.weak_entity();
            window
                .observe_window_visibility(move |visibility, _, cx| {
                    let _ = app.update(cx, |app, _| {
                        app.window_visible = visibility.is_visible();
                    });
                })
                .detach();
            self.initialize_search(window, cx);
            // Keys reach the app only through a focused element. Reclaim focus when the
            // one that had it, such as a button that cleared its own list, goes away.
            cx.on_focus_lost(window, |app, window, cx| app.focus_handle.focus(window, cx))
                .detach();
            let focus = self.focus_handle.clone();
            window.defer(cx, move |window, cx| {
                if window.focused(cx).is_none() {
                    focus.focus(window, cx);
                }
            });
        }
        self.sidebar_expansion = spring(
            "sidebar-expansion",
            if self.sidebar_expanded { 1.0_f32 } else { 0.0 },
            Spring::new(Duration::from_millis(250))
                .with_travel(!self.theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        self.companion_expansion = companion_expansion(self, window, cx);
        let stage_progress = spring(
            "stage-navigation",
            self.navigation_epoch as f32,
            Spring::new(Duration::from_millis(220)).with_travel(!self.theme.reduce_motion),
            window,
            cx,
        );
        let stage_opacity =
            0.45 + 0.55 * (stage_progress - (self.navigation_epoch as f32 - 1.0)).clamp(0.0, 1.0);

        let theme = self.theme;
        let fullscreen = self.fullscreen_player.is_open();
        let artist_scene = (!fullscreen && self.stage_view == StageView::Artist)
            .then(|| ArtistScene::prepare(self, window, cx))
            .flatten();
        let target = if let Some(scene) = &artist_scene {
            theme.fullscreen_ambient(scene.still.backdrop.tones)
        } else {
            self.ambient_stops(self.app_settings().appearance.ambient_backdrop)
                .into()
        };
        let gradient = self
            .ambient_gradient
            .get_or_insert_with(|| AmbientGradient::new(target));
        gradient.retarget(target);
        let progress = spring(
            "ambient-backdrop",
            gradient.epoch as f32,
            BACKDROP_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let stops = gradient.sample(progress);
        // Video already has a presentation clock. Retargeting the navigation spring
        // every frame would lag behind the visible artwork.
        if let Some(scene) = &artist_scene {
            gradient.displayed = scene.blend_motion(stops, theme);
        }
        gradient.artwork_field = artist_scene.is_some();

        let scene_opacity = self.fullscreen_scene_opacity(window, cx);
        let (scene, protected_bounds) = if fullscreen {
            let (scene, companion) = self.render_fullscreen_player(window, cx);
            (scene, [companion, None])
        } else {
            self.render_browsing_scene(artist_scene, stage_opacity, window, cx)
        };
        let root = div()
            .id("cortland-root")
            .font(ui_font())
            .track_focus(&self.focus_handle)
            // Focused buttons arm on key-down and click on key-up.
            .capture_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                if app.record_shortcut(event, cx) {
                    window.prevent_default();
                    return;
                }
                if event.keystroke.key == "space"
                    && !app_menu::menu_has_focus(window)
                    && !gpui_kit::base::GlobalState::is_in_deferred_context(cx)
                {
                    app.handle_key_down(event, window, cx);
                }
            }))
            .on_key_down(cx.listener(|app, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key != "space"
                    && !app_menu::menu_has_focus(window)
                    && !gpui_kit::base::GlobalState::is_in_deferred_context(cx)
                {
                    app.handle_key_down(event, window, cx);
                }
            }))
            .on_scroll(cx.listener(|app, _, _, _| app.cancel_artwork_intent()))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .text_color(theme.text_primary);
        let inset = self.app_menu_inset(window);
        let root = self
            .menu_actions(root, cx)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(scene_opacity)
                    .child(scene),
            )
            .child(self.tooltips.overlay.clone())
            .children(
                self.render_settings(window, cx)
                    .map(|sheet| sheet.when(inset > Pixels::ZERO, |sheet| sheet.pt(inset))),
            )
            .children(render_item_menu(self, &protected_bounds, window, cx))
            .children(playlist_editor::render(self, cx))
            .child(song_drag::song_drag_events(cx.weak_entity()));
        root.when(inset > Pixels::ZERO, |root| {
            app_menu::with_app_menu(root, self, window, cx)
        })
    }
}

impl CortlandApp {
    fn render_browsing_scene(
        &mut self,
        artist_scene: Option<ArtistScene>,
        stage_opacity: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (Div, [Option<Bounds<Pixels>>; 2]) {
        let menu_inset = self.app_menu_inset(window);
        self.scroll_during_drag(
            &self.stage_scroll,
            Edges {
                top: menu_inset + STAGE_SCROLL_TOP,
                bottom: crate::theme::DOCK_HEIGHT,
                ..Edges::default()
            },
        );
        // Dropping on the page around the rows adds to the end of an open playlist.
        let page_drop = (self.stage_view == StageView::Collection)
            .then(|| SongDropTarget::Playlist(self.active_collection_id.clone()));
        let page_highlight = page_drop
            .as_ref()
            .and_then(|target| drop_highlight(self, "stage-drop", target, rems(0.75), window, cx));
        let page_drop = page_drop
            .map(|target| song_drop_zone(div().absolute().inset_0(), target, cx.weak_entity()));
        let (companion, companion_bounds) = render_companion_with_bounds(self, window, cx);
        let stage_right =
            companion_bounds.map_or(window.viewport_size().width, |bounds| bounds.left());
        let (dock, dock_bounds) =
            render_now_playing_dock_with_bounds(self, stage_right, window, cx);
        let scene = div().relative().size_full()
            .child(div().absolute().inset_0().size_full().bg(self.displayed_ambient_stops().background()))
            // Flush sidebar + center stage + spring-animated lyrics companion
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .child(render_sidebar(self, window, cx))
                    .child(
                        div().flex_1().min_w_0().h_full().pt(menu_inset).child(
                        div()
                            .relative()
                            .size_full()
                            .overflow_hidden()
                            .flex()
                            .children(page_drop)
                            .child(div().size_full().flex().opacity(stage_opacity).child(match self.stage_view {
                                StageView::Collection => render_collection_stage(self, &self.active_collection_id, window, cx),
                                StageView::Discovery(page) => self.render_discovery(page, window, cx),
                                StageView::Library(section) => library_pages::render(self, section, window, cx),
                                StageView::AllPlaylists | StageView::FavoriteSongs | StageView::PlaylistFolder => self.render_playlist_page(window, cx),
                                _ if !self.stage_ready() => self.render_catalog_status(window, cx),
                                StageView::Artist => render_artist_stage(self, artist_scene, window, cx).into_any_element(),
                                StageView::TopSongs | StageView::UpcomingConcerts | StageView::Albums | StageView::SinglesAndEps
                                | StageView::FeaturedAlbums | StageView::LiveAlbums | StageView::CompilationAlbums
                                | StageView::AppearsOn | StageView::SimilarArtists | StageView::FeaturedPlaylists
                                | StageView::TopMusicVideos | StageView::FeaturedMusicVideos => render_artist_section(self, window, cx),
                                StageView::Search | StageView::SearchSection(_) => render_search_results(self, window, cx),
                            }))
                            .children(page_highlight.map(|ring| ring.m_2()))
                            .child(render_toolbar(self, window, cx))
                            .child(dock)
                            .children(self.render_song_action_bar(window, cx))
                            .children(self.render_playback_error(window, cx)),
                        ),
                    )
                    .child(companion),
            )
            .child(render_search_preview(self, window, cx))
            // Floating Liquid Glass editorial notes & artist bio sheet overlays
            .child(render_editorial_sheet(self, window, cx))
            .child(render_artist_bio_sheet(self, window, cx));
        (scene, [companion_bounds, Some(dock_bounds)])
    }
}

#[cfg(test)]
mod queue_tests {
    use super::{QueuedTrack, TrackJump, append_playlist_tracks, reorder_playback, sample_library};

    #[test]
    fn recent_searches_are_bounded_deduplicated_and_exclude_links() {
        let mut recent = Vec::new();
        for n in 0..10 {
            super::remember_search(&mut recent, &format!("Artist {n}"));
        }
        super::remember_search(&mut recent, "  artist 3 ");
        super::remember_search(
            &mut recent,
            "https://music.apple.com/us/song/42?token=example",
        );
        assert_eq!(recent.len(), 8);
        assert_eq!(recent[0], "artist 3");
        assert_eq!(recent[1], "Artist 9");
        assert_eq!(recent[7], "Artist 2");
        assert!(!recent.iter().any(|item| item == "Artist 3"));
    }

    #[test]
    fn uploads_only_keeps_occurrences_across_catalog_only_pages() {
        let library = sample_library();
        let song = library.collections()[0].tracks[0].clone();
        let mut upload = song.clone();
        upload.id = "i.myUpload".into();
        upload.cloud_upload = true;
        let mut unavailable = upload.clone();
        unavailable.unavailable = true;
        let mut invalid = upload.clone();
        invalid.id = "i.invalid/id".into();
        let mut unmatched = upload.clone();
        unmatched.cloud_upload = false;
        let tracks = [
            song.clone(),
            upload.clone(),
            song.clone(),
            unavailable,
            invalid,
            unmatched,
            upload,
        ];
        assert!(super::collect_queue(super::TrackPlayback::Unavailable, &tracks).is_empty());
        let scope = super::TrackPlayback::UploadsOnly;
        let mut queue = super::collect_queue(scope, &tracks[..2]);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].source_index, 1);
        assert!(super::append_playlist_page(
            scope,
            &mut queue,
            &tracks[..6],
            2,
            1
        ));
        assert_eq!(queue.len(), 1);
        assert!(super::append_playlist_page(
            scope, &mut queue, &tracks, 6, 1
        ));
        assert_eq!(queue.len(), 2);
        assert_eq!(queue[1].source_index, 6);
        assert_eq!(queue[0].id, queue[1].id);
        assert_eq!(reorder_playback(&mut queue, true, Some(6)), Some(0));
        assert_eq!(queue[0].source_index, 6);
        assert!(super::TrackPlayback::Standard.allows(&song));
        assert!(!scope.allows(&song));
    }

    #[test]
    fn disabled_rows_preserve_source_indices_through_paging_and_shuffle() {
        let library = sample_library();
        let mut list = library.collections()[0].clone();
        list.tracks.truncate(3);
        list.tracks[0].unavailable = true;
        list.tracks[2].id = "i.local".into();
        let mut queue = super::collect_queue(super::TrackPlayback::Standard, &list.tracks);
        assert_eq!(queue.len(), 1);
        assert_eq!(queue[0].source_index, 1);
        list.tracks.push(list.tracks[1].clone());
        assert!(super::append_playlist_page(
            super::TrackPlayback::Standard,
            &mut queue,
            &list.tracks,
            3,
            1
        ));
        assert_eq!(queue[1].source_index, 3);
        assert_eq!(reorder_playback(&mut queue, true, Some(3)), Some(0));
        assert_eq!(queue[0].source_index, 3);
        assert_eq!(reorder_playback(&mut queue, false, Some(3)), Some(1));
        list.tracks
            .iter_mut()
            .for_each(|track| track.unavailable = true);
        assert!(!list.has_playable_tracks());
        assert!(super::collect_queue(super::TrackPlayback::Standard, &list.tracks).is_empty());
    }

    #[test]
    fn playlist_pagination_does_not_reinsert_removed_tail_occurrences() {
        let library = sample_library();
        let tracks = &library.collections()[0].tracks[..3];
        let mut queue = super::collect_queue(super::TrackPlayback::Standard, tracks.iter().take(1));
        assert!(super::append_playlist_page(
            super::TrackPlayback::Standard,
            &mut queue,
            tracks,
            2,
            1
        ));
        assert_eq!(
            queue
                .iter()
                .map(|entry| entry.source_index)
                .collect::<Vec<_>>(),
            [0, 2]
        );
    }

    #[test]
    fn later_playlist_pages_append_once_and_keep_duplicate_occurrences() {
        let sample = sample_library();
        let first = sample.collections()[0].tracks[0].clone();
        let second = sample.collections()[0].tracks[1].clone();
        let mut queue = vec![QueuedTrack {
            id: first.id.clone(),
            source_index: 0,
            placement: None,
        }];
        let page = [first.clone(), second.clone(), first.clone()];
        assert!(append_playlist_tracks(&mut queue, &page));
        assert!(append_playlist_tracks(&mut queue, &page));
        assert_eq!(
            queue
                .iter()
                .map(|track| (track.id.as_str(), track.source_index))
                .collect::<Vec<_>>(),
            [
                (first.id.as_str(), 0),
                (second.id.as_str(), 1),
                (first.id.as_str(), 2)
            ],
        );
        assert!(!append_playlist_tracks(
            &mut queue,
            &[second, first.clone(), first]
        ));
        assert_eq!(queue.len(), 3);
    }

    #[test]
    fn later_playlist_pages_keep_a_manually_reordered_prefix() {
        let sample = sample_library();
        let tracks = &sample.collections()[0].tracks[..3];
        let mut queue = Vec::new();
        assert!(append_playlist_tracks(&mut queue, &tracks[..2]));
        queue.swap(0, 1);

        assert!(append_playlist_tracks(&mut queue, tracks));
        let ordered: Vec<_> = queue.iter().map(|entry| entry.source_index).collect();
        assert_eq!(ordered, [1, 0, 2]);
    }

    #[test]
    fn playlist_pagination_keeps_manual_queue_entries_in_their_requested_positions() {
        use super::QueuePlacement;

        let sample = sample_library();
        let tracks = &sample.collections()[0].tracks[..3];
        let mut queue = Vec::new();
        assert!(append_playlist_tracks(&mut queue, &tracks[..1]));
        queue.extend([
            QueuedTrack {
                id: tracks[0].id.clone(),
                source_index: usize::MAX,
                placement: Some(QueuePlacement::Next),
            },
            QueuedTrack {
                id: tracks[0].id.clone(),
                source_index: usize::MAX - 2,
                placement: Some(QueuePlacement::AfterSource),
            },
            QueuedTrack {
                id: tracks[0].id.clone(),
                source_index: usize::MAX - 1,
                placement: Some(QueuePlacement::Last),
            },
        ]);

        assert!(append_playlist_tracks(&mut queue, tracks));
        assert!(append_playlist_tracks(&mut queue, tracks));
        assert_eq!(
            queue
                .iter()
                .map(|entry| entry.source_index)
                .collect::<Vec<_>>(),
            [0, usize::MAX, 1, 2, usize::MAX - 2, usize::MAX - 1],
        );
        assert_eq!(
            reorder_playback(&mut queue, false, Some(usize::MAX)),
            Some(1)
        );
    }

    #[test]
    fn song_jump_prefers_the_played_playlist_occurrence_then_the_recording() {
        let mut song = sample_library().collections()[0].tracks[0].clone();
        song.isrc = Some("USAAA2600001".into());
        let mut alternate = song.clone();
        alternate.id = "alternate-release".into();
        let jump = TrackJump {
            id: song.id.clone(),
            isrc: song.isrc.clone(),
            source_index: Some(2),
        };

        assert_eq!(
            jump.index_in(&[song.clone(), alternate.clone(), song]),
            Some(2)
        );
        assert_eq!(jump.index_in(&[alternate]), Some(0));
    }

    #[test]
    fn playlist_shuffle_keeps_the_current_occurrence_and_restores_source_order() {
        let mut queue = ["repeat", "other", "repeat"]
            .into_iter()
            .enumerate()
            .map(|(source_index, id)| QueuedTrack {
                id: id.to_owned(),
                source_index,
                placement: None,
            })
            .collect::<Vec<_>>();

        assert_eq!(reorder_playback(&mut queue, true, Some(2)), Some(0));
        assert_eq!(queue[0].source_index, 2);
        assert_eq!(reorder_playback(&mut queue, false, Some(2)), Some(2));
        assert_eq!(
            queue
                .iter()
                .map(|track| track.id.as_str())
                .collect::<Vec<_>>(),
            ["repeat", "other", "repeat"]
        );
        assert_eq!(queue[2].source_index, 2);
    }
    #[test]
    fn single_song_queue_preserves_its_playlist_position() {
        let mut queue = [QueuedTrack {
            id: "song".to_owned(),
            source_index: 5,
            placement: None,
        }];

        assert_eq!(reorder_playback(&mut queue, true, Some(5)), Some(0));
        assert_eq!(reorder_playback(&mut queue, false, Some(5)), Some(0));
        assert_eq!(queue[0].source_index, 5);
    }
}
