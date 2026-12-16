use serde::{Deserialize, Serialize};

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AtmosMode {
    #[default]
    Automatic,
    AlwaysOn,
    Off,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AtmosRenderer {
    Native,
    #[default]
    Custom,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StereoQuality {
    HiResLossless,
    #[default]
    Lossless,
    HighQuality,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct PlaybackSettings {
    pub atmos: AtmosMode,
    pub renderer: AtmosRenderer,
    pub quality: StereoQuality,
    pub sound_check: bool,
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct AppSettings {
    pub general: GeneralSettings,
    pub appearance: AppearanceSettings,
    pub lyrics: LyricsSettings,
    pub playback: PlaybackSettings,
    pub playback_behavior: PlaybackBehaviorSettings,
    pub output: OutputDspSettings,
    pub library: LibrarySettings,
    pub integrations: IntegrationsSettings,
    pub storage: StorageSettings,
    pub keybindings: KeybindingSettings,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SettingsSection {
    General,
    Appearance,
    Lyrics,
    Keybindings,
    Audio,
    Playback,
    Output,
    Library,
    Integrations,
    Storage,
}

impl AppSettings {
    pub fn reset_section(&mut self, section: SettingsSection) {
        match section {
            SettingsSection::General => self.general = GeneralSettings::default(),
            SettingsSection::Appearance => self.appearance = AppearanceSettings::default(),
            SettingsSection::Lyrics => self.lyrics = LyricsSettings::default(),
            SettingsSection::Keybindings => self.keybindings = KeybindingSettings::default(),
            SettingsSection::Audio => self.playback = PlaybackSettings::default(),
            SettingsSection::Playback => {
                self.playback_behavior = PlaybackBehaviorSettings::default();
            }
            SettingsSection::Output => self.output = OutputDspSettings::default(),
            SettingsSection::Library => self.library = LibrarySettings::default(),
            SettingsSection::Integrations => self.integrations = IntegrationsSettings::default(),
            SettingsSection::Storage => self.storage = StorageSettings::default(),
        }
    }

    pub fn reset_all(&mut self) {
        *self = Self::default();
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct GeneralSettings {
    pub startup_behavior: StartupBehavior,

    pub prevent_sleep_while_playing: bool,
    pub track_notifications: NotificationMode,

    pub confirm_clear_queue: bool,
    pub confirm_remove_from_library: bool,
    pub explicit_content: ExplicitContentMode,
}

impl Default for GeneralSettings {
    fn default() -> Self {
        Self {
            startup_behavior: StartupBehavior::default(),

            prevent_sleep_while_playing: true,
            track_notifications: NotificationMode::default(),

            confirm_clear_queue: true,
            confirm_remove_from_library: true,
            explicit_content: ExplicitContentMode::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct AppearanceSettings {
    pub theme_mode: ThemePreference,
    #[serde(deserialize_with = "deserialize_ambient_backdrop")]
    pub ambient_backdrop: bool,
    pub accent_mode: AccentMode,
    pub favorite_icon: FavoriteIconStyle,
    pub increase_contrast: bool,
    pub reduce_transparency: bool,
    pub reduce_motion: bool,
    pub sidebar_default: SidebarDefaultState,
    pub sidebar_entries: SidebarVisibility,
    pub sidebar_order: Vec<SidebarItem>,
    pub show_popularity_dots: bool,
    pub compact_tracklist: bool,
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            theme_mode: ThemePreference::default(),
            ambient_backdrop: true,
            accent_mode: AccentMode::default(),
            favorite_icon: FavoriteIconStyle::default(),
            increase_contrast: false,
            reduce_transparency: false,
            reduce_motion: false,
            sidebar_default: SidebarDefaultState::default(),
            sidebar_entries: SidebarVisibility::default(),
            sidebar_order: Vec::new(),
            show_popularity_dots: true,
            compact_tracklist: false,
        }
    }
}

fn deserialize_ambient_backdrop<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<bool, D::Error> {
    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Value {
        Enabled(bool),
        Legacy(LegacyMode),
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "snake_case")]
    enum LegacyMode {
        Dynamic,
        Subtle,
        Off,
    }

    Ok(match Value::deserialize(deserializer)? {
        Value::Enabled(enabled) => enabled,
        Value::Legacy(mode) => !matches!(mode, LegacyMode::Off),
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct SidebarVisibility {
    pub home: bool,
    pub new: bool,
    pub radio: bool,
    pub recently_added: bool,
    pub artists: bool,
    pub albums: bool,
    pub songs: bool,
    pub made_for_you: bool,
    pub all_playlists: bool,
    pub favorite_songs: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarItem {
    Home,
    New,
    Radio,
    RecentlyAdded,
    Artists,
    Albums,
    Songs,
    MadeForYou,
    AllPlaylists,
    FavoriteSongs,
}

impl SidebarItem {
    pub const GROUPS: [&'static [Self]; 3] = [
        &[Self::Home, Self::New, Self::Radio],
        &[
            Self::RecentlyAdded,
            Self::Artists,
            Self::Albums,
            Self::Songs,
            Self::MadeForYou,
        ],
        &[Self::AllPlaylists, Self::FavoriteSongs],
    ];
    pub fn visible(self, entries: &SidebarVisibility) -> bool {
        match self {
            Self::Home => entries.home,
            Self::New => entries.new,
            Self::Radio => entries.radio,
            Self::RecentlyAdded => entries.recently_added,
            Self::Artists => entries.artists,
            Self::Albums => entries.albums,
            Self::Songs => entries.songs,
            Self::MadeForYou => entries.made_for_you,
            Self::AllPlaylists => entries.all_playlists,
            Self::FavoriteSongs => entries.favorite_songs,
        }
    }
    pub fn set_visible(self, entries: &mut SidebarVisibility, value: bool) {
        match self {
            Self::Home => entries.home = value,
            Self::New => entries.new = value,
            Self::Radio => entries.radio = value,
            Self::RecentlyAdded => entries.recently_added = value,
            Self::Artists => entries.artists = value,
            Self::Albums => entries.albums = value,
            Self::Songs => entries.songs = value,
            Self::MadeForYou => entries.made_for_you = value,
            Self::AllPlaylists => entries.all_playlists = value,
            Self::FavoriteSongs => entries.favorite_songs = value,
        }
    }
}
impl AppearanceSettings {
    pub fn ordered_items(&self, group: &[SidebarItem]) -> Vec<SidebarItem> {
        let mut ordered = Vec::with_capacity(group.len());
        for item in self.sidebar_order.iter().chain(group) {
            if group.contains(item) && !ordered.contains(item) {
                ordered.push(*item);
            }
        }
        ordered
    }
    /// Insert at the destination's former index, preserving the other entries' order.
    pub fn move_item(&mut self, item: SidebarItem, target: SidebarItem) {
        if item == target
            || !SidebarItem::GROUPS
                .iter()
                .any(|g| g.contains(&item) && g.contains(&target))
        {
            return;
        }
        self.sidebar_order = SidebarItem::GROUPS
            .into_iter()
            .flat_map(|group| {
                let mut items = self.ordered_items(group);
                if let (Some(from), Some(to)) = (
                    items.iter().position(|x| *x == item),
                    items.iter().position(|x| *x == target),
                ) {
                    items.remove(from);
                    items.insert(to, item);
                }
                items
            })
            .collect();
    }
}

impl SidebarVisibility {
    pub fn enabled_count(&self) -> usize {
        SidebarItem::GROUPS
            .into_iter()
            .flatten()
            .filter(|item| item.visible(self))
            .count()
    }

    pub const fn total_count() -> usize {
        10
    }
}

impl Default for SidebarVisibility {
    fn default() -> Self {
        Self {
            home: true,
            new: true,
            radio: true,
            recently_added: true,
            artists: true,
            albums: true,
            songs: true,
            made_for_you: true,
            all_playlists: true,
            favorite_songs: true,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct LyricsSettings {
    pub highlight_mode: LyricHighlightMode,
    pub text_size: LyricTextSize,
    pub alignment: LyricAlignment,
    pub show_translations: bool,
    pub lrclib_enabled: bool,
    pub default_companion_tab: CompanionDefaultTab,
}

impl Default for LyricsSettings {
    fn default() -> Self {
        Self {
            highlight_mode: LyricHighlightMode::default(),
            text_size: LyricTextSize::default(),
            alignment: LyricAlignment::default(),
            show_translations: true,
            lrclib_enabled: true,
            default_companion_tab: CompanionDefaultTab::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct PlaybackBehaviorSettings {
    pub crossfade_enabled: bool,
    #[serde(deserialize_with = "deserialize_crossfade_secs")]
    pub crossfade_secs: u8,

    pub autoplay_similar: bool,
    pub previous_restarts_track: bool,
    pub track_click_behavior: TrackClickBehavior,
}

impl Default for PlaybackBehaviorSettings {
    fn default() -> Self {
        Self {
            crossfade_enabled: false,
            crossfade_secs: 4,

            autoplay_similar: true,
            previous_restarts_track: true,
            track_click_behavior: TrackClickBehavior::default(),
        }
    }
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct OutputDspSettings {
    pub output_device: Option<String>,
    pub exclusive_mode: bool,
    pub auto_sample_rate: bool,

    pub mono_audio: bool,
    #[serde(deserialize_with = "deserialize_balance")]
    pub balance: i8,
    pub eq_enabled: bool,
    pub eq_preset: EqPreset,
    #[serde(deserialize_with = "deserialize_eq_gain")]
    pub eq_preamp_db: i8,
    #[serde(deserialize_with = "deserialize_eq_bands")]
    pub eq_bands_db: [i8; 10],
}

fn deserialize_crossfade_secs<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<u8, D::Error> {
    Ok(i64::deserialize(deserializer)?.clamp(1, 12) as u8)
}

fn deserialize_balance<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<i8, D::Error> {
    Ok(i64::deserialize(deserializer)?.clamp(-100, 100) as i8)
}

fn deserialize_eq_gain<'de, D: serde::Deserializer<'de>>(deserializer: D) -> Result<i8, D::Error> {
    Ok(clamp_eq_gain(i64::deserialize(deserializer)?))
}

fn deserialize_eq_bands<'de, D: serde::Deserializer<'de>>(
    deserializer: D,
) -> Result<[i8; 10], D::Error> {
    Ok(<[i64; 10]>::deserialize(deserializer)?.map(clamp_eq_gain))
}

fn clamp_eq_gain(gain: i64) -> i8 {
    gain.clamp(-12, 12) as i8
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct LibrarySettings {
    pub auto_add_favorites_to_library: bool,
    pub default_sort: LibrarySortOrder,
    pub group_compilations: bool,
    pub ignore_leading_articles: bool,
    pub default_search_scope: SearchScope,
}

impl Default for LibrarySettings {
    fn default() -> Self {
        Self {
            auto_add_favorites_to_library: false,
            default_sort: LibrarySortOrder::default(),
            group_compilations: true,
            ignore_leading_articles: true,
            default_search_scope: SearchScope::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct IntegrationsSettings {
    // Sharing consent is scoped to this launch, including account switches.
    #[serde(skip)]
    pub discord_rpc: bool,
    pub discord_hide_when_paused: bool,
    #[serde(skip)]
    pub scrobbling_enabled: bool,
    pub use_listening_history: bool,
    #[serde(skip)]
    pub private_session: bool,
}

impl IntegrationsSettings {
    pub fn records_local_history(&self) -> bool {
        self.use_listening_history && !self.private_session
    }
}

impl Default for IntegrationsSettings {
    fn default() -> Self {
        Self {
            discord_rpc: false,
            discord_hide_when_paused: true,
            scrobbling_enabled: false,
            use_listening_history: true,
            private_session: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct StorageSettings {
    pub max_audio_cache_mb: u32,
}

impl Default for StorageSettings {
    fn default() -> Self {
        Self {
            max_audio_cache_mb: 2048,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
#[serde(default)]
pub struct KeybindingSettings {
    pub seek_step_secs: u8,
    pub volume_step_pct: u8,
    overrides: std::collections::BTreeMap<Shortcut, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Shortcut {
    PlayPause,
    SeekBack,
    SeekForward,
    VolumeDown,
    VolumeUp,
    Mute,
    Shuffle,
    Repeat,
    Lyrics,
    Queue,
    Appearance,
}
impl Shortcut {
    pub const ALL: [Self; 11] = [
        Self::PlayPause,
        Self::SeekBack,
        Self::SeekForward,
        Self::VolumeDown,
        Self::VolumeUp,
        Self::Mute,
        Self::Shuffle,
        Self::Repeat,
        Self::Lyrics,
        Self::Queue,
        Self::Appearance,
    ];
    pub fn default_key(self) -> &'static str {
        match self {
            Self::PlayPause => "space",
            Self::SeekBack => "left",
            Self::SeekForward => "right",
            Self::VolumeDown => "-",
            Self::VolumeUp => "=",
            Self::Mute => "m",
            Self::Shuffle => "s",
            Self::Repeat => "r",
            Self::Lyrics => "l",
            Self::Queue => "q",
            Self::Appearance => "t",
        }
    }
}
impl KeybindingSettings {
    pub fn key(&self, action: Shortcut) -> &str {
        self.overrides
            .get(&action)
            .map_or(action.default_key(), String::as_str)
    }
    pub fn action(&self, key: &str) -> Option<Shortcut> {
        Shortcut::ALL
            .into_iter()
            .find(|action| self.key(*action) == key)
    }
    pub fn bind(&mut self, action: Shortcut, key: &str) -> Result<(), Shortcut> {
        if let Some(other) = self.action(key)
            && other != action
        {
            return Err(other);
        }
        if key == action.default_key() {
            self.overrides.remove(&action);
        } else {
            self.overrides.insert(action, key.to_owned());
        }
        Ok(())
    }
}
impl Default for KeybindingSettings {
    fn default() -> Self {
        Self {
            seek_step_secs: 10,
            volume_step_pct: 5,
            overrides: Default::default(),
        }
    }
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupBehavior {
    #[default]
    #[serde(alias = "restore_and_resume")]
    RestoreLastSession,
    OpenHome,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NotificationMode {
    Off,
    #[default]
    WhenUnfocused,
    Always,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplicitContentMode {
    #[default]
    Allow,
    Hide,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ThemePreference {
    System,
    #[default]
    Dark,
    Light,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AccentMode {
    #[default]
    CortlandCoral,
    MatchAlbum,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum FavoriteIconStyle {
    #[default]
    Star,
    Heart,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SidebarDefaultState {
    #[default]
    RememberLast,
    Expanded,
    Collapsed,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricHighlightMode {
    #[default]
    WordByWord,
    LineByLine,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricTextSize {
    Small,
    #[default]
    Default,
    Large,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LyricAlignment {
    #[default]
    Left,
    Centered,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CompanionDefaultTab {
    #[default]
    RememberLast,
    Lyrics,
    Queue,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum TrackClickBehavior {
    #[default]
    ReplaceQueue,
    PlaySongOnly,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EqPreset {
    #[default]
    Flat,
    Acoustic,
    BassBooster,
    Classical,
    Electronic,
    LateNight,
    Vocal,
    Custom,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LibrarySortOrder {
    #[default]
    RecentlyAdded,
    Title,
    Artist,
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchScope {
    #[default]
    AppleMusic,
    Library,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn local_history_respects_private_sessions_and_permanent_opt_out() {
        let mut settings = IntegrationsSettings::default();
        assert!(settings.records_local_history());
        settings.private_session = true;
        assert!(!settings.records_local_history());
        settings.use_listening_history = false;
        settings.private_session = false;
        assert!(!settings.records_local_history());
    }

    use serde::de::value::{Error, MapDeserializer};

    #[test]
    fn app_settings_defaults() {
        let settings = AppSettings::default();
        assert_eq!(
            settings.general.startup_behavior,
            StartupBehavior::RestoreLastSession
        );
        assert_eq!(
            settings.general.track_notifications,
            NotificationMode::WhenUnfocused
        );
        assert!(settings.general.prevent_sleep_while_playing);
        assert!(settings.general.confirm_clear_queue);
        assert!(settings.general.confirm_remove_from_library);
        assert_eq!(
            settings.general.explicit_content,
            ExplicitContentMode::Allow
        );
        assert_eq!(settings.appearance.theme_mode, ThemePreference::Dark);
        assert!(settings.appearance.ambient_backdrop);
        assert_eq!(settings.appearance.accent_mode, AccentMode::CortlandCoral);
        assert_eq!(settings.appearance.favorite_icon, FavoriteIconStyle::Star);
        assert!(!settings.appearance.increase_contrast);
        assert!(!settings.appearance.reduce_transparency);
        assert!(!settings.appearance.reduce_motion);
        assert_eq!(
            settings.appearance.sidebar_default,
            SidebarDefaultState::RememberLast
        );
        assert_eq!(SidebarVisibility::total_count(), 10);
        assert_eq!(settings.appearance.sidebar_entries.enabled_count(), 10);
        assert!(settings.appearance.show_popularity_dots);
        assert!(!settings.appearance.compact_tracklist);
        assert_eq!(
            settings.lyrics.highlight_mode,
            LyricHighlightMode::WordByWord
        );
        assert_eq!(settings.lyrics.text_size, LyricTextSize::Default);
        assert_eq!(settings.lyrics.alignment, LyricAlignment::Left);
        assert!(settings.lyrics.show_translations);
        assert!(settings.lyrics.lrclib_enabled);
        assert_eq!(
            settings.lyrics.default_companion_tab,
            CompanionDefaultTab::RememberLast
        );
        assert_eq!(settings.playback, PlaybackSettings::default());
        assert!(!settings.playback_behavior.crossfade_enabled);
        assert_eq!(settings.playback_behavior.crossfade_secs, 4);
        assert!(settings.playback_behavior.autoplay_similar);
        assert!(settings.playback_behavior.previous_restarts_track);
        assert_eq!(
            settings.playback_behavior.track_click_behavior,
            TrackClickBehavior::ReplaceQueue
        );
        assert_eq!(
            settings.output,
            OutputDspSettings {
                output_device: None,
                exclusive_mode: false,
                auto_sample_rate: false,

                mono_audio: false,
                balance: 0,
                eq_enabled: false,
                eq_preset: EqPreset::Flat,
                eq_preamp_db: 0,
                eq_bands_db: [0; 10],
            }
        );
        assert!(!settings.library.auto_add_favorites_to_library);
        assert_eq!(
            settings.library.default_sort,
            LibrarySortOrder::RecentlyAdded
        );
        assert!(settings.library.group_compilations);
        assert!(settings.library.ignore_leading_articles);
        assert_eq!(
            settings.library.default_search_scope,
            SearchScope::AppleMusic
        );
        assert!(!settings.integrations.discord_rpc);
        assert!(settings.integrations.discord_hide_when_paused);
        assert!(!settings.integrations.scrobbling_enabled);
        assert!(settings.integrations.use_listening_history);
        assert!(!settings.integrations.private_session);
        assert_eq!(settings.storage.max_audio_cache_mb, 2048);
        assert_eq!(settings.keybindings.seek_step_secs, 10);
        assert_eq!(settings.keybindings.volume_step_pct, 5);
    }

    #[test]
    fn legacy_launch_resume_setting_restores_the_session() {
        let behavior = StartupBehavior::deserialize(
            serde::de::value::StrDeserializer::<Error>::new("restore_and_resume"),
        )
        .unwrap();
        assert_eq!(behavior, StartupBehavior::RestoreLastSession);
    }

    #[test]
    fn legacy_ambient_backdrop_modes_deserialize_as_booleans() {
        for (mode, expected) in [("off", false), ("dynamic", true), ("subtle", true)] {
            let fields = [("ambient_backdrop", mode)];
            let appearance = AppearanceSettings::deserialize(MapDeserializer::<_, Error>::new(
                fields.into_iter(),
            ))
            .unwrap();
            assert_eq!(appearance.ambient_backdrop, expected);
            assert_eq!(appearance.favorite_icon, FavoriteIconStyle::Star);
        }
    }

    #[test]
    fn favorite_icon_style_loads_from_appearance_settings() {
        let appearance = AppearanceSettings::deserialize(MapDeserializer::<_, Error>::new(
            [("favorite_icon", "heart")].into_iter(),
        ))
        .unwrap();
        assert_eq!(appearance.favorite_icon, FavoriteIconStyle::Heart);
    }

    #[test]
    fn partial_sidebar_settings_keep_defaults() {
        let fields = [("home", false), ("all_playlists", false)];
        let entries =
            SidebarVisibility::deserialize(MapDeserializer::<_, Error>::new(fields.into_iter()))
                .unwrap();
        assert_eq!(entries.enabled_count(), 8);
        assert_eq!(
            entries,
            SidebarVisibility {
                home: false,
                all_playlists: false,
                ..SidebarVisibility::default()
            }
        );
    }

    #[test]
    fn reset_section_preserves_other_settings() {
        let mut settings = AppSettings::default();
        settings.general.startup_behavior = StartupBehavior::OpenHome;
        settings.appearance.increase_contrast = true;
        settings.appearance.reduce_motion = true;
        settings.appearance.favorite_icon = FavoriteIconStyle::Heart;
        settings.lyrics.show_translations = false;
        settings.lyrics.lrclib_enabled = false;
        settings.keybindings.seek_step_secs = 15;
        settings.playback.atmos = AtmosMode::Off;
        settings.playback_behavior.crossfade_enabled = true;
        settings.output.balance = 50;
        settings.library.group_compilations = false;
        settings.integrations.private_session = true;
        settings.storage.max_audio_cache_mb = 512;

        let defaults = AppSettings::default();
        let cases: [(SettingsSection, AppSettings); 10] = [
            (
                SettingsSection::General,
                AppSettings {
                    general: defaults.general.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Appearance,
                AppSettings {
                    appearance: defaults.appearance.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Lyrics,
                AppSettings {
                    lyrics: defaults.lyrics.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Keybindings,
                AppSettings {
                    keybindings: defaults.keybindings.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Audio,
                AppSettings {
                    playback: defaults.playback,
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Playback,
                AppSettings {
                    playback_behavior: defaults.playback_behavior.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Output,
                AppSettings {
                    output: defaults.output.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Library,
                AppSettings {
                    library: defaults.library.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Integrations,
                AppSettings {
                    integrations: defaults.integrations.clone(),
                    ..settings.clone()
                },
            ),
            (
                SettingsSection::Storage,
                AppSettings {
                    storage: defaults.storage.clone(),
                    ..settings.clone()
                },
            ),
        ];
        for (section, expected) in cases {
            let mut actual = settings.clone();
            actual.reset_section(section);
            assert_eq!(actual, expected, "{section:?}");
        }
        settings.reset_all();
        assert_eq!(settings, defaults);
    }
}

#[cfg(test)]
mod customization_tests {
    use super::*;
    #[test]
    fn ordering_keeps_hidden_items_and_repairs_partial_orders() {
        use SidebarItem::*;
        let mut a = AppearanceSettings {
            sidebar_order: vec![Radio, Radio, Albums],
            ..Default::default()
        };
        Radio.set_visible(&mut a.sidebar_entries, false);
        a.move_item(Home, New);
        assert_eq!(a.ordered_items(SidebarItem::GROUPS[0]), [Radio, New, Home]);
        a.move_item(Home, Albums);
        assert_eq!(a.ordered_items(SidebarItem::GROUPS[0]), [Radio, New, Home]);
        a.move_item(Home, Radio);
        assert_eq!(a.ordered_items(SidebarItem::GROUPS[0]), [Home, Radio, New]);
        assert_eq!(a.sidebar_order.len(), 10);
        assert_eq!(a.sidebar_order[3], Albums);
        assert!(!Radio.visible(&a.sidebar_entries));
    }
    #[test]
    fn shortcuts_reject_conflicts_and_restore_defaults() {
        use Shortcut::*;
        let mut k = KeybindingSettings::default();
        assert_eq!(k.bind(Mute, "space"), Err(PlayPause));
        k.bind(PlayPause, "shift-p").unwrap();
        assert_eq!(k.action("space"), None);
        assert_eq!(k.action("shift-p"), Some(PlayPause));
        k.bind(PlayPause, "space").unwrap();
        assert_eq!(k, KeybindingSettings::default());
    }
}
