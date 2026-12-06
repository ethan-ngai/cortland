use crate::{
    artwork::{
        BackdropAsset, generate_ambient_backdrop, load_artist_portrait_hero, load_cover_image,
    },
    components::{
        lyrics_panel::{CompanionTab, render_companion_panel},
        now_playing_dock::render_now_playing_dock,
        sidebar::{SidebarNav, render_sidebar},
    },
    theme::{AppearanceMode, CortlandTheme, ui_font},
    views::{
        artist::{render_artist_bio_sheet, render_artist_stage},
        collection::{render_collection_stage, render_editorial_sheet},
    },
};
use cortland_core::{
    Artist, ArtistTopSong, ArtworkPalette, AudioQuality, Collection, LyricLine, PlaybackState,
    RepeatMode, SampleLibrary, Track, sample_library,
};
use gpui_kit::{
    base::{
        Spring,
        slider::{SliderEvent, SliderState, SliderValue},
        spring,
    },
    prelude::FluentBuilder as _,
    *,
};
use std::{
    collections::{HashMap, HashSet},
    sync::Arc,
    time::Duration,
};

const BACKDROP_SPRING: Spring = Spring::new(Duration::from_millis(520)).with_damping(0.96);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StageView {
    Collection,
    Artist,
}

pub struct CortlandApp {
    library: SampleLibrary,
    cover_cache: HashMap<String, Arc<Image>>,
    artist_portrait_cache: HashMap<String, Arc<Image>>,
    backdrop_cache: HashMap<(String, AppearanceMode), BackdropAsset>,
    previous_backdrop: Option<(Hsla, Hsla)>,
    backdrop_epoch: u64,
    stage_view: StageView,
    active_collection_id: String,
    active_artist_id: String,
    active_nav: SidebarNav,
    pins_expanded: bool,
    companion_open: bool,
    companion_tab: CompanionTab,
    notes_expanded: bool,
    artist_bio_open: bool,
    artist_top_songs_page: usize,
    search_query: String,
    search_focused: bool,
    saved_collections: HashSet<String>,
    favorite_tracks: HashSet<String>,
    favorite_artists: HashSet<String>,
    ad_hoc_playing_track: Option<Track>,
    ad_hoc_playing_cover_id: Option<String>,
    playback: PlaybackState,
    last_nonzero_volume: u8,
    scrub_slider: Entity<SliderState>,
    volume_slider: Entity<SliderState>,
    theme: CortlandTheme,
    focus_handle: FocusHandle,
}

impl CortlandApp {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let library = sample_library();
        let default_collection = library.default_collection().clone();
        let initial_track = default_collection
            .tracks
            .iter()
            .find(|t| t.id == "angel-9")
            .or_else(|| default_collection.tracks.first())
            .cloned();

        let (track_id, duration) = initial_track
            .as_ref()
            .map_or((None, Duration::ZERO), |t| (Some(t.id.clone()), t.duration));
        let initial_quality = default_collection.qualities.first().copied();
        let initial_position = Duration::from_secs(7);
        let initial_ratio = if duration.is_zero() {
            0.0
        } else {
            (initial_position.as_secs_f32() / duration.as_secs_f32()).clamp(0.0, 1.0)
        };

        let mut cover_cache = HashMap::with_capacity(library.collections.len() + 8);
        for collection in &library.collections {
            cover_cache.insert(
                collection.id.clone(),
                load_cover_image(&collection.id, collection.palette),
            );
        }
        let mut artist_portrait_cache = HashMap::with_capacity(library.artists.len());
        for artist in &library.artists {
            cover_cache
                .entry(artist.portrait_id.clone())
                .or_insert_with(|| load_cover_image(&artist.portrait_id, artist.palette));
            if let Some(hero) = load_artist_portrait_hero(&artist.portrait_id) {
                artist_portrait_cache.insert(artist.portrait_id.clone(), hero);
            }
            for album in &artist.albums {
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
        let default_artist_id = library.default_artist().id.clone();

        let mut backdrop_cache = HashMap::new();
        backdrop_cache.insert(
            (default_collection.id.clone(), AppearanceMode::Dark),
            generate_ambient_backdrop(&default_collection.id, default_collection.palette, true),
        );

        let mut saved_collections = HashSet::new();
        saved_collections.insert(default_collection.id.clone());

        let mut favorite_tracks = HashSet::new();
        favorite_tracks.insert("angel-1".into());
        favorite_tracks.insert("angel-12".into());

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
            let (SliderEvent::Change(val) | SliderEvent::Release(val)) = event;
            let ratio = match *val {
                SliderValue::Single(v) => v,
                SliderValue::Range(_, end) => end,
            }
            .clamp(0.0, 1.0);
            let total = this.playback.duration.as_secs_f32();
            if total > 0.0 {
                this.playback.position = Duration::from_secs_f32(total * ratio);
                cx.notify();
            }
        })
        .detach();

        cx.subscribe(&volume_slider, |this, _, event: &SliderEvent, cx| {
            let (SliderEvent::Change(val) | SliderEvent::Release(val)) = event;
            let level = match *val {
                SliderValue::Single(v) => v,
                SliderValue::Range(_, end) => end,
            }
            .clamp(0.0, 100.0)
            .round() as u8;
            this.playback.volume = level;
            if level > 0 {
                this.last_nonzero_volume = level;
            }
            cx.notify();
        })
        .detach();

        let theme = CortlandTheme::from_palette(AppearanceMode::Dark, default_collection.palette);

        let app = Self {
            library,
            cover_cache,
            artist_portrait_cache,
            backdrop_cache,
            previous_backdrop: None,
            backdrop_epoch: 0,
            stage_view: StageView::Collection,
            active_collection_id: default_collection.id,
            active_artist_id: default_artist_id,
            active_nav: SidebarNav::Collection,
            pins_expanded: true,
            companion_open: true,
            companion_tab: CompanionTab::Lyrics,
            notes_expanded: false,
            artist_bio_open: false,
            artist_top_songs_page: 0,
            search_query: String::new(),
            search_focused: false,
            saved_collections,
            favorite_tracks,
            favorite_artists: HashSet::new(),
            ad_hoc_playing_track: None,
            ad_hoc_playing_cover_id: None,
            playback: PlaybackState {
                current_track_id: track_id,
                is_playing: true,
                position: initial_position,
                duration,
                volume: 80,
                shuffle: false,
                repeat: RepeatMode::Off,
                active_quality: initial_quality,
            },
            last_nonzero_volume: 80,
            scrub_slider,
            volume_slider,
            theme,
            focus_handle: cx.focus_handle(),
        };

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(250))
                    .await;
                let keep_running = this
                    .update(cx, |app, cx| {
                        if app.playback.is_playing {
                            app.advance_playback(Duration::from_millis(250));
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !keep_running {
                    break;
                }
            }
        })
        .detach();

        // Pre-warm all other album & artist backdrops on a background thread so even the
        // very first click on another album or artist is instant with zero main-thread stall.
        let mut prewarm_items: Vec<(String, ArtworkPalette)> = app
            .library
            .collections
            .iter()
            .filter(|c| c.id != app.active_collection_id)
            .map(|c| (c.id.clone(), c.palette))
            .collect();
        for artist in &app.library.artists {
            prewarm_items.push((artist.portrait_id.clone(), artist.palette));
        }
        cx.spawn(async move |this, cx| {
            let baked: Vec<((String, AppearanceMode), BackdropAsset)> = cx
                .background_executor()
                .spawn(async move {
                    prewarm_items
                        .into_iter()
                        .map(|(id, palette)| {
                            let asset = generate_ambient_backdrop(&id, palette, true);
                            ((id, AppearanceMode::Dark), asset)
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

    pub fn theme(&self) -> CortlandTheme {
        self.theme
    }

    pub fn library(&self) -> &SampleLibrary {
        &self.library
    }

    pub fn active_collection(&self) -> &Collection {
        self.library
            .collection(&self.active_collection_id)
            .unwrap_or_else(|| self.library.default_collection())
    }

    pub fn active_artist(&self) -> &Artist {
        self.library
            .artist(&self.active_artist_id)
            .unwrap_or_else(|| self.library.default_artist())
    }

    pub fn artist_portrait(&self, portrait_id: &str) -> Option<Arc<Image>> {
        self.artist_portrait_cache.get(portrait_id).cloned()
    }

    pub fn artist_bio_open(&self) -> bool {
        self.artist_bio_open
    }

    pub fn artist_top_songs_page(&self) -> usize {
        self.artist_top_songs_page
    }

    pub fn is_artist_favorited(&self, id: &str) -> bool {
        self.favorite_artists.contains(id)
    }

    pub fn cover_for(&self, collection_id: &str) -> Arc<Image> {
        self.cover_cache
            .get(collection_id)
            .or_else(|| self.cover_cache.get(&self.active_collection_id))
            .cloned()
            .expect("cover cache initialized for all collections")
    }

    pub fn playing_cover(&self) -> Arc<Image> {
        if let Some(current_id) = self.playback.current_track_id.as_deref() {
            if let Some(track) = &self.ad_hoc_playing_track
                && track.id == current_id
                && let Some(cover_id) = &self.ad_hoc_playing_cover_id
            {
                return self.cover_for(cover_id);
            }
            if let Some(collection) = self
                .library
                .collections
                .iter()
                .find(|c| c.tracks.iter().any(|t| t.id == current_id))
            {
                return self.cover_for(&collection.id);
            }
        }
        self.cover_for(&self.active_collection_id)
    }

    pub fn scrub_slider(&self) -> &Entity<SliderState> {
        &self.scrub_slider
    }

    pub fn volume_slider(&self) -> &Entity<SliderState> {
        &self.volume_slider
    }

    pub fn active_nav(&self) -> SidebarNav {
        self.active_nav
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

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn search_focused(&self) -> bool {
        self.search_focused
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
        self.library
            .collections
            .iter()
            .flat_map(|c| &c.tracks)
            .find(|t| t.id == current_id)
    }

    pub fn current_lyrics(&self) -> &[LyricLine] {
        self.playback
            .current_track_id
            .as_deref()
            .map_or(&[], |id| self.library.lyrics_for(id))
    }

    pub fn active_lyric_index(&self) -> Option<usize> {
        let lyrics = self.current_lyrics();
        if lyrics.is_empty() {
            return None;
        }
        let pos = self.playback.position;
        lyrics
            .iter()
            .rposition(|line| line.start <= pos)
            .or(Some(0))
    }

    pub fn upcoming_queue(&self) -> Vec<Track> {
        let tracks = &self.active_collection().tracks;
        if let Some(current_id) = self.playback.current_track_id.as_deref()
            && let Some(idx) = tracks.iter().position(|t| t.id == current_id)
        {
            return tracks[idx + 1..].to_vec();
        }
        tracks.clone()
    }

    fn active_backdrop_source(&self) -> (String, ArtworkPalette) {
        match self.stage_view {
            StageView::Collection => {
                let c = self.active_collection();
                (c.id.clone(), c.palette)
            }
            StageView::Artist => {
                let a = self.active_artist();
                (a.portrait_id.clone(), a.palette)
            }
        }
    }

    pub fn active_backdrop(&self) -> (BackdropAsset, u64) {
        let (source_id, palette) = self.active_backdrop_source();
        let key = (source_id.clone(), self.theme.mode);
        let asset = self.backdrop_cache.get(&key).cloned().unwrap_or_else(|| {
            generate_ambient_backdrop(&source_id, palette, self.theme.mode == AppearanceMode::Dark)
        });
        // Stable deterministic ID per (source, appearance) so returning to an
        // album or artist reuses cached Liquid Glass lenses instead of re-baking.
        let stable_id = stable_backdrop_id(&source_id, self.theme.mode);
        (asset, stable_id)
    }

    fn ensure_backdrop(&mut self) -> BackdropAsset {
        let (source_id, palette) = self.active_backdrop_source();
        let key = (source_id.clone(), self.theme.mode);
        if let Some(existing) = self.backdrop_cache.get(&key) {
            return existing.clone();
        }
        let dark = self.theme.mode == AppearanceMode::Dark;
        let generated = generate_ambient_backdrop(&source_id, palette, dark);
        self.backdrop_cache.insert(key, generated.clone());
        generated
    }

    pub fn select_collection(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_collection_id && self.stage_view == StageView::Collection {
            self.active_nav = SidebarNav::Collection;
            cx.notify();
            return;
        }
        if let Some(collection) = self.library.collection(id) {
            let palette = collection.palette;
            let prev = self.ensure_backdrop();
            self.previous_backdrop = Some((prev.gradient_top, prev.gradient_bottom));
            self.backdrop_epoch = self.backdrop_epoch.wrapping_add(1);
            self.active_collection_id = id.to_owned();
            self.stage_view = StageView::Collection;
            self.active_nav = SidebarNav::Collection;
            self.notes_expanded = false;
            self.artist_bio_open = false;
            self.search_query.clear();
            self.search_focused = false;
            self.theme = self.theme.with_palette(palette);
            cx.notify();
        }
    }

    pub fn select_artist(&mut self, id: &str, cx: &mut Context<Self>) {
        if id == self.active_artist_id && self.stage_view == StageView::Artist {
            self.active_nav = SidebarNav::Artists;
            cx.notify();
            return;
        }
        if let Some(artist) = self.library.artist(id) {
            let palette = artist.palette;
            let prev = self.ensure_backdrop();
            self.previous_backdrop = Some((prev.gradient_top, prev.gradient_bottom));
            self.backdrop_epoch = self.backdrop_epoch.wrapping_add(1);
            self.active_artist_id = id.to_owned();
            self.stage_view = StageView::Artist;
            self.active_nav = SidebarNav::Artists;
            self.notes_expanded = false;
            self.artist_bio_open = false;
            self.artist_top_songs_page = 0;
            self.search_focused = false;
            self.theme = self.theme.with_palette(palette);
            cx.notify();
        }
    }

    pub fn open_artist_by_name(&mut self, name: &str, cx: &mut Context<Self>) {
        if let Some(artist_id) = self.library.artist_by_name(name).map(|a| a.id.clone()) {
            self.select_artist(&artist_id, cx);
        }
    }

    pub fn navigate_back(&mut self, cx: &mut Context<Self>) {
        if self.stage_view == StageView::Artist {
            let cid = self.active_collection_id.clone();
            self.select_collection(&cid, cx);
        } else {
            self.cycle_collection(false, cx);
        }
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
        let id = self.active_artist_id.clone();
        if !self.favorite_artists.remove(&id) {
            self.favorite_artists.insert(id);
        }
        cx.notify();
    }

    pub fn step_artist_top_songs(&mut self, delta: isize, cx: &mut Context<Self>) {
        let total = self.active_artist().top_songs.len();
        let max_page = total.div_ceil(6).saturating_sub(1);
        let next =
            (self.artist_top_songs_page as isize + delta).clamp(0, max_page as isize) as usize;
        if next != self.artist_top_songs_page {
            self.artist_top_songs_page = next;
            cx.notify();
        }
    }

    pub fn play_artist_top_songs(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.active_artist().top_songs.first().cloned() {
            self.play_artist_top_song(&first, cx);
        }
    }

    pub fn play_artist_top_song(&mut self, song: &ArtistTopSong, cx: &mut Context<Self>) {
        if let Some(track_id) = &song.track_id {
            self.ad_hoc_playing_track = None;
            self.ad_hoc_playing_cover_id = None;
            self.play_or_toggle_track(track_id, cx);
            return;
        }
        if self.playback.current_track_id.as_deref() == Some(song.id.as_str()) {
            self.playback.is_playing = !self.playback.is_playing;
            cx.notify();
            return;
        }
        let artist_name = self.active_artist().name.clone();
        let track = Track {
            id: song.id.clone(),
            number: 1,
            title: song.title.clone(),
            artist: artist_name,
            album: song.album_title.clone(),
            duration: song.duration,
            explicit: song.explicit,
            is_popular: true,
            qualities: vec![AudioQuality::Lossless {
                sample_rate_hz: 48_000,
                bit_depth: 24,
            }],
            writers: Vec::new(),
        };
        self.start_track(&track);
        self.ad_hoc_playing_cover_id = Some(song.album_id.clone());
        self.ad_hoc_playing_track = Some(track);
        cx.notify();
    }

    pub fn toggle_save_by_id(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.saved_collections.remove(id) {
            self.saved_collections.insert(id.to_owned());
        }
        cx.notify();
    }

    pub fn cycle_collection(&mut self, forward: bool, cx: &mut Context<Self>) {
        let count = self.library.collections.len();
        if count == 0 {
            return;
        }
        let current_idx = self
            .library
            .collections
            .iter()
            .position(|c| c.id == self.active_collection_id)
            .unwrap_or(0);
        let next_idx = if forward {
            (current_idx + 1) % count
        } else {
            (current_idx + count - 1) % count
        };
        let next_id = self.library.collections[next_idx].id.clone();
        self.select_collection(&next_id, cx);
    }

    pub fn select_nav(&mut self, nav: SidebarNav, cx: &mut Context<Self>) {
        if nav == SidebarNav::Artists {
            let artist_id = self.active_artist_id.clone();
            self.select_artist(&artist_id, cx);
            return;
        }
        if self.stage_view == StageView::Artist {
            let cid = self.active_collection_id.clone();
            self.select_collection(&cid, cx);
        }
        self.active_nav = nav;
        self.search_focused = false;
        cx.notify();
    }

    pub fn toggle_pins(&mut self, cx: &mut Context<Self>) {
        self.pins_expanded = !self.pins_expanded;
        cx.notify();
    }

    pub fn toggle_notes_expanded(&mut self, cx: &mut Context<Self>) {
        self.notes_expanded = !self.notes_expanded;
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

    pub fn toggle_favorite_track(&mut self, track_id: &str, cx: &mut Context<Self>) {
        if !self.favorite_tracks.remove(track_id) {
            self.favorite_tracks.insert(track_id.to_owned());
        }
        cx.notify();
    }

    /// Starts playing the active collection from its first track (hero Play pill is
    /// intentionally decoupled from current play/pause status, matching Apple Music).
    pub fn play_collection(&mut self, cx: &mut Context<Self>) {
        if let Some(first) = self.active_collection().tracks.first().cloned() {
            self.start_track(&first);
            cx.notify();
        }
    }

    pub fn play_or_toggle_track(&mut self, track_id: &str, cx: &mut Context<Self>) {
        if self.playback.current_track_id.as_deref() == Some(track_id) {
            self.playback.is_playing = !self.playback.is_playing;
            cx.notify();
            return;
        }
        self.play_track_by_id(track_id, cx);
    }

    pub fn play_track_by_id(&mut self, track_id: &str, cx: &mut Context<Self>) {
        if let Some(track) = self
            .library
            .collections
            .iter()
            .flat_map(|c| &c.tracks)
            .find(|t| t.id == track_id)
            .cloned()
        {
            self.start_track(&track);
            cx.notify();
        }
    }

    pub fn toggle_play_pause(&mut self, cx: &mut Context<Self>) {
        if self.playback.current_track_id.is_none()
            && let Some(first) = self.active_collection().tracks.first().cloned()
        {
            self.start_track(&first);
        } else {
            self.playback.is_playing = !self.playback.is_playing;
        }
        cx.notify();
    }

    pub fn next_track(&mut self, cx: &mut Context<Self>) {
        let tracks = self.active_collection().tracks.clone();
        if tracks.is_empty() {
            return;
        }
        let next_idx = self
            .playback
            .current_track_id
            .as_deref()
            .and_then(|id| tracks.iter().position(|t| t.id == id))
            .map_or(0, |idx| (idx + 1) % tracks.len());
        self.start_track(&tracks[next_idx]);
        cx.notify();
    }

    pub fn prev_track(&mut self, cx: &mut Context<Self>) {
        if self.playback.position > Duration::from_secs(3) {
            self.playback.position = Duration::ZERO;
            cx.notify();
            return;
        }
        let tracks = self.active_collection().tracks.clone();
        if tracks.is_empty() {
            return;
        }
        let prev_idx = self
            .playback
            .current_track_id
            .as_deref()
            .and_then(|id| tracks.iter().position(|t| t.id == id))
            .map_or(0, |idx| (idx + tracks.len() - 1) % tracks.len());
        self.start_track(&tracks[prev_idx]);
        cx.notify();
    }

    pub fn seek_to(&mut self, position: Duration, cx: &mut Context<Self>) {
        self.playback.position = position.min(self.playback.duration);
        cx.notify();
    }

    pub fn toggle_shuffle(&mut self, cx: &mut Context<Self>) {
        self.playback.shuffle = !self.playback.shuffle;
        cx.notify();
    }

    pub fn cycle_repeat(&mut self, cx: &mut Context<Self>) {
        self.playback.repeat = match self.playback.repeat {
            RepeatMode::Off => RepeatMode::All,
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::Off,
        };
        cx.notify();
    }

    pub fn toggle_mute(&mut self, cx: &mut Context<Self>) {
        if self.playback.volume > 0 {
            self.last_nonzero_volume = self.playback.volume;
            self.playback.volume = 0;
        } else {
            self.playback.volume = self.last_nonzero_volume.max(25);
        }
        cx.notify();
    }

    pub fn toggle_companion(&mut self, tab: CompanionTab, cx: &mut Context<Self>) {
        if self.companion_open && self.companion_tab == tab {
            self.companion_open = false;
        } else {
            self.companion_open = true;
            self.companion_tab = tab;
        }
        cx.notify();
    }

    pub fn toggle_appearance(&mut self, cx: &mut Context<Self>) {
        let prev = self.ensure_backdrop();
        self.previous_backdrop = Some((prev.gradient_top, prev.gradient_bottom));
        self.backdrop_epoch = self.backdrop_epoch.wrapping_add(1);
        let (_, palette) = self.active_backdrop_source();
        self.theme = self.theme.toggled_mode(palette);
        cx.notify();
    }

    pub fn focus_search(&mut self, cx: &mut Context<Self>) {
        self.search_focused = true;
        cx.notify();
    }

    pub fn clear_search(&mut self, cx: &mut Context<Self>) {
        self.search_query.clear();
        self.search_focused = false;
        cx.notify();
    }

    fn start_track(&mut self, track: &Track) {
        self.ad_hoc_playing_track = None;
        self.ad_hoc_playing_cover_id = None;
        self.playback.current_track_id = Some(track.id.clone());
        self.playback.is_playing = true;
        self.playback.position = Duration::ZERO;
        self.playback.duration = track.duration;
        self.playback.active_quality = track.qualities.first().copied();
    }

    fn advance_playback(&mut self, delta: Duration) {
        if self.playback.duration.is_zero() {
            return;
        }
        let next = self.playback.position + delta;
        if next >= self.playback.duration {
            match self.playback.repeat {
                RepeatMode::One => self.playback.position = Duration::ZERO,
                RepeatMode::All | RepeatMode::Off => {
                    let tracks = self.active_collection().tracks.clone();
                    if let Some(current_id) = self.playback.current_track_id.as_deref()
                        && let Some(idx) = tracks.iter().position(|t| t.id == current_id)
                    {
                        if idx + 1 < tracks.len() {
                            self.start_track(&tracks[idx + 1]);
                        } else if self.playback.repeat == RepeatMode::All {
                            self.start_track(&tracks[0]);
                        } else {
                            self.playback.position = self.playback.duration;
                            self.playback.is_playing = false;
                        }
                    }
                }
            }
        } else {
            self.playback.position = next;
        }
    }

    fn sync_sliders(&self, window: &mut Window, cx: &mut Context<Self>) {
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
        if (current_ratio - target_ratio).abs() > 0.002 {
            self.scrub_slider
                .update(cx, |state, cx| state.set_value(target_ratio, window, cx));
        }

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
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = event.keystroke.key.as_str();
        let mods = event.keystroke.modifiers;

        if (mods.platform || mods.control) && key.eq_ignore_ascii_case("f") {
            self.focus_search(cx);
            return;
        }

        if key == "escape" {
            if self.artist_bio_open {
                self.close_artist_bio(cx);
            } else if self.notes_expanded {
                self.close_notes(cx);
            } else {
                self.clear_search(cx);
            }
            return;
        }

        if self.search_focused {
            if key == "backspace" {
                self.search_query.pop();
                cx.notify();
            } else if key == "space" {
                self.search_query.push(' ');
                cx.notify();
            } else if let Some(ch) = &event.keystroke.key_char
                && !mods.platform
                && !mods.control
                && !ch.chars().any(char::is_control)
            {
                self.search_query.push_str(ch);
                cx.notify();
            }
            return;
        }

        match key {
            "space" => self.toggle_play_pause(cx),
            "l" => self.toggle_companion(CompanionTab::Lyrics, cx),
            "q" => self.toggle_companion(CompanionTab::Queue, cx),
            "s" => self.toggle_shuffle(cx),
            "r" => self.cycle_repeat(cx),
            "t" => self.toggle_appearance(cx),
            _ => {}
        }
    }
}

fn stable_backdrop_id(collection_id: &str, mode: AppearanceMode) -> u64 {
    use std::{
        collections::hash_map::DefaultHasher,
        hash::{Hash, Hasher},
    };
    let mut hasher = DefaultHasher::new();
    collection_id.hash(&mut hasher);
    mode.hash(&mut hasher);
    hasher.finish()
}

impl Render for CortlandApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.sync_sliders(window, cx);
        let theme = self.theme;
        let backdrop = self.ensure_backdrop();
        let prev_backdrop = self.previous_backdrop;

        // Smooth spring crossfade whenever the active album or appearance changes
        let epoch_val = spring(
            "ambient-backdrop-epoch",
            self.backdrop_epoch as f32,
            BACKDROP_SPRING,
            window,
            cx,
        );
        let fade_t = if self.backdrop_epoch == 0 {
            1.0_f32
        } else {
            (epoch_val - (self.backdrop_epoch - 1) as f32).clamp(0.0, 1.0)
        };

        div()
            .id("cortland-root")
            .font(ui_font())
            .track_focus(&self.focus_handle)
            .on_key_down(cx.listener(Self::handle_key_down))
            .relative()
            .size_full()
            .overflow_hidden()
            .bg(theme.background)
            .text_color(theme.text_primary)
            // Previous native GPU ambient gradient fading out during crossfade
            .when(fade_t < 0.995, |parent| {
                parent.when_some(prev_backdrop, |el, (prev_top, prev_bot)| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .size_full()
                            .bg(linear_gradient(
                                155.,
                                linear_color_stop(prev_top, 0.),
                                linear_color_stop(prev_bot, 1.),
                            )),
                    )
                })
            })
            // Current native GPU ambient gradient (full Retina precision, zero PNG artifacts)
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .size_full()
                    .opacity(fade_t)
                    .bg(linear_gradient(
                        155.,
                        linear_color_stop(backdrop.gradient_top, 0.),
                        linear_color_stop(backdrop.gradient_bottom, 1.),
                    )),
            )
            // Flush sidebar + center stage + spring-animated lyrics companion
            .child(
                div()
                    .relative()
                    .size_full()
                    .flex()
                    .child(render_sidebar(self, window, cx))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .flex()
                            .child(match self.stage_view {
                                StageView::Collection => {
                                    render_collection_stage(self, window, cx).into_any_element()
                                }
                                StageView::Artist => {
                                    render_artist_stage(self, window, cx).into_any_element()
                                }
                            })
                            .child(render_now_playing_dock(self, window, cx)),
                    )
                    .child(render_companion_panel(self, window, cx)),
            )
            // Floating Liquid Glass editorial notes & artist bio sheet overlays
            .child(render_editorial_sheet(self, window, cx))
            .child(render_artist_bio_sheet(self, window, cx))
    }
}
