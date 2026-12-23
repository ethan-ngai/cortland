//! Lyrics draw in their own cached view, so a word sweep or an auto-follow
//! glide repaints this pane instead of the whole player.
use super::*;

/// Longer than the gap between position samples, which redraw the pane anyway.
const CHANGE_LOOKAHEAD: Duration = Duration::from_millis(300);

#[derive(Clone)]
pub(super) struct PaneProps {
    pub tab_open: bool,
    pub panel_w: f32,
    pub fullscreen: Option<FullscreenCompanion>,
    pub surface: ScrollEdgeSurface,
}

impl PaneProps {
    /// Theme and settings are absent because reading them from the app already
    /// redraws the pane.
    fn draws_like(&self, other: &Self) -> bool {
        self.tab_open == other.tab_open
            && self.panel_w == other.panel_w
            && self.fullscreen == other.fullscreen
            && same_surface(&self.surface, &other.surface)
    }
}

fn same_surface(a: &ScrollEdgeSurface, b: &ScrollEdgeSurface) -> bool {
    match (a, b) {
        (ScrollEdgeSurface::Ambient(a), ScrollEdgeSurface::Ambient(b)) => {
            a.stops == b.stops && a.artwork_field == b.artwork_field
        }
        (ScrollEdgeSurface::Fullscreen(a), ScrollEdgeSurface::Fullscreen(b)) => {
            a.artwork == b.artwork
                && a.motion_opacity == b.motion_opacity
                && a.window_edge == b.window_edge
                && a.still == b.still
                && a.motion == b.motion
        }
        _ => false,
    }
}

pub(super) struct LyricsPane {
    app: WeakEntity<CortlandApp>,
    props: PaneProps,
    scroll: ScrollHandle,
    lines: Arc<Vec<LyricLine>>,
    timeline: Rc<Timeline>,
}

pub(super) fn lyrics_pane(
    props: PaneProps,
    scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let app = cx.weak_entity();
    let state = window.use_keyed_state("lyrics-pane", cx, |_, cx| {
        // Observing the view as keyed state would forward its frames to the root.
        cx.new(|_| LyricsPane {
            app,
            props: props.clone(),
            scroll: scroll.clone(),
            lines: Arc::default(),
            timeline: Rc::default(),
        })
    });
    let pane = state.read(cx).clone();
    if !pane.read(cx).props.draws_like(&props) {
        pane.update(cx, |pane, cx| {
            pane.props = props;
            cx.notify();
        });
    }
    pane.cached(StyleRefinement::default().size_full())
}

impl Render for LyricsPane {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(app) = self.app.upgrade() else {
            return div();
        };
        let state = app.read(cx);
        // Redraw for position samples that leave the rest of the player alone.
        state.playback_progress().read(cx);
        let lines = state.shared_lyrics(&self.lines);
        if !Arc::ptr_eq(&lines, &self.lines) {
            self.timeline = Rc::new(Timeline::new(&lines));
            self.lines = lines;
        }
        let playback = state.playback_state();
        let clock = clock::LyricClock::new(&self.lines, playback.active_quality);
        let playhead = state.lyrics_playhead();
        let theme = state.theme();
        let animate = self.props.tab_open
            && playback.is_playing
            && !state.playback_pending()
            && !theme.reduce_motion;
        let content = LyricsContent {
            track_id: playback.current_track_id.clone(),
            lines: self.lines.clone(),
            timeline: self.timeline.clone(),
            animate,
            playhead,
            clock,
            writers: state
                .current_track()
                .map(|track| track.writers.clone())
                .unwrap_or_default(),
            loading: state.lyrics_loading(),
            status: state.lyrics_status(),
            retry: state.can_retry_lyrics(),
            settings: state.app_settings().lyrics.clone(),
            theme,
        };
        // Visible sweeps and break dots ask for their own frames. Between them,
        // only the approach of the next change needs the display's timing.
        if animate
            && content.settings.highlight_mode == LyricHighlightMode::WordByWord
            && self
                .timeline
                .changes_within(clock.lyric_time(playhead), CHANGE_LOOKAHEAD)
        {
            window.request_animation_frame();
        }
        let edges = !content.loading && !self.lines.is_empty();
        div()
            .size_full()
            .relative()
            .flex()
            .flex_col()
            .child(render_lyrics_body(
                &app,
                content,
                &self.props,
                &self.scroll,
                window,
                cx,
            ))
            .when(edges, |el| {
                el.child(scroll_edge_blur(
                    &self.scroll,
                    Axis::Vertical,
                    self.props.surface.clone(),
                    LYRICS_SCROLL_EDGE_LENGTHS,
                ))
            })
    }
}
