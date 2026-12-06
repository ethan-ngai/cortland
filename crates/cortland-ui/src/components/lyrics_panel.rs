use crate::{
    app::CortlandApp,
    components::{
        glass::{cover_image, format_duration},
        liquid_glass::scroll_edge_blur,
    },
    theme::{CortlandTheme, ViewportMetrics, display_font, tabular_sans_font},
};
use cortland_core::{LyricLine, Track};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::time::{Duration, Instant};

const LYRIC_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.92);
const PANEL_SPRING: Spring = Spring::new(Duration::from_millis(320)).with_damping(0.84);
const TAB_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_damping(0.92);
const QUEUE_REORDER_SPRING: Spring = Spring::new(Duration::from_millis(280)).with_damping(0.82);
const QUEUE_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const QUEUE_PRESS_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.62);

const QUEUE_ROW_H: f32 = 50.0;
const QUEUE_ROW_STRIDE: f32 = 54.0;
const LYRICS_STAGGER_STEP_SECS: f32 = 0.032;
const LYRICS_LINE_ENTER_SECS: f32 = 0.30;
const LYRICS_TOTAL_ENTER_SECS: f32 = 0.62;

#[derive(Default, Clone)]
struct LyricsTrackTransition {
    last_track_id: Option<String>,
    started_at: Option<Instant>,
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompanionTab {
    Lyrics,
    Queue,
}

/// Unobstructed right-hand Lyrics / Queue companion floating directly over the
/// seamless blurred album-art canvas with spring open/close slide & lyric motion.
pub fn render_companion_panel(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> impl IntoElement {
    let open_t = spring(
        "companion-panel-open",
        if app.companion_open() { 1.0_f32 } else { 0.0 },
        PANEL_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    if open_t < 0.01 {
        return div().w(px(0.)).h_full().overflow_hidden();
    }

    let theme = app.theme();
    let tab = app.companion_tab();
    let lyrics: Vec<LyricLine> = app.current_lyrics().to_vec();
    let current_track_id = app.playback_state().current_track_id.clone();
    let active_lyric_idx = app.active_lyric_index();
    let writers: Vec<String> = app
        .current_track()
        .map(|t| t.writers.clone())
        .unwrap_or_default();
    let queue_tracks: Vec<Track> = app.upcoming_queue();

    let tab_t = spring(
        "companion-tab-queue",
        if tab == CompanionTab::Queue {
            1.0_f32
        } else {
            0.0
        },
        TAB_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let lyrics_alpha = (1.0 - tab_t).clamp(0.0, 1.0);
    let queue_alpha = tab_t;

    let metrics = ViewportMetrics::from_window(window, app.companion_open());
    let panel_w = metrics.companion_w;
    let (backdrop, _) = app.active_backdrop();

    div()
        .w(px(panel_w * open_t))
        .h_full()
        .flex_none()
        .overflow_hidden()
        .opacity(open_t)
        .child(
            // Fixed inner width matching current viewport breakpoint so lyrics and queue
            // never reflow or re-wrap while the outer clip container springs open and closed.
            div()
                .relative()
                .w(px(panel_w))
                .h_full()
                .flex_none()
                .when(lyrics_alpha > 0.01, |el| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .flex_col()
                            .opacity(lyrics_alpha)
                            .child(render_lyrics_body(
                                current_track_id,
                                lyrics,
                                active_lyric_idx,
                                writers,
                                panel_w,
                                &theme,
                                window,
                                cx,
                            )),
                    )
                })
                .when(queue_alpha > 0.01, |el| {
                    el.child(
                        div()
                            .absolute()
                            .inset_0()
                            .flex()
                            .flex_col()
                            .opacity(queue_alpha)
                            .child(render_queue_body(queue_tracks, app, &theme, window, cx)),
                    )
                })
                .child(scroll_edge_blur(
                    true,
                    backdrop.gradient_top.alpha(0.58),
                    px(54.),
                ))
                .child(scroll_edge_blur(
                    false,
                    backdrop.gradient_bottom.alpha(0.68),
                    px(96.),
                )),
        )
}

#[allow(clippy::too_many_arguments)]
fn render_lyrics_body(
    track_id: Option<String>,
    lyrics: Vec<LyricLine>,
    active_idx: Option<usize>,
    writers: Vec<String>,
    panel_w: f32,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    let reduce_motion = theme.reduce_motion || cx.reduce_motion();
    let lyrics_scroll = window
        .use_keyed_state("lyrics-scroll-handle", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let transition_state = window.use_keyed_state("lyrics-track-transition", cx, |_, _| {
        LyricsTrackTransition::default()
    });
    let changed = transition_state.read(cx).last_track_id != track_id;
    if changed {
        let had_prev = transition_state.read(cx).last_track_id.is_some();
        transition_state.update(cx, |st, _| {
            st.last_track_id = track_id.clone();
            st.started_at = if had_prev { Some(Instant::now()) } else { None };
        });
        if had_prev {
            lyrics_scroll.set_offset(point(px(0.), px(0.)));
        }
    }

    let transition_elapsed = transition_state
        .read(cx)
        .started_at
        .map(|started| started.elapsed().as_secs_f32());
    if let Some(elapsed) = transition_elapsed {
        if elapsed < LYRICS_TOTAL_ENTER_SECS {
            window.request_animation_frame();
        } else {
            transition_state.update(cx, |st, _| st.started_at = None);
        }
    }

    let line_enter = |delay_secs: f32, duration_secs: f32| -> (f32, f32) {
        let Some(elapsed) = transition_elapsed else {
            return (1.0, 0.0);
        };
        let raw = ((elapsed - delay_secs) / duration_secs).clamp(0.0, 1.0);
        let eased = 1.0 - (1.0 - raw).powi(4);
        let y = if reduce_motion {
            0.0
        } else {
            (1.0 - eased) * 14.0
        };
        (eased, y)
    };

    if lyrics.is_empty() {
        let (empty_alpha, empty_y) = line_enter(0.0, 0.26);
        return div()
            .flex_1()
            .px_6()
            .pt(px(empty_y))
            .opacity(empty_alpha)
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
            .child(
                div()
                    .text_size(px(20.))
                    .font_weight(FontWeight::BOLD)
                    .text_color(theme.lyrics_upcoming)
                    .child("No synced lyrics"),
            )
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(theme.text_muted)
                    .child("Play a track with time-synced lyrics to follow along."),
            )
            .into_any_element();
    }

    let compact = panel_w < 300.0;
    let inactive_size = if compact { 21.0_f32 } else { 24.5_f32 };
    let active_size = if compact { 23.5_f32 } else { 27.0_f32 };
    let inactive_line_h = if compact { 27.0_f32 } else { 31.0_f32 };
    let active_line_h = if compact { 29.5_f32 } else { 33.5_f32 };
    let pad_l = if compact { 18.0_f32 } else { 24.0_f32 };
    let pad_r = if compact { 22.0_f32 } else { 32.0_f32 };
    let lyric_text_w = px((panel_w - pad_l - pad_r).max(160.0));
    let lyric_font = display_font();

    let rendered_lines: Vec<Stateful<Div>> = lyrics
        .into_iter()
        .enumerate()
        .map(|(idx, line)| {
            let is_active = active_idx == Some(idx);
            let is_past = active_idx.is_some_and(|active| idx < active);
            let seek_to = line.start;

            let focus_t = spring(
                SharedString::from(format!("lyric-focus-{idx}")),
                if is_active { 1.0_f32 } else { 0.0 },
                LYRIC_SPRING,
                window,
                cx,
            )
            .clamp(0.0, 1.0);

            let lyric_hover_state = window.use_keyed_state(
                ElementId::from(SharedString::from(format!("lyric-hover-st-{idx}"))),
                cx,
                |_, _| false,
            );
            let lyric_hovered = *lyric_hover_state.read(cx);
            let lyric_hover_t = spring(
                SharedString::from(format!("lyric-hover-{idx}")),
                if lyric_hovered && !is_active {
                    1.0_f32
                } else {
                    0.0
                },
                QUEUE_HOVER_SPRING,
                window,
                cx,
            )
            .clamp(0.0, 1.0);

            let base_alpha = if is_past {
                theme.lyrics_past.a
            } else {
                theme.lyrics_upcoming.a
            };
            let rest_alpha =
                (base_alpha + (theme.lyrics_active.a - base_alpha) * focus_t).clamp(0.18, 0.98);
            let animated_alpha = (rest_alpha
                + (theme.lyrics_hover.a - rest_alpha).max(0.0) * lyric_hover_t)
                .clamp(0.18, 0.98);
            let color = theme.lyrics_active.alpha(animated_alpha);

            // Pre-wrap at the active 28px font size and reserve that fixed vertical
            // slot so non-current lyrics render smaller (24.5px -> 27px on focus) with
            // zero word re-wrapping and zero vertical shifting of surrounding lines.
            let wrapped = wrap_lyric_lines(
                &line.text,
                lyric_text_w,
                px(active_size),
                &lyric_font,
                window,
            );
            let slot_h = wrapped.len().max(1) as f32 * active_line_h;
            let font_size = inactive_size + (active_size - inactive_size) * focus_t;
            let line_h = inactive_line_h + (active_line_h - inactive_line_h) * focus_t;

            let (enter_alpha, enter_y) = line_enter(
                (idx.min(8) as f32) * LYRICS_STAGGER_STEP_SECS,
                LYRICS_LINE_ENTER_SECS,
            );

            div()
                .id(SharedString::from(format!("lyric-line-{idx}")))
                .relative()
                .h(px(slot_h))
                .opacity(enter_alpha)
                .flex()
                .flex_col()
                .justify_center()
                .font(lyric_font.clone())
                .cursor_pointer()
                .text_size(px(font_size))
                .line_height(px(line_h))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(color)
                .on_hover(move |entered, _, cx| {
                    let entered = *entered;
                    lyric_hover_state.update(cx, |h, cx| {
                        if *h != entered {
                            *h = entered;
                            cx.notify();
                        }
                    });
                })
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.seek_to(seek_to, cx);
                }))
                .child(
                    div()
                        .relative()
                        .top(px(enter_y))
                        .flex()
                        .flex_col()
                        .children(
                            wrapped
                                .into_iter()
                                .map(|segment| div().whitespace_nowrap().child(segment)),
                        ),
                )
        })
        .collect();

    let (writers_alpha, writers_y) = line_enter(0.24, LYRICS_LINE_ENTER_SECS);

    div()
        .id("lyrics-scroll")
        .flex_1()
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(&lyrics_scroll)
        .pl(px(pad_l))
        .pr(px(pad_r))
        .pt(px(56.))
        .pb(px(120.))
        .flex()
        .flex_col()
        .gap(px(if compact { 16.0 } else { 20.0 }))
        .children(rendered_lines)
        .when(!writers.is_empty(), |el| {
            el.child(
                div()
                    .relative()
                    .top(px(writers_y))
                    .opacity(writers_alpha)
                    .pt_4()
                    .text_size(px(12.5))
                    .line_height(relative(1.45))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_muted)
                    .child(format!("Written by {}", writers.join(", "))),
            )
        })
        .into_any_element()
}

/// Greedily wraps a lyric line at its maximum (active) font size using GPUI's
/// text shaper (cached by text + width so animations never re-shape every frame).
fn wrap_lyric_lines(
    text: &str,
    max_width: Pixels,
    font_size: Pixels,
    font: &Font,
    window: &Window,
) -> Vec<String> {
    use std::{
        collections::HashMap,
        sync::{Mutex, OnceLock},
    };
    type WrapCacheMap = HashMap<(String, u32, u32), Vec<String>>;
    static WRAP_CACHE: OnceLock<Mutex<WrapCacheMap>> = OnceLock::new();
    let cache = WRAP_CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let key = (
        text.to_owned(),
        (f32::from(max_width) * 2.0).round() as u32,
        (f32::from(font_size) * 2.0).round() as u32,
    );
    if let Ok(guard) = cache.lock()
        && let Some(hit) = guard.get(&key)
    {
        return hit.clone();
    }

    let mut lines = Vec::new();
    let mut current = String::new();
    let text_system = window.text_system();

    for word in text.split_whitespace() {
        if current.is_empty() {
            current.push_str(word);
            continue;
        }
        let mut candidate = String::with_capacity(current.len() + 1 + word.len());
        candidate.push_str(&current);
        candidate.push(' ');
        candidate.push_str(word);

        let run = TextRun {
            len: candidate.len(),
            font: font.clone(),
            ..Default::default()
        };
        let shaped = text_system.shape_line(candidate.clone().into(), font_size, &[run], None);
        if shaped.width <= max_width {
            current = candidate;
        } else {
            lines.push(current);
            current = word.to_owned();
        }
    }

    if !current.is_empty() {
        lines.push(current);
    }
    if lines.is_empty() {
        lines.push(String::new());
    }

    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 512 {
            guard.clear();
        }
        guard.insert(key, lines.clone());
    }
    lines
}

fn render_queue_body(
    upcoming: Vec<Track>,
    app: &CortlandApp,
    theme: &CortlandTheme,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    let cover = app.cover_for(&app.active_collection().id);
    let is_empty = upcoming.is_empty();
    let target_list_h = (upcoming.len() as f32 * QUEUE_ROW_STRIDE).max(0.0);
    let list_h = spring(
        "queue-list-height",
        target_list_h,
        QUEUE_REORDER_SPRING,
        window,
        cx,
    )
    .max(0.0);
    let empty_alpha = spring(
        "queue-empty-alpha",
        if is_empty { 1.0_f32 } else { 0.0 },
        TAB_SPRING,
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    // Evaluate each row's live spring y-position first so we can compute a
    // suffix-minimum "curtain" from all rows below it: when existing tracks
    // glide downward to make room for newly inserted tracks above them, each
    // newly inserted row reveals one-by-one only as physical space opens up.
    let slot_ys: Vec<f32> = upcoming
        .iter()
        .enumerate()
        .map(|(idx, track)| {
            spring(
                ("queue-y", SharedString::from(track.id.clone())),
                idx as f32 * QUEUE_ROW_STRIDE,
                QUEUE_REORDER_SPRING,
                window,
                cx,
            )
        })
        .collect();

    let mut curtain_below = vec![f32::INFINITY; slot_ys.len()];
    let mut min_below = f32::INFINITY;
    for i in (0..slot_ys.len()).rev() {
        curtain_below[i] = min_below;
        min_below = min_below.min(slot_ys[i]);
    }

    let rows: Vec<SpringQueueRow> = upcoming
        .into_iter()
        .enumerate()
        .map(|(idx, track)| {
            let slot_y = slot_ys[idx];
            let clearance = if curtain_below[idx].is_finite() {
                ((curtain_below[idx] - (slot_y + QUEUE_ROW_STRIDE * 0.45))
                    / (QUEUE_ROW_STRIDE * 0.55))
                    .clamp(0.0, 1.0)
            } else {
                1.0
            };
            let track_id = track.id.clone();
            SpringQueueRow {
                track,
                slot_y,
                reveal_alpha: clearance,
                cover: cover.clone(),
                theme,
                on_play: Box::new(cx.listener(move |this, _, _, cx| {
                    this.play_track_by_id(&track_id, cx);
                })),
            }
        })
        .collect();

    div()
        .id("queue-scroll")
        .flex_1()
        .overflow_y_scroll()
        .pl_5()
        .pr_6()
        .pt(px(56.))
        .pb(px(120.))
        .flex()
        .flex_col()
        .child(
            div()
                .px_2()
                .pb_3()
                .text_size(px(15.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .child("Playing Next"),
        )
        .child(
            div()
                .relative()
                .w_full()
                .h(px(list_h.max(if is_empty { 44.0 } else { 0.0 })))
                .when(empty_alpha > 0.01, |el| {
                    el.child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .right_0()
                            .px_2()
                            .py_2()
                            .opacity(empty_alpha)
                            .text_size(px(13.))
                            .text_color(theme.text_muted)
                            .child("End of album"),
                    )
                })
                .children(rows),
        )
        .into_any_element()
}

#[derive(Default, Clone, Copy)]
struct QueueRowInteract {
    hovered: bool,
    pressed: bool,
}

/// Spring-animated Playing Next row keyed by stable `track.id`:
/// - Glides smoothly to its new vertical slot whenever the queue advances or reorders
/// - Reveals one-by-one as rows below glide down to open physical space
/// - Animates hover highlight, subtle horizontal nudge, and tactile press feedback
#[derive(IntoElement)]
struct SpringQueueRow {
    track: Track,
    slot_y: f32,
    reveal_alpha: f32,
    cover: std::sync::Arc<Image>,
    theme: CortlandTheme,
    on_play: ClickHandler,
}

impl RenderOnce for SpringQueueRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = SharedString::from(self.track.id.clone());
        let interact = window.use_keyed_state(
            ElementId::from(SharedString::from(format!("qrow-state-{}", self.track.id))),
            cx,
            |_, _| QueueRowInteract::default(),
        );
        let snap = *interact.read(cx);

        let hover_t = spring(
            ("queue-hover", key.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            QUEUE_HOVER_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("queue-press", key),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            QUEUE_PRESS_SPRING,
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let bg = theme
            .row_hover
            .alpha(theme.row_hover.a * (hover_t * 0.85 + press_t * 0.35));
        let nudge_x = hover_t * 2.0 - press_t * 1.0;
        let reveal_y_offset = (1.0 - self.reveal_alpha) * -6.0;

        let hover_st = interact.clone();
        let down_st = interact.clone();
        let up_st = interact.clone();
        let up_out_st = interact;

        div()
            .id(SharedString::from(format!("queue-{}", self.track.id)))
            .absolute()
            .left_0()
            .right_0()
            .top(px(self.slot_y + reveal_y_offset))
            .h(px(QUEUE_ROW_H))
            .opacity(self.reveal_alpha)
            .px_2()
            .rounded(px(10.))
            .bg(bg)
            .flex()
            .items_center()
            .gap_3()
            .cursor_pointer()
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_st.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        if !entered {
                            s.pressed = false;
                        }
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down_st.update(cx, |s, cx| {
                    s.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_st.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_st.update(cx, |s, cx| {
                    s.pressed = false;
                    cx.notify();
                });
            })
            .on_click(self.on_play)
            .child(cover_image(self.cover, px(36.), px(6.), &theme, false))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .pl(px(nudge_x.max(0.0)))
                    .overflow_hidden()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(13.5))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme.text_primary.alpha(0.92 + hover_t * 0.08))
                            .whitespace_nowrap()
                            .child(self.track.title),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(theme.text_secondary)
                            .whitespace_nowrap()
                            .child(self.track.artist),
                    ),
            )
            .child(
                div()
                    .font(tabular_sans_font())
                    .text_size(px(12.))
                    .text_color(theme.text_muted)
                    .child(format_duration(self.track.duration.as_secs())),
            )
    }
}
