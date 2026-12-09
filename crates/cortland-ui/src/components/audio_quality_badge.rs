use crate::{
    assets::CortlandIcon,
    components::glass::icon_wh,
    theme::{AUDIO_QUALITY_LINE_HEIGHT, AUDIO_QUALITY_TEXT_SIZE, CortlandTheme},
};
use cortland_core::AudioQuality;
use gpui_kit::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum AudioQualityBadge {
    Atmos,
    Lossless(&'static str),
}

impl AudioQualityBadge {
    pub(crate) fn for_quality(quality: AudioQuality) -> Option<Self> {
        match quality {
            AudioQuality::DolbyAtmos => Some(Self::Atmos),
            AudioQuality::Lossless { .. } | AudioQuality::HiResLossless { .. } => {
                Some(Self::Lossless(quality.badge_label()))
            }
            AudioQuality::Aac256 | AudioQuality::LossyStereo | AudioQuality::DolbyAudio => None,
        }
    }

    pub(crate) fn glyph(self) -> CortlandIcon {
        match self {
            Self::Atmos => CortlandIcon::DolbyMark,
            Self::Lossless(_) => CortlandIcon::LosslessWave,
        }
    }

    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Atmos => AudioQuality::DolbyAtmos.badge_label(),
            Self::Lossless(label) => label,
        }
    }

    pub(crate) fn wordmark(self, theme: CortlandTheme) -> Div {
        let color = theme.text_secondary;
        let row = div().flex().items_center().h(AUDIO_QUALITY_LINE_HEIGHT);
        match self {
            Self::Atmos => row.child(icon_wh(CortlandIcon::DolbyAtmos, px(78.), px(12.6), color)),
            Self::Lossless(label) => row
                .gap_1()
                .text_size(AUDIO_QUALITY_TEXT_SIZE)
                .line_height(AUDIO_QUALITY_LINE_HEIGHT)
                .font_weight(FontWeight::NORMAL)
                .text_color(color)
                .child(icon_wh(self.glyph(), px(15.5), px(10.5), color))
                .child(label),
        }
    }
}
