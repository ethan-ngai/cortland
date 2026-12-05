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

const HOST_GROTESK_REGULAR: &[u8] = include_bytes!("../assets/fonts/HostGrotesk-Regular.ttf");
const HOST_GROTESK_MEDIUM: &[u8] = include_bytes!("../assets/fonts/HostGrotesk-Medium.ttf");
const HOST_GROTESK_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/HostGrotesk-SemiBold.ttf");
const HOST_GROTESK_BOLD: &[u8] = include_bytes!("../assets/fonts/HostGrotesk-Bold.ttf");

/// Registers bundled Cortland Sans Display (Cal Sans v2.020 instantiated at opsz=32, GEOM=25,
/// SHRP=65) for display headers/lyrics and Host Grotesk (dark-mode tuned 385/490/590/700)
/// for crisp neo-grotesque UI body text.
pub fn register_fonts(cx: &App) {
    cx.text_system()
        .add_fonts(vec![
            Cow::Borrowed(CORTLAND_DISPLAY_REGULAR),
            Cow::Borrowed(CORTLAND_DISPLAY_MEDIUM),
            Cow::Borrowed(CORTLAND_DISPLAY_SEMIBOLD),
            Cow::Borrowed(CORTLAND_DISPLAY_BOLD),
            Cow::Borrowed(HOST_GROTESK_REGULAR),
            Cow::Borrowed(HOST_GROTESK_MEDIUM),
            Cow::Borrowed(HOST_GROTESK_SEMIBOLD),
            Cow::Borrowed(HOST_GROTESK_BOLD),
        ])
        .expect("failed to register bundled fonts");
}

/// Unified asset source serving Cortland's sculpted Apple-style SVG icons first
/// and falling back to `gpui_kit::assets::AllAssets` for standard UI glyphs.
pub struct CortlandAssets;

const CUSTOM_ICONS: &[(&str, &[u8])] = &[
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
        "cortland/heart-filled.svg",
        include_bytes!("../assets/icons/heart-filled.svg"),
    ),
    (
        "cortland/heart-outline.svg",
        include_bytes!("../assets/icons/heart-outline.svg"),
    ),
    (
        "cortland/dolby-atmos.svg",
        include_bytes!("../assets/icons/dolby-atmos.svg"),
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
        "cortland/queue-list.svg",
        include_bytes!("../assets/icons/queue-list.svg"),
    ),
    (
        "cortland/star-square.svg",
        include_bytes!("../assets/icons/star-square.svg"),
    ),
];

impl AssetSource for CortlandAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = CUSTOM_ICONS.iter().find(|(p, _)| *p == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        AllAssets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut items = AllAssets.list(path)?;
        for (icon_path, _) in CUSTOM_ICONS {
            if icon_path.starts_with(path) {
                items.push(SharedString::from(*icon_path));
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
    HeartFilled,
    HeartOutline,
    DolbyAtmos,
    LosslessWave,
    LyricsFilled,
    LyricsOutline,
    QueueList,
    VolumeHigh,
    VolumeLow,
    VolumeMute,
    Home,
    NewGrid,
    Radio,
    Pin,
    Clock,
    Artists,
    Albums,
    Songs,
    MadeForYou,
    AllPlaylists,
    StarSquare,
    Folder,
    User,
    ChevronLeft,
    ChevronDown,
    ChevronRight,
    Share,
    Ellipsis,
    Search,
    Plus,
    Check,
    Close,
    AudioLines,
}

impl CortlandIcon {
    pub fn path(self) -> SharedString {
        match self {
            Self::Play => "cortland/play-filled.svg".into(),
            Self::Pause => "cortland/pause-filled.svg".into(),
            Self::SkipBack => "cortland/skip-back-filled.svg".into(),
            Self::SkipForward => "cortland/skip-forward-filled.svg".into(),
            Self::HeartFilled => "cortland/heart-filled.svg".into(),
            Self::HeartOutline => "cortland/heart-outline.svg".into(),
            Self::DolbyAtmos => "cortland/dolby-atmos.svg".into(),
            Self::LosslessWave => "cortland/lossless-wave.svg".into(),
            Self::LyricsFilled => "cortland/lyrics-filled.svg".into(),
            Self::LyricsOutline => "cortland/lyrics-outline.svg".into(),
            Self::QueueList => "cortland/queue-list.svg".into(),
            Self::VolumeHigh => "cortland/volume-high.svg".into(),
            Self::VolumeLow => "cortland/volume-low.svg".into(),
            Self::VolumeMute => "cortland/volume-mute.svg".into(),
            Self::NewGrid => "cortland/new-grid.svg".into(),
            Self::StarSquare => "cortland/star-square.svg".into(),
            Self::Shuffle => IconName::Shuffle.path(),
            Self::Repeat => IconName::Repeat.path(),
            Self::RepeatOne => IconName::Repeat1.path(),
            Self::Home => IconName::House.path(),
            Self::Radio => IconName::Radio.path(),
            Self::Pin => IconName::Pin.path(),
            Self::Clock => IconName::Clock.path(),
            Self::Artists => IconName::MicVocal.path(),
            Self::Albums => IconName::DiscAlbum.path(),
            Self::Songs => IconName::Music.path(),
            Self::MadeForYou => IconName::UserRound.path(),
            Self::AllPlaylists => IconName::ListMusic.path(),
            Self::Folder => IconName::Folder.path(),
            Self::User => IconName::User.path(),
            Self::ChevronLeft => IconName::ChevronLeft.path(),
            Self::ChevronDown => IconName::ChevronDown.path(),
            Self::ChevronRight => IconName::ChevronRight.path(),
            Self::Share => IconName::Share.path(),
            Self::Ellipsis => IconName::Ellipsis.path(),
            Self::Search => IconName::Search.path(),
            Self::Plus => IconName::Plus.path(),
            Self::Check => IconName::Check.path(),
            Self::Close => IconName::X.path(),
            Self::AudioLines => IconName::AudioLines.path(),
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
            CortlandIcon::HeartFilled,
            CortlandIcon::HeartOutline,
            CortlandIcon::DolbyAtmos,
            CortlandIcon::LosslessWave,
            CortlandIcon::LyricsFilled,
            CortlandIcon::LyricsOutline,
            CortlandIcon::QueueList,
            CortlandIcon::VolumeHigh,
            CortlandIcon::VolumeLow,
            CortlandIcon::VolumeMute,
            CortlandIcon::Home,
            CortlandIcon::NewGrid,
            CortlandIcon::Radio,
            CortlandIcon::Pin,
            CortlandIcon::Clock,
            CortlandIcon::Artists,
            CortlandIcon::Albums,
            CortlandIcon::Songs,
            CortlandIcon::MadeForYou,
            CortlandIcon::AllPlaylists,
            CortlandIcon::StarSquare,
            CortlandIcon::Folder,
            CortlandIcon::User,
            CortlandIcon::ChevronLeft,
            CortlandIcon::ChevronDown,
            CortlandIcon::ChevronRight,
            CortlandIcon::Share,
            CortlandIcon::Ellipsis,
            CortlandIcon::Search,
            CortlandIcon::Plus,
            CortlandIcon::Check,
            CortlandIcon::Close,
            CortlandIcon::AudioLines,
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
}
