use cortland_core::FavoriteIconStyle;
use gpui_kit::{
    App, AssetSource, Result, SharedString,
    assets::{AllAssets, IconName},
};
use std::borrow::Cow;

const CORTLAND_DISPLAY_REGULAR: &[u8] =
    include_bytes!("../assets/fonts/CortlandDisplay-Regular.ttf");
const CORTLAND_DISPLAY_MEDIUM: &[u8] = include_bytes!("../assets/fonts/CortlandDisplay-Medium.ttf");
const CORTLAND_DISPLAY_SEMIBOLD: &[u8] =
    include_bytes!("../assets/fonts/CortlandDisplay-SemiBold.ttf");
const CORTLAND_DISPLAY_BOLD: &[u8] = include_bytes!("../assets/fonts/CortlandDisplay-Bold.ttf");

const CORTLAND_UI_REGULAR: &[u8] = include_bytes!("../assets/fonts/CortlandUI-Regular.ttf");
const CORTLAND_UI_MEDIUM: &[u8] = include_bytes!("../assets/fonts/CortlandUI-Medium.ttf");
const CORTLAND_UI_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/CortlandUI-SemiBold.ttf");
const CORTLAND_UI_BOLD: &[u8] = include_bytes!("../assets/fonts/CortlandUI-Bold.ttf");

pub(crate) const INLINE_BADGE_FONT: &str = "Cortland Inline Badge";
const CORTLAND_INLINE_BADGE: &[u8] =
    include_bytes!("../assets/fonts/CortlandInlineBadge-Regular.ttf");

/// Registers the bundled Cortland typefaces and inline badge glyph.
fn bundled_fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(CORTLAND_DISPLAY_REGULAR),
        Cow::Borrowed(CORTLAND_DISPLAY_MEDIUM),
        Cow::Borrowed(CORTLAND_DISPLAY_SEMIBOLD),
        Cow::Borrowed(CORTLAND_DISPLAY_BOLD),
        Cow::Borrowed(CORTLAND_UI_REGULAR),
        Cow::Borrowed(CORTLAND_UI_MEDIUM),
        Cow::Borrowed(CORTLAND_UI_SEMIBOLD),
        Cow::Borrowed(CORTLAND_UI_BOLD),
        Cow::Borrowed(CORTLAND_INLINE_BADGE),
    ]
}

pub fn register_fonts(cx: &App) {
    cx.text_system()
        .add_fonts(bundled_fonts())
        .expect("failed to register bundled Cortland Sans fonts");
}

/// Serves Cortland's bundled artwork and glyphs before the standard UI assets.
pub struct CortlandAssets;

pub const APPLE_MUSIC_WORDMARK: &str = "cortland/brand/apple-music.svg";
pub const CORTLAND_MARK: &str = "cortland/brand/cortland-mark.svg";
pub const CORTLAND_GLASS_RIBBON: &str = "cortland/brand/ribbon-glass.png";

const CUSTOM_ASSETS: &[(&str, &[u8])] = &[
    (
        APPLE_MUSIC_WORDMARK,
        include_bytes!("../assets/brand/apple-music.svg"),
    ),
    (
        CORTLAND_MARK,
        include_bytes!("../assets/brand/cortland-mark.svg"),
    ),
    (
        CORTLAND_GLASS_RIBBON,
        include_bytes!("../assets/brand/cortland-ribbon-glass.png"),
    ),
    (
        "cortland/infinity.svg",
        include_bytes!("../assets/icons/infinity.svg"),
    ),
    (
        "cortland/play-filled.svg",
        include_bytes!("../assets/icons/play-filled.svg"),
    ),
    (
        "cortland/pause-filled.svg",
        include_bytes!("../assets/icons/pause-filled.svg"),
    ),
    (
        "cortland/skip-back-filled.svg",
        include_bytes!("../assets/icons/skip-back-filled.svg"),
    ),
    (
        "cortland/skip-forward-filled.svg",
        include_bytes!("../assets/icons/skip-forward-filled.svg"),
    ),
    (
        "cortland/add-to-playlist.svg",
        include_bytes!("../assets/icons/add-to-playlist.svg"),
    ),
    (
        "cortland/dolby-atmos.svg",
        include_bytes!("../assets/icons/dolby-atmos.svg"),
    ),
    (
        "cortland/dolby-mark.svg",
        include_bytes!("../assets/icons/dolby-mark.svg"),
    ),
    (
        "cortland/apple-digital-master.svg",
        include_bytes!("../assets/icons/apple-digital-master.svg"),
    ),
    (
        "cortland/lossless-wave.svg",
        include_bytes!("../assets/icons/lossless-wave.svg"),
    ),
    (
        "cortland/lyrics-filled.svg",
        include_bytes!("../assets/icons/lyrics-filled.svg"),
    ),
    (
        "cortland/lyrics-outline.svg",
        include_bytes!("../assets/icons/lyrics-outline.svg"),
    ),
    (
        "cortland/new-grid.svg",
        include_bytes!("../assets/icons/new-grid.svg"),
    ),
    (
        "cortland/volume-high.svg",
        include_bytes!("../assets/icons/volume-high.svg"),
    ),
    (
        "cortland/volume-low.svg",
        include_bytes!("../assets/icons/volume-low.svg"),
    ),
    (
        "cortland/volume-mute.svg",
        include_bytes!("../assets/icons/volume-mute.svg"),
    ),
    (
        "cortland/volume-speaker.svg",
        include_bytes!("../assets/icons/volume-speaker.svg"),
    ),
    (
        "cortland/volume-wave-1.svg",
        include_bytes!("../assets/icons/volume-wave-1.svg"),
    ),
    (
        "cortland/volume-wave-2.svg",
        include_bytes!("../assets/icons/volume-wave-2.svg"),
    ),
    (
        "cortland/volume-x.svg",
        include_bytes!("../assets/icons/volume-x.svg"),
    ),
    (
        "cortland/queue-list.svg",
        include_bytes!("../assets/icons/queue-list.svg"),
    ),
    (
        "cortland/heart-outline.svg",
        include_bytes!("../assets/icons/heart-outline.svg"),
    ),
    (
        "cortland/heart-filled.svg",
        include_bytes!("../assets/icons/heart-filled.svg"),
    ),
];

impl AssetSource for CortlandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = CUSTOM_ASSETS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = AllAssets.list(path)?;
        for (asset_path, _) in CUSTOM_ASSETS {
            if asset_path.starts_with(path) {
                items.push(SharedString::from(*asset_path));
            }
        }
        Ok(items)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CortlandIcon {
    Play,
    Pause,
    SkipBack,
    SkipForward,
    Shuffle,
    Repeat,
    RepeatOne,
    Infinity,
    DolbyAtmos,
    DolbyMark,
    AppleDigitalMaster,
    LosslessWave,
    LyricsFilled,
    LyricsOutline,
    QueueList,
    VolumeHigh,
    VolumeLow,
    VolumeMute,
    VolumeSpeaker,
    VolumeWave1,
    VolumeWave2,
    VolumeX,
    Home,
    NewGrid,
    Radio,
    Pin,
    PinOff,
    AddToPlaylist,
    ListMinus,
    ThumbsDown,
    Clock,
    Artists,
    Albums,
    Songs,
    MadeForYou,
    AllPlaylists,
    Folder,
    User,
    ArrowLeft,
    ChevronLeft,
    ChevronDown,
    ChevronRight,
    ChevronUp,
    Share,
    Link,
    ExternalLink,
    Ellipsis,
    Settings,
    Search,
    Sidebar,
    AddToLibrary,
    Plus,
    Check,
    Close,
    Maximize,
    Minimize,
    AudioLines,
    Info,
    StarOutline,
    StarFilled,
    HeartOutline,
    HeartFilled,
    Calendar,
    Birthday,
    Location,
    SlidersHorizontal,
    Pencil,
    Palette,
    Keyboard,
    Speaker,
    RotateCcw,
    HardDrive,
    Plug,
    Eye,
    Shield,
    Sparkles,
    Headphones,
    Library,
    BookOpen,
    Disc3,
    Accessibility,
    LogOut,
    Trash,
    Sun,
    Moon,
    Monitor,
}

impl CortlandIcon {
    pub(crate) fn favorite(style: FavoriteIconStyle, filled: bool) -> Self {
        match (style, filled) {
            (FavoriteIconStyle::Star, false) => Self::StarOutline,
            (FavoriteIconStyle::Star, true) => Self::StarFilled,
            (FavoriteIconStyle::Heart, false) => Self::HeartOutline,
            (FavoriteIconStyle::Heart, true) => Self::HeartFilled,
        }
    }

    pub(crate) fn library_save(saved: bool) -> Self {
        if saved {
            Self::Check
        } else {
            Self::AddToLibrary
        }
    }

    pub fn path(self) -> SharedString {
        match self {
            Self::Play => "cortland/play-filled.svg".into(),
            Self::Pause => "cortland/pause-filled.svg".into(),
            Self::SkipBack => "cortland/skip-back-filled.svg".into(),
            Self::SkipForward => "cortland/skip-forward-filled.svg".into(),
            Self::AddToPlaylist => "cortland/add-to-playlist.svg".into(),
            Self::DolbyAtmos => "cortland/dolby-atmos.svg".into(),
            Self::DolbyMark => "cortland/dolby-mark.svg".into(),
            Self::AppleDigitalMaster => "cortland/apple-digital-master.svg".into(),
            Self::LosslessWave => "cortland/lossless-wave.svg".into(),
            Self::LyricsFilled => "cortland/lyrics-filled.svg".into(),
            Self::LyricsOutline => "cortland/lyrics-outline.svg".into(),
            Self::QueueList => "cortland/queue-list.svg".into(),
            Self::VolumeHigh => "cortland/volume-high.svg".into(),
            Self::VolumeLow => "cortland/volume-low.svg".into(),
            Self::VolumeMute => "cortland/volume-mute.svg".into(),
            Self::VolumeSpeaker => "cortland/volume-speaker.svg".into(),
            Self::VolumeWave1 => "cortland/volume-wave-1.svg".into(),
            Self::VolumeWave2 => "cortland/volume-wave-2.svg".into(),
            Self::VolumeX => "cortland/volume-x.svg".into(),
            Self::NewGrid => "cortland/new-grid.svg".into(),
            Self::HeartOutline => "cortland/heart-outline.svg".into(),
            Self::HeartFilled => "cortland/heart-filled.svg".into(),
            Self::Infinity => "cortland/infinity.svg".into(),
            Self::Shuffle => IconName::Shuffle.path(),
            Self::Repeat => IconName::Repeat.path(),
            Self::RepeatOne => IconName::Repeat1.path(),
            Self::Home => IconName::House.path(),
            Self::Radio => IconName::Radio.path(),
            Self::Pin => IconName::Pin.path(),
            Self::PinOff => IconName::PinOff.path(),
            Self::ListMinus => IconName::ListMinus.path(),
            Self::ThumbsDown => IconName::ThumbsDown.path(),
            Self::Clock => IconName::Clock.path(),
            Self::Artists => IconName::MicVocal.path(),
            Self::Albums => IconName::DiscAlbum.path(),
            Self::Songs => IconName::Music.path(),
            Self::MadeForYou => IconName::UserRound.path(),
            Self::AllPlaylists => IconName::ListMusic.path(),
            Self::Folder => IconName::Folder.path(),
            Self::User => IconName::User.path(),
            Self::ArrowLeft => IconName::ArrowLeft.path(),
            Self::ChevronLeft => IconName::ChevronLeft.path(),
            Self::ChevronDown => IconName::ChevronDown.path(),
            Self::ChevronRight => IconName::ChevronRight.path(),
            Self::ChevronUp => IconName::ChevronUp.path(),
            Self::Share => IconName::Share.path(),
            Self::Link => IconName::Link2.path(),
            Self::ExternalLink => IconName::ExternalLink.path(),
            Self::Ellipsis => IconName::Ellipsis.path(),
            Self::Settings => IconName::Settings.path(),
            Self::Search => IconName::Search.path(),
            Self::Sidebar => IconName::PanelLeft.path(),
            Self::AddToLibrary | Self::Plus => IconName::Plus.path(),
            Self::Check => IconName::Check.path(),
            Self::Close => IconName::X.path(),
            Self::Maximize => IconName::Maximize.path(),
            Self::Minimize => IconName::Minimize.path(),
            Self::AudioLines => IconName::AudioLines.path(),
            Self::Info => IconName::Info.path(),
            Self::StarOutline => IconName::Star.path(),
            Self::StarFilled => IconName::StarFill.path(),
            Self::Calendar => IconName::Calendar.path(),
            Self::Birthday => IconName::Cake.path(),
            Self::Location => IconName::MapPin.path(),
            Self::SlidersHorizontal => IconName::SlidersHorizontal.path(),
            Self::Pencil => IconName::Pencil.path(),
            Self::Palette => IconName::Palette.path(),
            Self::Keyboard => IconName::Keyboard.path(),
            Self::Speaker => IconName::Speaker.path(),
            Self::RotateCcw => IconName::RotateCcw.path(),
            Self::HardDrive => IconName::HardDrive.path(),
            Self::Plug => IconName::Plug.path(),
            Self::Eye => IconName::Eye.path(),
            Self::Shield => IconName::Shield.path(),
            Self::Sparkles => IconName::Sparkles.path(),
            Self::Headphones => IconName::Headphones.path(),
            Self::Library => IconName::Library.path(),
            Self::BookOpen => IconName::BookOpen.path(),
            Self::Disc3 => IconName::Disc3.path(),
            Self::Accessibility => IconName::Accessibility.path(),
            Self::LogOut => IconName::LogOut.path(),
            Self::Trash => IconName::Trash.path(),
            Self::Sun => IconName::Sun.path(),
            Self::Moon => IconName::Moon.path(),
            Self::Monitor => IconName::Monitor.path(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_cortland_icon_resolves_to_valid_svg_bytes() {
        let all = [
            CortlandIcon::Play,
            CortlandIcon::Pause,
            CortlandIcon::SkipBack,
            CortlandIcon::SkipForward,
            CortlandIcon::Shuffle,
            CortlandIcon::Repeat,
            CortlandIcon::RepeatOne,
            CortlandIcon::Infinity,
            CortlandIcon::DolbyAtmos,
            CortlandIcon::DolbyMark,
            CortlandIcon::AppleDigitalMaster,
            CortlandIcon::LosslessWave,
            CortlandIcon::LyricsFilled,
            CortlandIcon::LyricsOutline,
            CortlandIcon::QueueList,
            CortlandIcon::VolumeHigh,
            CortlandIcon::VolumeLow,
            CortlandIcon::VolumeMute,
            CortlandIcon::VolumeSpeaker,
            CortlandIcon::VolumeWave1,
            CortlandIcon::VolumeWave2,
            CortlandIcon::VolumeX,
            CortlandIcon::Home,
            CortlandIcon::NewGrid,
            CortlandIcon::Radio,
            CortlandIcon::Pin,
            CortlandIcon::PinOff,
            CortlandIcon::AddToPlaylist,
            CortlandIcon::ListMinus,
            CortlandIcon::ThumbsDown,
            CortlandIcon::Clock,
            CortlandIcon::Artists,
            CortlandIcon::Albums,
            CortlandIcon::Songs,
            CortlandIcon::MadeForYou,
            CortlandIcon::AllPlaylists,
            CortlandIcon::Folder,
            CortlandIcon::User,
            CortlandIcon::ArrowLeft,
            CortlandIcon::ChevronLeft,
            CortlandIcon::ChevronDown,
            CortlandIcon::ChevronRight,
            CortlandIcon::ChevronUp,
            CortlandIcon::Share,
            CortlandIcon::Link,
            CortlandIcon::ExternalLink,
            CortlandIcon::Ellipsis,
            CortlandIcon::Settings,
            CortlandIcon::Search,
            CortlandIcon::Sidebar,
            CortlandIcon::AddToLibrary,
            CortlandIcon::Plus,
            CortlandIcon::Check,
            CortlandIcon::Close,
            CortlandIcon::Maximize,
            CortlandIcon::Minimize,
            CortlandIcon::AudioLines,
            CortlandIcon::Info,
            CortlandIcon::StarOutline,
            CortlandIcon::StarFilled,
            CortlandIcon::HeartOutline,
            CortlandIcon::HeartFilled,
            CortlandIcon::Calendar,
            CortlandIcon::Birthday,
            CortlandIcon::Location,
            CortlandIcon::SlidersHorizontal,
            CortlandIcon::Pencil,
            CortlandIcon::Palette,
            CortlandIcon::Keyboard,
            CortlandIcon::Speaker,
            CortlandIcon::RotateCcw,
            CortlandIcon::HardDrive,
            CortlandIcon::Plug,
            CortlandIcon::Eye,
            CortlandIcon::Shield,
            CortlandIcon::Sparkles,
            CortlandIcon::Headphones,
            CortlandIcon::Library,
            CortlandIcon::BookOpen,
            CortlandIcon::Disc3,
            CortlandIcon::Accessibility,
            CortlandIcon::LogOut,
            CortlandIcon::Trash,
            CortlandIcon::Sun,
            CortlandIcon::Moon,
            CortlandIcon::Monitor,
        ];
        for glyph in all {
            let path = glyph.path();
            let data = CortlandAssets
                .load(path.as_ref())
                .expect("asset load succeeds")
                .unwrap_or_else(|| panic!("missing icon asset: {path}"));
            assert!(
                std::str::from_utf8(&data)
                    .expect("utf8 svg")
                    .contains("<svg"),
                "invalid svg at {path}"
            );
        }
    }
    #[cfg(any(target_os = "macos", feature = "renderer-tests"))]
    fn check_unstyled_text(platform: &dyn gpui_kit::PlatformTextSystem) {
        use gpui_kit::{Font, FontRun, TextStyle, font, px};

        platform.add_fonts(bundled_fonts()).unwrap();
        let width = |font: &Font| {
            let text = "Songs, albums and 0123456789";
            let font_id = platform.font_id(font).unwrap();
            let runs = [FontRun {
                font_id,
                len: text.len(),
            }];
            platform.layout_line(text, px(100.), &runs).width
        };
        // A drag preview, tooltip or window root starts from this style.
        let unstyled = width(&TextStyle::default().font());
        assert_eq!(unstyled, width(&font("Cortland Sans UI")));
        assert_ne!(unstyled, width(&font("Cortland Sans Display")));
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn text_without_a_font_uses_the_app_font() {
        check_unstyled_text(&gpui_apple::AppleTextSystem::new());
    }

    #[cfg(feature = "renderer-tests")]
    #[test]
    fn text_without_a_font_uses_the_app_font_with_wgpu() {
        check_unstyled_text(&gpui_wgpu::CosmicTextSystem::new("Helvetica"));
    }
}
