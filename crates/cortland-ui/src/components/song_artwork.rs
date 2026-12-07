use super::{
    glass::{ArtworkReveal, cover_image},
    playback_glyph::{PlaybackGlyph, PlaybackIndicator},
    viewport_visual::viewport_visual,
};
use crate::{
    artwork::{CoverArt, CoverImage},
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
    pub(crate) fn revealed(self, placeholder: CoverImage) -> impl IntoElement {
        viewport_visual(self.size, move || {
            ArtworkReveal::new(
                self.id.clone(),
                self.cover.image.clone(),
                placeholder,
                self.size,
                px(7.),
                self.theme,
            )
            .content(self)
            .into_any_element()
        })
    }
}

impl RenderOnce for SongArtwork {
    fn render(self, window: &mut Window, _: &mut App) -> impl IntoElement {
        cover_image(
            self.cover.image.clone(),
            self.size,
            Pixels::ZERO,
            &self.theme,
            false,
        )
        .relative()
        .child(PlaybackArtworkOverlay {
            id: self.id,
            artwork: Some(self.cover),
            size: playback_glyph_size(self.size, window.rem_size()),
            theme: self.theme,
            glyph: self.glyph,
        })
    }
}

pub(crate) fn playback_glyph_size(artwork: Pixels, rem: Pixels) -> Pixels {
    (artwork * 0.25)
        .max(px(15.))
        .min(rems(1.5).to_pixels(rem).max(px(15.)))
}

#[derive(IntoElement)]
pub(crate) struct PlaybackArtworkOverlay {
    pub(crate) id: SharedString,
    pub(crate) artwork: Option<CoverArt>,
    pub(crate) size: Pixels,
    pub(crate) theme: CortlandTheme,
    pub(crate) glyph: PlaybackGlyph,
}

impl RenderOnce for PlaybackArtworkOverlay {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let reduce_motion = self.theme.reduce_motion || cx.reduce_motion();
        let dim = spring(
            (self.id.clone(), "artwork-dim"),
            f32::from(!matches!(self.glyph, PlaybackGlyph::Hidden)),
            Spring::new(Duration::from_millis(180)).with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let waveform_gradient = self
            .artwork
            .as_ref()
            .map_or([(SONG_ARTWORK_GLYPH, SONG_ARTWORK_GLYPH); 6], |artwork| {
                artwork.waveform_gradient
            });
        div()
            .absolute()
            .inset_0()
            .when_some(self.artwork.filter(|_| dim > 0.), |art, artwork| {
                art.child(
                    div()
                        .absolute()
                        .inset_0()
                        .opacity(dim * SONG_ARTWORK_DIM)
                        .child(img(artwork.shade).size_full()),
                )
            })
            .child(PlaybackIndicator {
                id: self.id,
                glyph: self.glyph,
                size: self.size,
                color: SONG_ARTWORK_GLYPH,
                reduce_motion,
                waveform_gradient: Some(waveform_gradient),
                waveform_on_artwork: true,
            })
    }
}
