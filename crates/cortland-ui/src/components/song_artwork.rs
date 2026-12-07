use super::{
    glass::{ArtworkReveal, cover_image},
    playback_glyph::{PlaybackGlyph, PlaybackIndicator},
};
use crate::{
    artwork::CoverArt,
    theme::{CortlandTheme, SONG_ARTWORK_DIM, SONG_ARTWORK_GLYPH},
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::Duration;

#[derive(IntoElement)]
pub(crate) struct SongArtwork {
    pub(crate) id: SharedString,
    pub(crate) cover: CoverArt,
    pub(crate) size: Pixels,
    pub(crate) theme: CortlandTheme,
    pub(crate) glyph: PlaybackGlyph,
}

impl SongArtwork {
    pub(crate) fn revealed(self, placeholder: std::sync::Arc<Image>) -> ArtworkReveal {
        ArtworkReveal::new(
            self.id.clone(),
            self.cover.image.clone(),
            placeholder,
            self.size,
            px(7.),
            self.theme,
        )
        .content(self)
    }
}

impl RenderOnce for SongArtwork {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let dim = spring(
            (self.id.clone(), "artwork-dim"),
            f32::from(!matches!(self.glyph, PlaybackGlyph::Hidden)),
            Spring::new(Duration::from_millis(180)).with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        cover_image(
            self.cover.image,
            self.size,
            Pixels::ZERO,
            &self.theme,
            false,
        )
        .relative()
        .when(dim > 0., |art| {
            art.child(
                div()
                    .absolute()
                    .inset_0()
                    .opacity(dim * SONG_ARTWORK_DIM)
                    .child(img(self.cover.shade).size_full()),
            )
        })
        .child(PlaybackIndicator {
            id: self.id,
            glyph: self.glyph,
            size: px(15.),
            color: SONG_ARTWORK_GLYPH,
            reduce_motion: self.theme.reduce_motion,
            waveform_gradient: Some(self.cover.waveform_gradient),
            waveform_on_artwork: true,
        })
    }
}
