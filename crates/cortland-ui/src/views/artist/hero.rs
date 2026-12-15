use crate::{
    app::CortlandApp,
    artwork::{CoverImage, FullscreenCover, HeroFraming},
    components::{
        fullscreen_backdrop::{FullscreenEdgeColors, artwork_handoff, artwork_spill},
        motion_artwork::{MotionArtwork, MotionArtworkShape},
        now_playing_dock::fade_detail,
        scroll_edge_blur::ScrollEdgeSurface,
    },
    theme::{ARTIST_HERO_EDGE_LENGTH, CortlandTheme},
};
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::sync::{Arc, Mutex};

pub(super) fn base_height(width: f32) -> f32 {
    if width < 560. {
        268.
    } else if width < 760. {
        304.
    } else {
        352.
    }
}

pub(super) fn wide_layout(width: f32, rem: Pixels) -> (f32, f32) {
    let inset = f32::from(ARTIST_HERO_EDGE_LENGTH.to_pixels(rem)) * 0.65;
    (
        base_height(width).max((width * 0.45).min(500.)) + inset,
        inset,
    )
}

#[derive(Default)]
struct Poster {
    request: Option<(CoverImage, HeroFraming)>,
    frame: Option<FullscreenCover>,
    task: Option<Task<()>>,
}

pub(crate) struct ArtistScene {
    pub still: FullscreenCover,
    motion: Option<FullscreenCover>,
    opacity: f32,
    still_opacity: f32,
    viewport: Option<Div>,
}

impl ArtistScene {
    pub fn prepare(app: &CortlandApp, window: &mut Window, cx: &mut App) -> Option<Self> {
        let source = app.artist_hero()?.still.clone();
        let id = app.active_artist()?.id.clone();
        let width = app.viewport_metrics(window).stage_w;
        let (height, _) = wide_layout(width, window.rem_size());
        let theme = app.theme();
        let framing = HeroFraming {
            aspect: width / height,
            scrim: theme.artwork_scrim,
        };
        let poster = window.use_keyed_state(
            (
                ElementId::from("artist-poster"),
                SharedString::from(id.clone()),
            ),
            cx,
            |_, _| Poster::default(),
        );
        // Keep the last crop visible while a resize settles. Cancel superseded work.
        let still = poster.update(cx, |state, cx| {
            if state.request.as_ref() != Some(&(source.clone(), framing)) {
                state.request = Some((source.clone(), framing));
                let resizing = state.frame.is_some();
                state.task = Some(cx.spawn(async move |this, cx| {
                    if resizing {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(60))
                            .await;
                    }
                    let frame = cx
                        .background_executor()
                        .spawn(async move { framing.poster(&source) })
                        .await;
                    let _ = this.update(cx, |state, cx| {
                        state.frame = Some(frame);
                        cx.notify();
                    });
                }));
            }
            state.frame.clone()
        })?;
        let mut motion = None;
        let viewport = app.artist_motion_source(cx).map(|(provider, url)| {
            let key = SharedString::from(url);
            let presented = window.use_keyed_state(
                (ElementId::from("artist-frame"), key.clone()),
                cx,
                |_, _| None,
            );
            let crop =
                window.use_keyed_state((ElementId::from("artist-framing"), key), cx, |_, _| {
                    Arc::new(Mutex::new(framing))
                });
            let crop = crop.read(cx).clone();
            *crop.lock().unwrap() = framing;
            motion = presented.read(cx).clone();
            MotionArtwork::in_viewport(
                "artist-motion".into(),
                provider,
                url.to_owned(),
                MotionArtworkShape::Artist(presented, crop),
                0.,
                window,
                cx,
            )
        });
        let (motion, opacity, still_opacity) = artwork_handoff(
            &id,
            motion.as_ref(),
            !theme.reduce_motion && !cx.reduce_motion(),
            window,
            cx,
        );
        Some(Self {
            still,
            motion,
            opacity,
            still_opacity,
            viewport,
        })
    }

    pub fn blend_motion(&self, stops: [Hsla; 2], theme: CortlandTheme) -> [Hsla; 2] {
        let Some(frame) = &self.motion else {
            return stops;
        };
        let live = theme.fullscreen_ambient(frame.backdrop.tones);
        std::array::from_fn(|i| stops[i].blend(live[i].alpha(self.opacity)))
    }

    pub(super) fn scroll_surface(
        &self,
        scroll: &ScrollHandle,
        height: f32,
        theme: CortlandTheme,
        window_edge: f32,
    ) -> ScrollEdgeSurface {
        let artwork = Bounds::new(
            scroll.bounds().origin + scroll.offset(),
            size(scroll.bounds().size.width, px(height)),
        );
        ScrollEdgeSurface::Fullscreen(std::rc::Rc::new(FullscreenEdgeColors {
            still: Some(self.still.backdrop.clone()),
            motion: self.motion.as_ref().map(|frame| frame.backdrop.clone()),
            artwork,
            motion_opacity: self.opacity,
            window_edge,
            theme,
        }))
    }

    pub(super) fn render(
        self,
        theme: CortlandTheme,
        window_edge: f32,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let layer = |frame: &FullscreenCover| {
            div()
                .absolute()
                .inset_0()
                .when(theme.fullscreen_spill_opacity() > 0., |layer| {
                    let opacity = theme.fullscreen_spill_opacity();
                    layer
                        .child(artwork_spill(&frame.backdrop.spill, opacity))
                        .when(window_edge > 0., |layer| {
                            layer.children(
                                frame
                                    .backdrop
                                    .window_spill
                                    .as_ref()
                                    .map(|image| artwork_spill(image, opacity * window_edge)),
                            )
                        })
                })
                .child(
                    img(frame.image.clone())
                        .absolute()
                        .inset_0()
                        .size_full()
                        .object_fit(ObjectFit::Fill),
                )
                .when(window_edge > 0., |layer| {
                    layer.children(frame.window_edge.as_ref().map(|edge| {
                        let fraction =
                            edge.size().width.0 as f32 / frame.image.size().width.0 as f32;
                        img(edge.clone())
                            .absolute()
                            .top_0()
                            .right_0()
                            .h_full()
                            .w(relative(fraction))
                            .object_fit(ObjectFit::Fill)
                            .opacity(window_edge)
                    }))
                })
        };
        div()
            .absolute()
            .inset_0()
            .child(
                fade_detail(
                    "artist-poster-framing",
                    self.still,
                    |old, new| old.image == new.image,
                    !theme.reduce_motion && !cx.reduce_motion(),
                    window,
                    cx,
                    |frame, _, _, _| layer(frame),
                )
                .absolute()
                .inset_0()
                .opacity(self.still_opacity),
            )
            .children(self.motion.map(|frame| layer(&frame).opacity(self.opacity)))
            .children(self.viewport)
    }
}
