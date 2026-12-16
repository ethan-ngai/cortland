mod clock;
mod follow_stagger;
mod pronunciation;
mod vocal_lift;

use crate::{
    app::{CortlandApp, QueueAvailability, QueueSection},
    artwork::{CoverArt, CoverImage},
    assets::CortlandIcon,
    components::{
        glass::{ArtworkReveal, SpringButtonGlyph, SpringIconButton, format_duration, icon},
        item_menu::{MenuTarget, MenuTrigger, menu_trigger},
        loading_indicator::loading_indicator,
        playback_glyph::PlaybackGlyph,
        scroll_edge_blur::{ScrollEdgeSurface, scroll_edge_blur},
        song_artwork::SongArtwork,
        song_queue_swipe::SongQueueSwipe,
        song_row_text::{SongRowText, song_row_subtitle},
        viewport_visual::{viewport_element_with_style, viewport_elements},
    },
    theme::{
        CortlandTheme, LYRICS_EMPTY_ICON_SIZE, LYRICS_SCROLL_EDGE_LENGTHS,
        QUEUE_SCROLL_EDGE_LENGTHS, display_font, tabular_sans_font,
    },
};
use cortland_core::{
    LyricAlignment, LyricHighlightMode, LyricLine, LyricSpan, LyricVocalist, LyricsSettings,
    RepeatMode, Track,
};
use gpui_kit::{
    base::{Spring, spring},
    prelude::FluentBuilder as _,
    *,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    ops::Range,
    rc::Rc,
    time::{Duration, Instant},
};

const LYRIC_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.92);
const LYRIC_FOCUS_SPRING: Spring = Spring::new(Duration::from_millis(230)).with_epsilon(0.002);
const LYRIC_SCROLL_SPRING: Spring = Spring::new(Duration::from_millis(460)).with_epsilon(0.15);
const LYRIC_BREAK_SPRING: Spring = Spring::new(Duration::from_millis(380)).with_epsilon(0.001);
const PANEL_SPRING: Spring = Spring::new(Duration::from_millis(320)).with_damping(0.84);
const TAB_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_damping(0.92);
const QUEUE_REORDER_SPRING: Spring = Spring::new(Duration::from_millis(280)).with_damping(0.82);
const QUEUE_HOVER_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const QUEUE_PRESS_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.62);

const QUEUE_ROW_H: f32 = 50.0;
const QUEUE_ROW_STRIDE: f32 = 54.0;
const QUEUE_ARTWORK_SIZE: Pixels = px(36.);
const QUEUE_SOURCE_ARTWORK_SIZE: Pixels = px(17.);
const LYRICS_STAGGER_STEP_SECS: f32 = 0.032;
const LYRICS_LINE_ENTER_SECS: f32 = 0.30;
const LYRICS_TOTAL_ENTER_SECS: f32 = 0.62;
const INTRO_BREAK_MIN: Duration = Duration::from_millis(3_500);
const INTERLUDE_BREAK_MIN: Duration = Duration::from_millis(4_000);
const INSTRUMENTAL_SLOT_H: f32 = 34.0;
const SCROLL_SETTLE_SECS: f32 = 0.40;
const REJOIN_HOLD_SECS: f32 = 1.20;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LyricsFollowTarget {
    Line(usize),
    Break(usize),
}

#[derive(Default, Clone)]
struct LyricsTrackTransition {
    last_track_id: Option<String>,
    started_at: Option<Instant>,
    content_id: Option<usize>,
    applied_scroll: Option<f32>,
    follow_stagger: follow_stagger::FollowStagger,
    smooth_playhead: Option<Duration>,
    user_detached: bool,
    last_user_scroll_at: Option<Instant>,
    in_viewport_since: Option<Instant>,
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
    render_companion_with_bounds(app, window, cx).0
}

pub(crate) fn companion_expansion(app: &CortlandApp, window: &mut Window, cx: &mut App) -> f32 {
    spring(
        "companion-panel-open",
        if app.companion_open() { 1.0_f32 } else { 0.0 },
        PANEL_SPRING.with_travel(!app.theme().reduce_motion && !cx.reduce_motion()),
        window,
        cx,
    )
    .clamp(0.0, 1.0)
}

pub(crate) fn render_companion_with_bounds(
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> (Div, Option<Bounds<Pixels>>) {
    let metrics = app.viewport_metrics(window);
    let open_t = metrics.companion_expansion;
    if open_t == 0. {
        return (div().w(px(0.)).h_full().overflow_hidden(), None);
    }
    let panel_w = metrics.companion_w;
    let width = px(panel_w * open_t);
    let viewport = window.viewport_size();
    let top = app.app_menu_inset(window);
    let bounds = Bounds::new(
        point(viewport.width - width, top),
        size(width, viewport.height - top),
    );
    let panel = div()
        .w(width)
        .h_full()
        .pt(top)
        .flex_none()
        .overflow_hidden()
        .opacity(open_t)
        .child(render_companion_content(
            app,
            app.companion_tab(),
            panel_w,
            app.displayed_ambient_stops().into(),
            None,
            window,
            cx,
        ));
    (panel, Some(bounds))
}

#[derive(Clone, Copy)]
pub(crate) struct FullscreenCompanion {
    pub(crate) padding: Pixels,
    pub(crate) text_scale: f32,
    pub(crate) follow_anchor: Option<f32>,
    pub(crate) viewport_extension: Pixels,
}

pub(crate) fn render_companion_content(
    app: &CortlandApp,
    tab: CompanionTab,
    panel_w: f32,
    surface: ScrollEdgeSurface,
    fullscreen: Option<FullscreenCompanion>,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = app.theme();
    let lyrics = app.current_lyrics();
    let audio_time = app.lyrics_playhead();
    let clock = clock::LyricClock::new(lyrics, app.playback_state().active_quality);
    let playhead = clock.lyric_time(audio_time);
    let loading = app.lyrics_loading();
    let writers: Vec<String> = app
        .current_track()
        .map(|t| t.writers.clone())
        .unwrap_or_default();

    let tab_t = spring(
        "companion-tab-queue",
        if tab == CompanionTab::Queue {
            1.0_f32
        } else {
            0.0
        },
        TAB_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let lyrics_alpha = (1.0 - tab_t).clamp(0.0, 1.0);
    if tab == CompanionTab::Lyrics
        && app.playback_state().is_playing
        && !app.playback_pending()
        && !theme.reduce_motion
        && ((app.app_settings().lyrics.highlight_mode == LyricHighlightMode::WordByWord
            && lyrics.iter().any(|line| {
                !line.spans.is_empty()
                    || line.background.iter().any(|bg| !bg.spans.is_empty())
                    || line
                        .romanization
                        .as_ref()
                        .is_some_and(|rom| !rom.spans.is_empty())
            }))
            || active_instrumental_break(lyrics, playhead).is_some())
    {
        window.request_animation_frame();
    }
    let queue_alpha = tab_t;
    let queue_fade_lengths = fullscreen.map_or(QUEUE_SCROLL_EDGE_LENGTHS, |style| {
        [
            (style.padding * 0.5).min(px(42.)),
            (style.padding * 0.36).min(px(30.)),
        ]
    });

    let lyrics_scroll = window
        .use_keyed_state("lyrics-scroll-handle", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();
    let queue_scroll = window
        .use_keyed_state("queue-scroll-handle", cx, |_, _| ScrollHandle::new())
        .read(cx)
        .clone();

    // Fixed inner width prevents line rewrap during the opening spring.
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
                        app.playback_state().current_track_id.clone(),
                        lyrics,
                        audio_time,
                        clock,
                        writers,
                        loading,
                        app.lyrics_status(),
                        app.can_retry_lyrics(),
                        panel_w,
                        fullscreen,
                        &app.app_settings().lyrics,
                        &theme,
                        &surface,
                        &lyrics_scroll,
                        window,
                        cx,
                    ))
                    .when(!loading && !lyrics.is_empty(), |el| {
                        el.child(scroll_edge_blur(
                            &lyrics_scroll,
                            Axis::Vertical,
                            surface.clone(),
                            LYRICS_SCROLL_EDGE_LENGTHS,
                        ))
                    }),
            )
        })
        .when(queue_alpha > 0.01, |el| {
            el.child(
                div()
                    .absolute()
                    .inset_0()
                    .when_some(fullscreen, |pane, style| {
                        pane.top(style.viewport_extension)
                            .bottom(style.viewport_extension)
                            .max_w(crate::theme::FULLSCREEN_QUEUE_MAX_WIDTH)
                    })
                    .flex()
                    .flex_col()
                    .opacity(queue_alpha)
                    .child(render_queue_body(
                        app,
                        &theme,
                        &queue_scroll,
                        fullscreen,
                        window,
                        cx,
                    ))
                    .child(scroll_edge_blur(
                        &queue_scroll,
                        Axis::Vertical,
                        surface,
                        queue_fade_lengths,
                    )),
            )
        })
}

#[allow(clippy::too_many_arguments)]
fn render_lyrics_body(
    track_id: Option<String>,
    lyrics: &[LyricLine],
    playhead: Duration,
    clock: clock::LyricClock,
    writers: Vec<String>,
    loading: bool,
    status: &'static str,
    retry: bool,
    panel_w: f32,
    fullscreen: Option<FullscreenCompanion>,
    settings: &LyricsSettings,
    theme: &CortlandTheme,
    surface: &ScrollEdgeSurface,
    lyrics_scroll: &ScrollHandle,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    let reduce_motion = theme.reduce_motion || cx.reduce_motion();
    let transition_state = window.use_keyed_state("lyrics-track-transition", cx, |_, _| {
        LyricsTrackTransition::default()
    });
    let transition = transition_state.read(cx);
    let changed_track = transition.last_track_id != track_id;
    let content_id = (!lyrics.is_empty()).then_some(lyrics.as_ptr() as usize);
    if changed_track || transition.content_id != content_id {
        let preserve_scroll =
            !changed_track && transition.content_id.is_some() && content_id.is_some();
        transition_state.update(cx, |st, _| {
            // New timing invalidates the row layout without rejoining auto-follow.
            let previous = if preserve_scroll {
                std::mem::take(st)
            } else {
                LyricsTrackTransition::default()
            };
            *st = LyricsTrackTransition {
                last_track_id: track_id,
                content_id,
                started_at: Some(Instant::now()),
                smooth_playhead: previous.smooth_playhead.or(Some(playhead)),
                user_detached: previous.user_detached,
                last_user_scroll_at: previous.last_user_scroll_at,
                ..Default::default()
            };
        });
        if !preserve_scroll {
            lyrics_scroll.set_offset(point(px(0.), px(0.)));
        }
    }
    let playhead = {
        let prev = transition_state.read(cx).smooth_playhead;
        let smoothed = stabilize_lyrics_playhead(prev, playhead);
        if prev != Some(smoothed) {
            transition_state.update(cx, |st, _| st.smooth_playhead = Some(smoothed));
        }
        // Stabilize the audio clock first so a mix change cannot look like jitter.
        clock.lyric_time(smoothed)
    };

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

    if loading {
        return div()
            .flex_1()
            .flex()
            .items_center()
            .justify_center()
            .child(loading_indicator(&theme, theme.text_muted))
            .into_any_element();
    }

    if lyrics.is_empty() {
        let (empty_alpha, empty_y) = line_enter(0.0, 0.26);
        let text_scale = fullscreen.map_or(1., |style| style.text_scale);
        return div()
            .flex_1()
            .px_6()
            .pt(px(empty_y))
            .opacity(empty_alpha)
            .flex()
            .flex_col()
            .justify_center()
            .gap_2()
            .text_center()
            .text_size(px(13. * text_scale))
            .text_color(theme.text_muted)
            .child(
                icon(
                    CortlandIcon::LyricsOutline,
                    LYRICS_EMPTY_ICON_SIZE.to_pixels(window.rem_size()) * text_scale,
                    theme.text_muted,
                )
                .self_center(),
            )
            .child(status)
            .when(retry, |el| {
                el.child(div().self_center().child(
                    crate::components::settings_controls::SettingsActionButton::new(
                        "lyrics-retry",
                        crate::labels::RETRY.text(),
                        theme,
                        cx.listener(|app, _, _, cx| app.retry_lyrics(cx)),
                    ),
                ))
            })
            .into_any_element();
    }

    let compact = panel_w < 300.0;
    let scale = spring(
        "lyrics-text-size",
        crate::theme::lyric_text_scale(settings.text_size),
        LYRIC_SPRING.with_travel(!reduce_motion),
        window,
        cx,
    );
    let centered = settings.alignment == LyricAlignment::Centered;
    let has_duet = lyrics
        .iter()
        .any(|line| line.vocalist == LyricVocalist::Secondary);
    let scale = if let Some(style) = fullscreen {
        scale * crate::theme::fullscreen_lyric_size(panel_w, style.text_scale) / 26.
    } else {
        scale
    };
    let font_size = scale * if compact { 23.0 } else { 26.0 };
    let line_h = scale * if compact { 29.0 } else { 32.5 };
    let inactive_size = scale * if compact { 21.0 } else { 24.5 };
    let active_size = scale * if compact { 23.5 } else { 27.0 };
    let inactive_line_h = scale * if compact { 27.0 } else { 31.0 };
    let active_line_h = scale * if compact { 29.5 } else { 33.5 };
    let mut pad_l = if compact { 18.0_f32 } else { 24.0_f32 };
    let mut pad_r = if compact { 22.0_f32 } else { 32.0_f32 };
    if centered || has_duet {
        let sym = pad_l.min(pad_r);
        pad_l = sym;
        pad_r = sym;
    }
    if lyrics[0].untimed {
        let (alpha, offset) = line_enter(0., LYRICS_LINE_ENTER_SECS);
        return div()
            .id("untimed-lyrics")
            .flex_1()
            .min_h_0()
            .w_full()
            .flex()
            .flex_col()
            .overflow_y_scroll()
            .restrict_scroll_to_axis()
            .track_scroll(lyrics_scroll)
            .pl(px(pad_l))
            .pr(px(pad_r))
            .py_6()
            .when_some(fullscreen, |el, style| {
                el.py(style.padding + style.viewport_extension)
            })
            .opacity(alpha)
            .font(display_font())
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(font_size))
            .line_height(px(line_h))
            .text_color(theme.text_primary)
            .when(centered, |el| el.text_center())
            .children(lyrics.iter().map(|line| {
                let supporting = line
                    .background
                    .iter()
                    .map(|sub| sub.text.as_str())
                    .chain(
                        line.romanization
                            .iter()
                            .filter(|_| settings.show_translations)
                            .map(|sub| sub.text.as_str()),
                    )
                    .chain(
                        line.translation
                            .as_deref()
                            .filter(|_| settings.show_translations),
                    );
                div()
                    .flex_none()
                    .w_full()
                    .relative()
                    .top(px(offset))
                    .pb_4()
                    .when(
                        !centered && line.vocalist == LyricVocalist::Secondary,
                        |el| el.text_right(),
                    )
                    .child(line.text.clone())
                    .children(supporting.map(|text| {
                        div()
                            .text_size(px(font_size * 0.72))
                            .line_height(relative(1.3))
                            .text_color(theme.text_secondary)
                            .child(text.to_owned())
                    }))
            }))
            .when(!writers.is_empty(), |el| {
                el.child(
                    div()
                        .flex_none()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .child(crate::labels::WRITERS.with(&writers.join(", "))),
                )
            })
            .into_any_element();
    }
    let lyric_text_w = px((panel_w - pad_l - pad_r).max(160.0));
    let lyric_font = Font {
        weight: FontWeight::SEMIBOLD,
        ..display_font()
    };
    let subline_font = Font {
        weight: FontWeight::MEDIUM,
        ..display_font()
    };
    let word_by_word = settings.highlight_mode == LyricHighlightMode::WordByWord;
    let next = lyrics.partition_point(|line| line.start <= playhead);
    let follow_index = next.checked_sub(1);
    let active_break = break_at(lyrics, next, playhead);
    let follow_target = active_break
        .map(|(idx, _, _)| LyricsFollowTarget::Break(idx))
        .or_else(|| follow_index.map(LyricsFollowTarget::Line));
    let gap = if compact { 16.0 } else { 20.0 };
    let viewport = f32::from(lyrics_scroll.bounds().size.height);
    let compact_anchor = fullscreen.and_then(|style| style.follow_anchor);
    let viewport_extension = fullscreen.map_or(0., |style| f32::from(style.viewport_extension));
    // Preserve the reading position while letting lyrics scroll to the window edges.
    let reading_height = (viewport - 2. * viewport_extension).max(0.);
    let reading_anchor = reading_height * compact_anchor.unwrap_or(0.30);
    let follow_anchor = reading_anchor + viewport_extension;
    let top_padding = fullscreen
        .map_or(56., |style| f32::from(style.padding))
        .max(compact_anchor.map_or(0., |fraction| reading_height * fraction))
        + viewport_extension;
    let bottom_padding =
        (reading_height - reading_anchor - active_line_h).max(120.0) + viewport_extension;
    let mut line_top = top_padding;
    let mut follow_top = top_padding;
    let mut follow_h = active_line_h;
    let mut rendered_items = Vec::with_capacity(lyrics.len());
    let eager_rows = window.is_a11y_active();
    let app = cx.entity();
    for (idx, line) in lyrics.iter().enumerate() {
        let line_align = if centered {
            TextAlign::Center
        } else if line.vocalist == LyricVocalist::Secondary {
            TextAlign::Right
        } else {
            TextAlign::Left
        };

        let break_row =
            instrumental_break_before(lyrics, idx).and_then(|(break_start, break_end)| {
                let is_break_active = (break_start..break_end).contains(&playhead);
                let break_open = spring(
                    (idx, "lyric-break-open"),
                    if is_break_active { 1.0_f32 } else { 0.0 },
                    LYRIC_BREAK_SPRING.with_travel(!reduce_motion && !changed_track),
                    window,
                    cx,
                )
                .clamp(0.0, 1.0);
                let break_h = INSTRUMENTAL_SLOT_H * break_open;
                if follow_target == Some(LyricsFollowTarget::Break(idx)) {
                    follow_top = line_top;
                    follow_h = break_h;
                }
                // Collapse the extra gap with the dots so the surrounding rows never jump.
                line_top += (INSTRUMENTAL_SLOT_H + gap) * break_open;
                (break_open > 0.0).then(|| {
                    div()
                        .pb(px(gap * break_open))
                        .child(render_instrumental_break(
                            idx,
                            break_start,
                            break_end,
                            clock,
                            playhead,
                            break_open,
                            break_h,
                            line_align,
                            &theme,
                            reduce_motion,
                            transition_state.clone(),
                            cx,
                        ))
                })
            });

        let started = line.start <= playhead;
        let vocal_end = line.vocal_end();
        let before_vocal_end = vocal_end.is_none_or(|end| playhead < end);
        let is_active = started
            && ((follow_target == Some(LyricsFollowTarget::Line(idx))
                && (idx + 1 < lyrics.len() || before_vocal_end))
                || (active_break.is_none() && vocal_end.is_some() && before_vocal_end));
        let is_past = started && !is_active;
        let seek_to = clock.audio_time(line.start);

        let focus_t = spring(
            SharedString::from(format!("lyric-focus-{idx}")),
            if is_active { 1.0_f32 } else { 0.0 },
            LYRIC_FOCUS_SPRING.with_travel(!reduce_motion),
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
            QUEUE_HOVER_SPRING.with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        // Pre-wrap at the active font size to reserve the same slot throughout focus changes.
        let wrap = |text: &str, size, font| {
            (!text.is_empty()).then(|| wrap_lyric_lines(text, lyric_text_w, px(size), font, window))
        };
        let paired = if settings.show_translations {
            pronunciation::wrap(line, lyric_text_w.into(), active_size, |lead, reading| {
                let width = |text: &str, size, font: &Font| {
                    f32::from(
                        window
                            .text_system()
                            .shape_line(
                                text.to_owned().into(),
                                px(size),
                                &[TextRun {
                                    len: text.len(),
                                    font: font.clone(),
                                    ..Default::default()
                                }],
                                None,
                            )
                            .width,
                    )
                };
                width(lead, active_size, &lyric_font).max(width(
                    reading,
                    active_size * pronunciation::SIZE,
                    &subline_font,
                ))
            })
        } else {
            None
        };
        let wrapped_lead = if paired.is_none() {
            wrap(&line.text, active_size, &lyric_font)
        } else {
            None
        };
        let wrapped_bg: Vec<_> = line
            .background
            .iter()
            .filter_map(|bg| wrap(&bg.text, active_size * 0.68, &subline_font))
            .collect();
        let wrapped_rom = (paired.is_none() && settings.show_translations)
            .then(|| {
                line.romanization
                    .as_ref()
                    .and_then(|rom| wrap(&rom.text, active_size * 0.60, &subline_font))
            })
            .flatten();
        let wrapped_tr = settings
            .show_translations
            .then(|| {
                line.translation
                    .as_deref()
                    .and_then(|text| wrap(text, active_size * 0.58, &subline_font))
            })
            .flatten();
        let line_h = inactive_line_h + (active_line_h - inactive_line_h) * focus_t;
        let subline_height = |multiplier| {
            let inactive = inactive_line_h * multiplier;
            let active = active_line_h * multiplier;
            inactive + (active - inactive) * focus_t
        };
        // Taffy adds individually snapped text rows and gaps in device pixels.
        let scale_factor = window.scale_factor();
        let device_height = |logical| f32::from(window.pixel_snap(px(logical))) * scale_factor;
        let lift_t = if started && word_by_word && !reduce_motion {
            if is_active {
                1.0
            } else {
                vocal_lift::line_envelope(line, playhead).max(focus_t)
            }
        } else {
            0.0
        };
        let use_sweep = word_by_word && (is_active || focus_t > 0.02 || lift_t > 0.0);
        let mut min_height = 0.0_f32;
        let mut slot_h = 0.0_f32;
        if let Some(pairs) = &paired {
            slot_h = pairs.len() as f32 * active_line_h * (1. + pronunciation::HEIGHT);
            min_height = pairs.len() as f32
                * (device_height(line_h) + device_height(line_h * pronunciation::HEIGHT));
        }
        let mut reserve = |text: &str,
                           wrapped: &LyricWrapRanges,
                           line_height,
                           visible_line_height,
                           gap,
                           has_spans| {
            if slot_h > 0.0 {
                slot_h += gap;
                min_height += device_height(gap);
            }
            slot_h += wrapped.len().max(1) as f32 * line_height;
            let visible_height = device_height(visible_line_height);
            min_height += if use_sweep && has_spans {
                wrapped.len().max(1) as f32 * visible_height
            } else {
                wrapped
                    .iter()
                    .map(|segment| {
                        let line_count = text[segment.clone()].split('\n').count();
                        (line_count as f32 * visible_height).ceil()
                    })
                    .sum()
            };
        };
        if let Some(wrapped) = &wrapped_lead {
            reserve(
                &line.text,
                wrapped,
                active_line_h,
                line_h,
                0.,
                !line.spans.is_empty(),
            );
        }
        for (bg, wrapped) in line
            .background
            .iter()
            .filter(|bg| !bg.text.is_empty())
            .zip(&wrapped_bg)
        {
            reserve(
                &bg.text,
                wrapped,
                active_line_h * 0.72,
                subline_height(0.72),
                4.,
                !bg.spans.is_empty(),
            );
        }
        if let Some((rom, wrapped)) = line.romanization.as_ref().zip(wrapped_rom.as_ref()) {
            reserve(
                &rom.text,
                wrapped,
                active_line_h * 0.66,
                subline_height(0.66),
                4.,
                !rom.spans.is_empty(),
            );
        }
        if let Some((text, wrapped)) = line.translation.as_deref().zip(wrapped_tr.as_ref()) {
            reserve(
                text,
                wrapped,
                active_line_h * 0.64,
                subline_height(0.64),
                3.,
                false,
            );
        }
        let min_height = min_height / scale_factor;
        slot_h = slot_h.max(active_line_h);
        if follow_target == Some(LyricsFollowTarget::Line(idx)) {
            follow_top = line_top;
            follow_h = slot_h;
        }
        line_top += slot_h + gap;

        let (enter_alpha, enter_y) = line_enter(
            (idx.min(8) as f32) * LYRICS_STAGGER_STEP_SECS,
            LYRICS_LINE_ENTER_SECS,
        );
        let click_transition = transition_state.clone();

        let on_click = cx.listener(move |this, _, _, cx| {
            click_transition.update(cx, |st, _| {
                st.user_detached = false;
                st.in_viewport_since = None;
                st.last_user_scroll_at = None;
            });
            this.seek_to(seek_to, cx);
        });
        let app = app.clone();
        let lyric_font = lyric_font.clone();
        let subline_font = subline_font.clone();
        let build_row = move |line: &LyricLine, stagger_y| {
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

            let font_size = inactive_size + (active_size - inactive_size) * focus_t;

            let sweep_dim = (base_alpha + (theme.lyrics_active_unsung.a - base_alpha) * focus_t)
                .clamp(0.18, 0.98);
            let sweep_bright = (base_alpha
                + ((theme.lyrics_active.a + 0.02).min(0.99) - base_alpha) * focus_t)
                .max(animated_alpha)
                .clamp(0.18, 0.99);

            let mut rows: Vec<AnyElement> = Vec::new();
            if let Some((pairs, rom)) = paired.as_ref().zip(line.romanization.as_ref()) {
                let (dim, bright) = if use_sweep {
                    (sweep_dim, sweep_bright)
                } else {
                    (animated_alpha, animated_alpha)
                };
                for row in pairs.iter() {
                    let mut strip = div()
                        .flex()
                        .w_full()
                        .flex_none()
                        .when(line_align == TextAlign::Center, |el| el.justify_center())
                        .when(line_align == TextAlign::Right, |el| el.justify_end());
                    for cell in row {
                        let lead = render_swept_segment(
                            &line.text,
                            cell.lead.clone(),
                            &line.spans,
                            playhead,
                            font_size,
                            line_h,
                            &lyric_font,
                            TextAlign::Center,
                            theme.lyrics_active,
                            dim,
                            bright,
                            lift_t,
                            1.,
                            reduce_motion,
                        );
                        let reading = render_swept_segment(
                            &rom.text,
                            cell.reading.clone(),
                            &rom.spans,
                            playhead,
                            font_size * pronunciation::SIZE,
                            line_h * pronunciation::HEIGHT,
                            &subline_font,
                            TextAlign::Center,
                            theme.lyrics_active,
                            dim * 0.8,
                            bright * 0.82,
                            0.,
                            0.,
                            reduce_motion,
                        );
                        strip = strip.child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_col()
                                .ml(px(cell.gap))
                                .w(px(cell.width))
                                .child(lead)
                                .child(reading),
                        );
                    }
                    rows.push(strip.into_any_element());
                }
            }

            if let Some(wrapped) = wrapped_lead {
                let has_spans = use_sweep && !line.spans.is_empty();
                for segment in wrapped.iter().cloned() {
                    if has_spans {
                        rows.push(render_swept_segment(
                            &line.text,
                            segment,
                            &line.spans,
                            playhead,
                            font_size,
                            line_h,
                            &lyric_font,
                            line_align,
                            theme.lyrics_active,
                            sweep_dim,
                            sweep_bright,
                            lift_t,
                            1.0,
                            reduce_motion,
                        ));
                    } else {
                        rows.push(
                            div()
                                .whitespace_nowrap()
                                .child(StyledText::new(line.text[segment].to_owned()))
                                .into_any_element(),
                        );
                    }
                }
            }

            let bg_active_size = active_size * 0.68;
            let bg_active_line_h = active_line_h * 0.72;
            let bg_inactive_size = inactive_size * 0.68;
            let bg_inactive_line_h = inactive_line_h * 0.72;
            let bg_font_size = bg_inactive_size + (bg_active_size - bg_inactive_size) * focus_t;
            let bg_line_h = bg_inactive_line_h + (bg_active_line_h - bg_inactive_line_h) * focus_t;
            let bg_gap = 4.0_f32;

            for (bg, wrapped) in line
                .background
                .iter()
                .filter(|bg| !bg.text.is_empty())
                .zip(wrapped_bg)
            {
                let bg_has_spans = use_sweep && !bg.spans.is_empty();
                let bg_alpha = (animated_alpha * 0.84).clamp(0.16, 0.86);
                let bg_dim = (sweep_dim * 0.85).clamp(0.16, 0.86);
                let bg_bright = (sweep_bright * 0.86).clamp(0.16, 0.88);
                let bg_color = theme.lyrics_active.alpha(bg_alpha);

                let mut bg_rows = div()
                    .when(!rows.is_empty(), |el| el.pt(px(bg_gap)))
                    .flex()
                    .flex_col()
                    .font(subline_font.clone())
                    .text_size(px(bg_font_size))
                    .line_height(px(bg_line_h))
                    .text_color(bg_color);
                for segment in wrapped.iter().cloned() {
                    if bg_has_spans {
                        bg_rows = bg_rows.child(render_swept_segment(
                            &bg.text,
                            segment,
                            &bg.spans,
                            playhead,
                            bg_font_size,
                            bg_line_h,
                            &subline_font,
                            line_align,
                            theme.lyrics_active,
                            bg_dim,
                            bg_bright,
                            lift_t,
                            0.65,
                            reduce_motion,
                        ));
                    } else {
                        bg_rows = bg_rows.child(
                            div()
                                .whitespace_nowrap()
                                .child(StyledText::new(bg.text[segment].to_owned())),
                        );
                    }
                }
                rows.push(bg_rows.into_any_element());
            }

            if let Some((rom, wrapped)) = line.romanization.as_ref().zip(wrapped_rom) {
                let rom_active_size = active_size * 0.60;
                let rom_active_line_h = active_line_h * 0.66;
                let rom_inactive_size = inactive_size * 0.60;
                let rom_inactive_line_h = inactive_line_h * 0.66;
                let rom_font_size =
                    rom_inactive_size + (rom_active_size - rom_inactive_size) * focus_t;
                let rom_line_h =
                    rom_inactive_line_h + (rom_active_line_h - rom_inactive_line_h) * focus_t;
                let rom_gap = 4.0_f32;

                let rom_has_spans = use_sweep && !rom.spans.is_empty();
                let rom_alpha = (animated_alpha * 0.78).clamp(0.15, 0.80);
                let rom_dim = (sweep_dim * 0.80).clamp(0.15, 0.80);
                let rom_bright = (sweep_bright * 0.82).clamp(0.15, 0.84);
                let mut rom_rows = div()
                    .when(!rows.is_empty(), |el| el.pt(px(rom_gap)))
                    .flex()
                    .flex_col()
                    .font(subline_font.clone())
                    .text_size(px(rom_font_size))
                    .line_height(px(rom_line_h))
                    .text_color(theme.lyrics_active.alpha(rom_alpha));
                for segment in wrapped.iter().cloned() {
                    if rom_has_spans {
                        rom_rows = rom_rows.child(render_swept_segment(
                            &rom.text,
                            segment,
                            &rom.spans,
                            playhead,
                            rom_font_size,
                            rom_line_h,
                            &subline_font,
                            line_align,
                            theme.lyrics_active,
                            rom_dim,
                            rom_bright,
                            lift_t,
                            0.0,
                            reduce_motion,
                        ));
                    } else {
                        rom_rows = rom_rows.child(
                            div()
                                .whitespace_nowrap()
                                .child(StyledText::new(rom.text[segment].to_owned())),
                        );
                    }
                }
                rows.push(rom_rows.into_any_element());
            }

            if let Some((translation, wrapped)) = line.translation.as_deref().zip(wrapped_tr) {
                let tr_active_size = active_size * 0.58;
                let tr_active_line_h = active_line_h * 0.64;
                let tr_inactive_size = inactive_size * 0.58;
                let tr_inactive_line_h = inactive_line_h * 0.64;
                let tr_font_size = tr_inactive_size + (tr_active_size - tr_inactive_size) * focus_t;
                let tr_line_h =
                    tr_inactive_line_h + (tr_active_line_h - tr_inactive_line_h) * focus_t;
                let tr_gap = 3.0_f32;
                let tr_alpha = (animated_alpha * 0.72).clamp(0.14, 0.74);
                rows.push(
                    div()
                        .when(!rows.is_empty(), |el| el.pt(px(tr_gap)))
                        .flex()
                        .flex_col()
                        .font(subline_font.clone())
                        .text_size(px(tr_font_size))
                        .line_height(px(tr_line_h))
                        .text_color(theme.lyrics_active.alpha(tr_alpha))
                        .children(wrapped.iter().cloned().map(|segment| {
                            div()
                                .whitespace_nowrap()
                                .child(StyledText::new(translation[segment].to_owned()))
                        }))
                        .into_any_element(),
                );
            }

            div()
                .id(SharedString::from(format!("lyric-line-{idx}")))
                .relative()
                .top(px(stagger_y))
                .when(eager_rows, |row| row.h(px(slot_h)))
                .when(!eager_rows, |row| row.w_full().h_full())
                .opacity(enter_alpha)
                .flex()
                .flex_col()
                .justify_center()
                .font(lyric_font.clone())
                .cursor_pointer()
                .text_size(px(font_size))
                .line_height(px(line_h))
                .text_color(color)
                .when(line_align == TextAlign::Center, |el| el.text_center())
                .when(line_align == TextAlign::Right, |el| el.text_right())
                .on_hover(move |entered, _, cx| {
                    let entered = *entered;
                    lyric_hover_state.update(cx, |h, cx| {
                        if *h != entered {
                            *h = entered;
                            cx.notify();
                        }
                    });
                })
                .on_click(on_click)
                .child(
                    div()
                        .relative()
                        .top(px(enter_y))
                        .flex()
                        .flex_col()
                        .children(rows),
                )
                .into_any_element()
        };
        rendered_items.push(move |stagger_y| {
            let row = if eager_rows {
                build_row(line, stagger_y)
            } else {
                viewport_element_with_style(
                    move || Style {
                        size: size(relative(1.).into(), px(slot_h).into()),
                        min_size: size(Length::Auto, px(min_height.min(slot_h)).into()),
                        ..Default::default()
                    },
                    move |bounds, window, cx| {
                        let clip = window.content_mask().bounds.dilate(px(64.));
                        // Keep the hovered row alive until its hover-exit event.
                        if !lyric_hovered && !clip.intersects(&bounds) {
                            return [None];
                        }
                        [app.read(cx)
                            .current_lyrics()
                            .get(idx)
                            .map(|line| build_row(line, stagger_y))]
                    },
                )
                .into_any_element()
            };
            if let Some(break_row) = break_row {
                div()
                    .flex()
                    .flex_col()
                    .child(break_row)
                    .child(row)
                    .into_any_element()
            } else {
                row
            }
        });
    }

    let max_scroll = f32::from(lyrics_scroll.max_offset().y).max(0.0);
    let actual_scroll = (-f32::from(lyrics_scroll.offset().y)).clamp(0.0, max_scroll);
    if viewport > 0.0 || follow_target.is_some() {
        let now = Instant::now();
        let snap = transition_state.read(cx).clone();
        let mut user_detached = snap.user_detached;

        // Detect manual scrollbar drags even without wheel events.
        if !user_detached
            && let Some(applied) = snap.applied_scroll
            && (actual_scroll - applied.min(max_scroll)).abs() > 6.0
        {
            user_detached = true;
            transition_state.update(cx, |st, _| {
                st.user_detached = true;
                st.last_user_scroll_at = Some(now);
                st.in_viewport_since = None;
            });
        }

        if user_detached {
            // Re-engage auto-follow once the user brings the active lyric back into
            // the viewport and lets scrolling settle for REJOIN_HOLD_SECS.
            let settled = snap.last_user_scroll_at.is_none_or(|t| {
                now.saturating_duration_since(t).as_secs_f32() >= SCROLL_SETTLE_SECS
            });
            let active_in_view = follow_target.is_some()
                && viewport > 0.0
                && is_active_in_viewport(follow_top, follow_h, actual_scroll, viewport);
            if active_in_view && settled {
                let since = snap.in_viewport_since.unwrap_or(now);
                if now.saturating_duration_since(since).as_secs_f32() >= REJOIN_HOLD_SECS {
                    user_detached = false;
                    transition_state.update(cx, |st, _| {
                        st.user_detached = false;
                        st.in_viewport_since = None;
                    });
                } else {
                    if snap.in_viewport_since.is_none() {
                        transition_state.update(cx, |st, _| st.in_viewport_since = Some(now));
                    }
                    window.request_animation_frame();
                }
            } else if snap.in_viewport_since.is_some() {
                transition_state.update(cx, |st, _| st.in_viewport_since = None);
            } else if active_in_view && !settled {
                window.request_animation_frame();
            }
        }

        if user_detached {
            // Keep the spring parked at the user's live scroll offset so rejoining
            // later glides from their current position with zero jump.
            let _ = spring(
                "lyrics-follow",
                actual_scroll,
                LYRIC_SPRING.with_travel(false),
                window,
                cx,
            );
            transition_state.update(cx, |st, _| {
                st.applied_scroll = Some(actual_scroll);
                st.follow_stagger = Default::default();
            });
        } else if viewport <= 0.0 {
            // Wait for layout before seeding auto-follow. A zero-height viewport
            // would start the spring at the beginning of the song.
            window.request_animation_frame();
        } else {
            // Keep following the animated row geometry as instrumental space collapses.
            let target = follow_target.map_or(0.0, |_| (follow_top - follow_anchor).max(0.0));
            let scroll = spring(
                "lyrics-follow",
                target.min(max_scroll),
                LYRIC_SCROLL_SPRING.with_travel(!reduce_motion && snap.applied_scroll.is_some()),
                window,
                cx,
            )
            .clamp(0.0, max_scroll);
            if transition_state.read(cx).applied_scroll != Some(scroll) || actual_scroll != scroll {
                transition_state.update(cx, |st, _| st.applied_scroll = Some(scroll));
                lyrics_scroll.set_offset(point(px(0.), -px(scroll)));
            }
            if !reduce_motion {
                let moving = transition_state.update(cx, |st, _| {
                    let was_moving = st.follow_stagger.is_moving();
                    st.follow_stagger.record(now, scroll);
                    was_moving || st.follow_stagger.is_moving()
                });
                if moving {
                    window.request_animation_frame();
                }
            } else {
                transition_state.update(cx, |st, _| {
                    st.follow_stagger = Default::default();
                });
            }
        }
    }

    // Sample the row delay against the same offset that this frame scrolls to.
    let stagger_anchor = spring(
        "lyrics-stagger-anchor",
        follow_index.unwrap_or_default() as f32,
        LYRIC_FOCUS_SPRING.with_travel(!reduce_motion && !transition_state.read(cx).user_detached),
        window,
        cx,
    );
    let stagger = &transition_state.read(cx).follow_stagger;
    let rendered_items: Vec<_> = rendered_items
        .into_iter()
        .enumerate()
        .map(|(idx, build)| {
            let offset = if reduce_motion {
                0.0
            } else {
                stagger.row_offset(idx, stagger_anchor)
            };
            build(offset)
        })
        .collect();

    let (writers_alpha, writers_y) = line_enter(0.24, LYRICS_LINE_ENTER_SECS);
    let wheel_transition = transition_state.clone();

    div()
        .id("lyrics-scroll")
        .flex_1()
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(lyrics_scroll)
        .on_scroll(move |_, _, cx| {
            wheel_transition.update(cx, |st, _| {
                st.user_detached = true;
                st.last_user_scroll_at = Some(Instant::now());
                st.in_viewport_since = None;
            });
        })
        .pl(px(pad_l))
        .pr(px(pad_r))
        .pt(px(top_padding))
        .pb(px(bottom_padding))
        .flex()
        .flex_col()
        .gap(px(gap))
        .when(centered, |el| el.text_center())
        .children(rendered_items)
        .when(!writers.is_empty(), |el| {
            el.child(
                div()
                    .relative()
                    .top(px(writers_y))
                    .opacity(writers_alpha)
                    .pt_4()
                    .text_size(rems(0.78125))
                    .line_height(relative(1.45))
                    .font_weight(FontWeight::NORMAL)
                    .text_color(match surface {
                        ScrollEdgeSurface::Ambient(canvas) => {
                            theme.lyrics_credit_color(canvas.stops)
                        }
                        ScrollEdgeSurface::Fullscreen(..) => theme.fullscreen_credit_color(),
                        _ => theme.lyrics_credit_color([theme.background; 2]),
                    })
                    .child(crate::labels::WRITERS.with(&writers.join(", "))),
            )
        })
        .into_any_element()
}

struct LyricWrapStyle {
    width: u32,
    size: u32,
    font: Font,
}

type LyricWrapRanges = Rc<[Range<usize>]>;

#[derive(Default)]
struct LyricWrapCache {
    entries: usize,
    by_text: HashMap<String, Vec<(LyricWrapStyle, LyricWrapRanges)>>,
}

thread_local! {
    static LYRIC_WRAP_CACHE: RefCell<LyricWrapCache> = RefCell::default();
}

// Keep the source byte ranges so timed spans survive wrapping.
fn wrap_lyric_lines(
    text: &str,
    max_width: Pixels,
    font_size: Pixels,
    font: &Font,
    window: &Window,
) -> LyricWrapRanges {
    let width = (f32::from(max_width) * 2.0).round() as u32;
    let size = (f32::from(font_size) * 2.0).round() as u32;
    let hit = LYRIC_WRAP_CACHE.with_borrow(|cache| {
        cache
            .by_text
            .get(text)?
            .iter()
            .find(|(style, _)| style.width == width && style.size == size && style.font == *font)
            .map(|(_, ranges)| ranges.clone())
    });
    if let Some(ranges) = hit {
        return ranges;
    }

    let mut lines = Vec::new();
    let mut current = 0..0;
    for word in text.split_whitespace() {
        let start = current.end + text[current.end..].find(word).unwrap();
        let end = start + word.len();
        if current.is_empty() {
            current = start..end;
            continue;
        }
        let candidate = &text[current.start..end];
        let run = TextRun {
            len: candidate.len(),
            font: font.clone(),
            ..Default::default()
        };
        let shaped =
            window
                .text_system()
                .shape_line(candidate.to_owned().into(), font_size, &[run], None);
        if shaped.width <= max_width {
            current.end = end;
        } else {
            lines.push(current);
            current = start..end;
        }
    }
    lines.push(current);
    let ranges: LyricWrapRanges = lines.into();
    LYRIC_WRAP_CACHE.with_borrow_mut(|cache| {
        if cache.entries >= 512 {
            cache.by_text.clear();
            cache.entries = 0;
        }
        cache.entries += 1;
        cache.by_text.entry(text.to_owned()).or_default().push((
            LyricWrapStyle {
                width,
                size,
                font: font.clone(),
            },
            ranges.clone(),
        ));
    });
    ranges
}

fn is_active_in_viewport(top: f32, height: f32, scroll_y: f32, viewport_h: f32) -> bool {
    let margin = 24.0_f32.min(viewport_h * 0.12);
    let view_top = scroll_y + margin;
    let view_bottom = scroll_y + viewport_h - margin;
    top >= view_top && (top + height) <= view_bottom
}

fn instrumental_break_before(lyrics: &[LyricLine], idx: usize) -> Option<(Duration, Duration)> {
    let line = lyrics.get(idx)?;
    if idx == 0 {
        return (line.start >= INTRO_BREAK_MIN).then_some((Duration::ZERO, line.start));
    }
    let previous = &lyrics[idx - 1];
    // Nearby starts cannot contain an interlude. This also skips entire
    // untimed documents whose rows all start at zero.
    if line.start.saturating_sub(previous.start) < INTERLUDE_BREAK_MIN {
        return None;
    }
    let mut prev_end = previous.vocal_end()?;
    // Simultaneous singers can appear in either order.
    for voice in lyrics[..idx - 1]
        .iter()
        .rev()
        .take_while(|voice| voice.start == previous.start)
    {
        prev_end = prev_end.max(voice.vocal_end()?);
    }
    let gap = line.start.saturating_sub(prev_end);
    (gap >= INTERLUDE_BREAK_MIN).then_some((prev_end, line.start))
}

fn active_instrumental_break(
    lyrics: &[LyricLine],
    playhead: Duration,
) -> Option<(usize, Duration, Duration)> {
    let next = lyrics.partition_point(|line| line.start <= playhead);
    break_at(lyrics, next, playhead)
}

fn break_at(
    lyrics: &[LyricLine],
    next: usize,
    playhead: Duration,
) -> Option<(usize, Duration, Duration)> {
    let (start, end) = instrumental_break_before(lyrics, next)?;
    (start..end)
        .contains(&playhead)
        .then_some((next, start, end))
}

fn instrumental_dot_alphas(
    playhead: Duration,
    start: Duration,
    end: Duration,
    dim: f32,
    bright: f32,
) -> [f32; 3] {
    let total = end.saturating_sub(start).as_secs_f32();
    if total <= 0.0 {
        return [dim; 3];
    }
    let elapsed = playhead.saturating_sub(start).as_secs_f32();
    let progress = (elapsed / total).clamp(0.0, 1.0);
    // Gentle anticipation fade right before the next vocal enters.
    let remaining = (total - elapsed).max(0.0);
    let handoff = (remaining / 0.35).clamp(0.0, 1.0);
    std::array::from_fn(|dot| {
        let seg_start = dot as f32 * 0.32;
        let t = ((progress - seg_start) / 0.32).clamp(0.0, 1.0);
        let smooth = t * t * (3.0 - 2.0 * t);
        let base = dim + (bright - dim) * smooth;
        dim * 0.6 + (base - dim * 0.6) * handoff
    })
}

#[allow(clippy::too_many_arguments)]
fn render_instrumental_break(
    idx: usize,
    start: Duration,
    end: Duration,
    clock: clock::LyricClock,
    playhead: Duration,
    open_t: f32,
    slot_h: f32,
    align: TextAlign,
    theme: &CortlandTheme,
    reduce_motion: bool,
    transition_state: Entity<LyricsTrackTransition>,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let alphas = instrumental_dot_alphas(
        playhead,
        start,
        end,
        theme.lyrics_upcoming.a * 0.9,
        theme.lyrics_active.a,
    );
    let elapsed = playhead.saturating_sub(start).as_secs_f32();
    let justify = match align {
        TextAlign::Left => div().justify_start(),
        TextAlign::Center => div().justify_center(),
        TextAlign::Right => div().justify_end(),
    };
    let dots = alphas.into_iter().enumerate().map(|(dot_idx, alpha)| {
        let pulse = if reduce_motion {
            1.0
        } else {
            let phase = elapsed * 4.2 - dot_idx as f32 * 0.65;
            0.94 + 0.08 * (0.5 + 0.5 * phase.sin())
        };
        let size = 9.0 * pulse * (0.65 + 0.35 * open_t);
        div()
            .w(px(size))
            .h(px(size))
            .rounded_full()
            .bg(theme.lyrics_active.alpha((alpha * open_t).clamp(0.0, 1.0)))
    });

    justify
        .id(SharedString::from(format!("lyric-break-{idx}")))
        .h(px(slot_h))
        .flex()
        .items_center()
        .gap(px(8.))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _, _, cx| {
            transition_state.update(cx, |st, _| {
                st.user_detached = false;
                st.in_viewport_since = None;
                st.last_user_scroll_at = None;
            });
            this.seek_to(clock.audio_time(start), cx);
        }))
        .children(dots)
        .into_any_element()
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SegmentSpan {
    range: Range<usize>,
    start: Duration,
    end: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WordGroup {
    syllabic: bool,
    visual_range: Range<usize>,
    spans: Vec<SegmentSpan>,
    start: Duration,
    end: Duration,
}

// In these scripts a space can separate phrases, not individual sung units.
// Keep the provider's timed spans independent, including during sustained notes.
fn syllabic_script(text: &str) -> bool {
    use unicode_script::{Script, UnicodeScript};
    text.chars().any(|ch| {
        matches!(
            ch.script(),
            Script::Han
                | Script::Hiragana
                | Script::Katakana
                | Script::Hangul
                | Script::Bopomofo
                | Script::Thai
                | Script::Lao
                | Script::Khmer
                | Script::Myanmar
        )
    })
}

fn group_segment_words(
    segment_text: &str,
    segment_offset: usize,
    spans: &[LyricSpan],
) -> Vec<WordGroup> {
    let seg_end = segment_offset + segment_text.len();
    let mut local_spans: Vec<SegmentSpan> = spans
        .iter()
        .filter_map(|span| {
            if span.end <= span.start {
                return None;
            }
            let s = span.range.start.max(segment_offset);
            let e = span.range.end.min(seg_end);
            (s < e).then(|| SegmentSpan {
                range: (s - segment_offset)..(e - segment_offset),
                start: span.start,
                end: span.end,
            })
        })
        .collect();
    local_spans.sort_by_key(|s| (s.range.start, s.start));

    let mut groups: Vec<WordGroup> = Vec::new();
    for span in local_spans {
        let syllabic = syllabic_script(&segment_text[span.range.clone()]);
        let merge_with_prev = !syllabic
            && groups.last().is_some_and(|prev| {
                !prev.syllabic
                    && prev.visual_range.end <= span.range.start
                    && !segment_text[prev.visual_range.end..span.range.start]
                        .chars()
                        .any(char::is_whitespace)
            });
        if merge_with_prev {
            let prev = groups.last_mut().unwrap();
            prev.visual_range.end = prev.visual_range.end.max(span.range.end);
            prev.start = prev.start.min(span.start);
            prev.end = prev.end.max(span.end);
            prev.spans.push(span);
        } else {
            groups.push(WordGroup {
                syllabic,
                visual_range: span.range.clone(),
                start: span.start,
                end: span.end,
                spans: vec![span],
            });
        }
    }

    // Expand each word's visual bounds across adjacent non-whitespace punctuation
    // (e.g. quotes, commas, parentheses) so punctuation sweeps & lifts with its word.
    for i in 0..groups.len() {
        let left_limit = if i == 0 {
            0
        } else {
            groups[i - 1].visual_range.end
        };
        let mut start = groups[i].visual_range.start;
        while start > left_limit {
            let Some((ch_idx, ch)) = segment_text[left_limit..start].char_indices().next_back()
            else {
                break;
            };
            if ch.is_whitespace() {
                break;
            }
            start = left_limit + ch_idx;
        }
        groups[i].visual_range.start = start;

        let right_limit = if i + 1 < groups.len() {
            groups[i + 1].visual_range.start
        } else {
            segment_text.len()
        };
        let mut end = groups[i].visual_range.end;
        while end < right_limit {
            let Some(ch) = segment_text[end..right_limit].chars().next() else {
                break;
            };
            if ch.is_whitespace() {
                break;
            }
            end += ch.len_utf8();
        }
        groups[i].visual_range.end = end;
    }

    groups
}

fn word_hold(
    word: &WordGroup,
    shaped: &LineLayout,
    bounds: Range<f32>,
    font_size: f32,
) -> (vocal_lift::HeldNote, Range<f32>) {
    let mut voiced = Duration::ZERO;
    let mut voiced_until = word.start;
    let mut strongest = None::<(vocal_lift::HeldNote, Range<f32>)>;
    for span in &word.spans {
        voiced += span.end.saturating_sub(span.start.max(voiced_until));
        voiced_until = voiced_until.max(span.end);

        // A long vowel can accent a whole word even among shorter consonant timings.
        if word.spans.len() > 1 && span.end.saturating_sub(span.start) >= Duration::from_millis(320)
        {
            let start_x = f32::from(shaped.x_for_index(span.range.start));
            let end_x = f32::from(shaped.x_for_index(span.range.end));
            let note = vocal_lift::HeldNote::new(
                span.start..span.end,
                span.end - span.start,
                (end_x - start_x).abs() / font_size,
                1,
            );
            if strongest
                .as_ref()
                .is_none_or(|(old, _)| note.strength >= old.strength)
            {
                strongest = Some((note, start_x..end_x));
            }
        }
    }
    let width_em = (bounds.end - bounds.start).abs() / font_size;
    let whole = vocal_lift::HeldNote::new(word.start..word.end, voiced, width_em, word.spans.len());
    strongest
        .filter(|(note, _)| note.strength >= whole.strength)
        .unwrap_or((whole, bounds))
}

fn word_raw_sweep_x(
    word: &WordGroup,
    shaped: &LineLayout,
    playhead: Duration,
    word_x0: f32,
    word_x1: f32,
) -> f32 {
    let last_idx = word.spans.len().saturating_sub(1);
    let mut reached_x = word_x0;
    for (idx, span) in word.spans.iter().enumerate() {
        let sx0 = if idx == 0 {
            word_x0
        } else {
            f32::from(shaped.x_for_index(span.range.start))
        };
        let sx1 = if idx == last_idx {
            word_x1
        } else {
            f32::from(shaped.x_for_index(span.range.end))
        };
        if playhead < span.start {
            return reached_x;
        }
        if playhead < span.end {
            let dur = span.end.saturating_sub(span.start).as_secs_f32();
            let p = if dur > 0.0 {
                (playhead.saturating_sub(span.start).as_secs_f32() / dur).clamp(0.0, 1.0)
            } else {
                1.0
            };
            return sx0 + (sx1 - sx0) * p;
        }
        reached_x = sx1;
    }
    word_x1
}

fn stabilize_lyrics_playhead(previous: Option<Duration>, raw: Duration) -> Duration {
    const MAX_JITTER_BACKSTEP: Duration = Duration::from_millis(180);
    match previous {
        Some(prev) if raw < prev && prev.saturating_sub(raw) < MAX_JITTER_BACKSTEP => prev,
        _ => raw,
    }
}

#[allow(clippy::too_many_arguments)]
fn render_swept_segment(
    full_text: &str,
    segment: Range<usize>,
    spans: &[LyricSpan],
    playhead: Duration,
    font_size: f32,
    line_h: f32,
    font: &Font,
    align: TextAlign,
    base_color: Hsla,
    dim_alpha: f32,
    bright_alpha: f32,
    lift_t: f32,
    lift_scale: f32,
    reduce_motion: bool,
) -> AnyElement {
    let segment_text = full_text[segment.clone()].to_owned();
    let words = group_segment_words(&segment_text, segment.start, spans);
    let font = font.clone();

    canvas(
        |_, _, _| {},
        move |bounds, (), window, _cx| {
            if segment_text.is_empty() {
                return;
            }
            let run = TextRun {
                len: segment_text.len(),
                font: font.clone(),
                color: base_color.alpha(dim_alpha),
                ..Default::default()
            };
            let shaped = window.text_system().shape_line(
                segment_text.clone().into(),
                px(font_size),
                &[run],
                None,
            );
            let line_w = f32::from(shaped.width);
            let box_x = f32::from(bounds.origin.x);
            let box_w = f32::from(bounds.size.width);
            let text_left = match align {
                TextAlign::Left => box_x,
                TextAlign::Center => box_x + ((box_w - line_w) * 0.5).max(0.0),
                TextAlign::Right => box_x + (box_w - line_w).max(0.0),
            };
            let padding_top = (px(line_h) - shaped.ascent - shaped.descent) * 0.5;
            let scale = window.scale_factor().max(1.0);
            let snap = |v: f32| (v * scale).round() / scale;
            let baseline_y = bounds.origin.y + padding_top + shaped.ascent;
            let resting_baseline = vocal_lift::WordBaseline::new(baseline_y, scale);
            let clip_pad = px(font_size * 0.40);
            let clip_top = bounds.origin.y - clip_pad;
            let clip_h = bounds.size.height + clip_pad * 2.0;

            struct WordSweepState {
                baseline: vocal_lift::WordBaseline,
                motion: vocal_lift::WordMotion,
                belt: Range<f32>,
                center_x: f32,
                feather: vocal_lift::SweepFeather,
                unsung: bool,
                fully_sung: bool,
            }

            let word_states: Vec<WordSweepState> = words
                .iter()
                .map(|word| {
                    let wx0 = f32::from(shaped.x_for_index(word.visual_range.start));
                    let wx1 = f32::from(shaped.x_for_index(word.visual_range.end));
                    let word_w = (wx1 - wx0).max(1.0);
                    let (motion, belt) = if playhead < word.start || reduce_motion || lift_t <= 0.0 {
                        (vocal_lift::WordMotion::default(), wx0..wx1)
                    } else {
                        let (hold, belt) = word_hold(word, &shaped, wx0..wx1, font_size);
                        (vocal_lift::WordMotion::sample(playhead, word.start, hold), belt)
                    };
                    let narrow_feather = (font_size * 0.80)
                        .clamp(12.0, 26.0)
                        .min(word_w * 0.95)
                        .max(4.0);
                    let width = if word.syllabic {
                        (font_size * 0.22).min(word_w)
                    } else {
                        narrow_feather + (word_w * 1.05 - narrow_feather) * motion.held
                    };
                    let unsung = playhead < word.start;
                    let fully_sung = playhead >= word.end || (!unsung && reduce_motion);
                    let u = if unsung || fully_sung {
                        0.0
                    } else {
                        let raw_x = word_raw_sweep_x(word, &shaped, playhead, wx0, wx1);
                        ((raw_x - wx0) / word_w).clamp(0.0, 1.0)
                    };
                    // Grow the leading tail after onset so the first frame stays dim.
                    let spill = if word.syllabic { 0.0 } else {
                        (font_size * 0.65).min(word_w) * (u * 5.0).clamp(0.0, 1.0)
                    };
                    let feather = vocal_lift::SweepFeather {
                        left: text_left + wx0 - width + (word_w + width) * u,
                        width,
                        spill,
                        held: motion.held,
                        dim: dim_alpha,
                        bright: bright_alpha,
                    };
                    let center_x = text_left + (wx0 + wx1) * 0.5;
                    let lift_factor = font_size * lift_t * lift_scale;
                    let baseline = vocal_lift::WordBaseline::new(
                        baseline_y - px(motion.lift_em * lift_factor),
                        scale,
                    );
                    let glow = motion.letter(0.5);
                    let emphasis = glow.growth * 10.0 * lift_t * lift_scale;
                    if emphasis > 0.005 {
                        let height = px(font_size * 0.52);
                        let width = px((belt.end - belt.start).abs());
                        let glow_y = baseline_y - px(glow.lift_em * lift_factor);
                        let glow_bounds = Bounds::new(
                            point(px(text_left + belt.start.min(belt.end)), glow_y - height),
                            size(width, height),
                        );
                        window.paint_drop_shadows(
                            glow_bounds,
                            Corners::all(height * 0.5),
                            &[BoxShadow::new(
                                Pixels::ZERO,
                                Pixels::ZERO,
                                base_color.alpha(0.22 * emphasis),
                            )
                            .blur_radius(px(font_size * 0.27))],
                        );
                    }
                    WordSweepState {
                        baseline,
                        motion,
                        belt,
                        center_x,
                        feather,
                        unsung,
                        fully_sung,
                    }
                })
                .collect();

            // Flatten shaped glyphs so we know each glyph's horizontal advance.
            let mut glyphs = Vec::new();
            for run in &shaped.runs {
                for glyph in &run.glyphs {
                    glyphs.push((run.font_id, glyph));
                }
            }

            let mut cluster = None;
            let mut cluster_center = 0.0;
            for (g_idx, &(font_id, glyph)) in glyphs.iter().enumerate() {
                let gx0 = f32::from(glyph.position.x);
                let gx1 = glyphs
                    .get(g_idx + 1)
                    .map_or(line_w, |&(_, next)| f32::from(next.position.x))
                    .max(gx0 + 1.0);
                if cluster != Some(glyph.index) {
                    cluster = Some(glyph.index);
                    let cluster_end = glyphs[g_idx + 1..].iter()
                        .find(|(_, next)| next.index != glyph.index)
                        .map_or(line_w, |(_, next)| f32::from(next.position.x));
                    cluster_center = (gx0 + cluster_end.max(gx0 + 1.0)) * 0.5;
                }
                let gx_screen_l = text_left + gx0;
                let gx_screen_r = text_left + gx1;

                let word_index = words.partition_point(|word| word.visual_range.end <= glyph.index);
                let word_idx = words
                    .get(word_index)
                    .filter(|word| word.visual_range.contains(&glyph.index))
                    .map(|_| word_index);

                let word_state = word_idx.map(|wi| &word_states[wi]);
                let glyph_style = vocal_lift::WordGlyphStyle::new(font_size, 1.0);
                let (origin_x, glyph_style, baseline) = word_state.map_or(
                    (px(gx_screen_l), glyph_style, resting_baseline),
                    |st| {
                        let start = st.belt.start;
                        let width = st.belt.end - start;
                        if st.motion.held <= 0.0
                            || width == 0.0
                            || !(start.min(st.belt.end)..start.max(st.belt.end)).contains(&cluster_center)
                        {
                            return (px(gx_screen_l), glyph_style, st.baseline);
                        }
                        let letter = st.motion.letter((cluster_center - start) / width);
                        let growth = letter.growth * lift_t * lift_scale;
                        let center = text_left + cluster_center;
                        // Keep each letter anchored to its shaped cluster as it grows.
                        let x = gx_screen_l + growth * (gx_screen_l - center + (center - st.center_x) * 0.45);
                        let y = baseline_y - px(font_size * (letter.lift_em * lift_t * lift_scale - 0.34 * growth));
                        (
                            px(x),
                            vocal_lift::WordGlyphStyle::new(font_size, 1.0 + growth),
                            vocal_lift::WordBaseline::new(y, scale),
                        )
                    },
                );
                let pad = 3.0 + word_state.map_or(0.0, |st| st.motion.held * font_size * 0.10);
                let clip_l = snap(gx_screen_l - pad);
                let clip_r = snap(gx_screen_r + pad);

                let paint_one = |alpha: f32, window: &mut Window| {
                    baseline.paint_glyph(
                        window,
                        origin_x,
                        glyph,
                        font_id,
                        glyph_style,
                        base_color.alpha(alpha),
                    );
                };

                if let Some(st) = word_state {
                    if st.unsung {
                        paint_one(dim_alpha, window);
                    } else if st.fully_sung || clip_r <= st.feather.left {
                        paint_one(bright_alpha, window);
                    } else if clip_l >= st.feather.right() || glyph.is_emoji {
                        paint_one(dim_alpha, window);
                    } else {
                        st.feather.paint(
                            window,
                            Bounds::new(
                                point(px(clip_l), clip_top),
                                size(px(clip_r - clip_l), clip_h),
                            ),
                            paint_one,
                        );
                    }
                } else {
                    let lead_bright = words.first().is_some_and(|first| {
                        glyph.index < first.visual_range.start && playhead >= first.start
                    });
                    paint_one(if lead_bright { bright_alpha } else { dim_alpha }, window);
                }
            }
        },
    )
    .w_full()
    .h(px(line_h))
    .into_any_element()
}

fn render_queue_body(
    app: &CortlandApp,
    theme: &CortlandTheme,
    scroll: &ScrollHandle,
    fullscreen: Option<FullscreenCompanion>,
    window: &mut Window,
    cx: &mut Context<CortlandApp>,
) -> AnyElement {
    let theme = *theme;
    let text_scale = fullscreen.map_or(1., |style| {
        let available = QUEUE_ROW_H - 4.;
        style
            .text_scale
            .min(available / f32::from(SongRowText::two_line_height(window)))
    });
    let generation = app.queue_generation();
    let source = app.queue_panel_source();
    let source_demand = source.as_ref().and_then(|source| {
        app.demand_cover(source.id, source.artwork_url, QUEUE_SOURCE_ARTWORK_SIZE, cx)
    });
    let mut labels = QueueSectionLabels {
        can_clear_autoplay: false,
        source: source.map(|source| QueueSourceLabel {
            title: source.title.into(),
            cover: app.cover_for(source.id),
            placeholder: app.placeholder_cover(),
        }),
        has_queue: app.has_upcoming_tracks_outside_source(),
    };
    let repeat_count = app.queue_repeat_count();
    let repeat_one = repeat_count.is_some() && app.playback_state().repeat == RepeatMode::One;
    let heading_h = f32::from(window.pixel_snap(rems(1.75).to_pixels(window.rem_size())));
    let reorder_motion = QUEUE_REORDER_SPRING.with_travel(!theme.reduce_motion);
    let has_source = !repeat_one
        && app
            .upcoming_queue_entries()
            .any(|(entry, _)| entry.placement.is_none());
    let repeat_summary = repeat_count.filter(|_| !has_source);
    let show_repeat_source_header = repeat_summary.is_some() && !repeat_one;
    let repeated_track = app.current_track().filter(|_| repeat_one);
    let repeat_height = repeat_summary.map_or(0., |_| {
        f32::from(rems(1.5).to_pixels(window.rem_size()))
            + if show_repeat_source_header {
                heading_h
            } else {
                0.
            }
            + if repeated_track.is_some() {
                QUEUE_ROW_STRIDE
            } else {
                0.
            }
    });
    let mut autoplay = app.autoplay_tracks().peekable();
    let has_autoplay_tracks = autoplay.peek().is_some();
    let autoplay_loading = queue_loading_status(
        crate::labels::FINDING_RELATED.text(),
        !has_autoplay_tracks && app.autoplay_is_loading(),
        theme,
        window,
        cx,
    );
    let mut layout = QueueRowLayout {
        height: if repeat_one { repeat_height } else { 0. },
        motion: reorder_motion,
    };
    let mut previous_section = None;
    let mut rows: Vec<_> = app
        .upcoming_queue_entries()
        .filter(|(entry, _)| !repeat_one || entry.placement.is_some())
        .map(|(entry, track)| {
            let section = QueueSection::for_placement(entry.placement);
            let heading = (previous_section != Some(section)).then(|| {
                layout.height += heading_h;
                section
            });
            previous_section = Some(section);
            layout.push(
                queue_row_id(entry.source_index, track),
                track,
                QueueDrag {
                    generation,
                    entry: QueueDragEntry::Upcoming(entry.source_index),
                },
                heading,
                window,
                cx,
            )
        })
        .collect();
    let can_reorder_upcoming = rows.len() > 1;
    let repeat_top = if repeat_one { 0. } else { layout.height };
    if !repeat_one {
        layout.height += repeat_height;
    }

    let show_autoplay = has_autoplay_tracks || autoplay_loading.is_some();
    labels.can_clear_autoplay = has_autoplay_tracks;
    let autoplay_top = spring(
        "queue-autoplay-top",
        layout.height,
        reorder_motion,
        window,
        cx,
    );
    let autoplay_start = rows.len();
    let autoplay_revision = app.autoplay_revision();
    if show_autoplay {
        layout.height += heading_h;
        rows.extend(autoplay.map(|track| {
            layout.push(
                format!("autoplay-{}", track.id).into(),
                track,
                QueueDrag {
                    generation,
                    entry: QueueDragEntry::Autoplay {
                        revision: autoplay_revision,
                        occurrence: app.autoplay_occurrence(track),
                    },
                },
                None,
                window,
                cx,
            )
        }));
    }
    let repeat_top = spring("queue-repeat-top", repeat_top, reorder_motion, window, cx);
    let repeat_alpha = spring(
        "queue-repeat-opacity",
        f32::from(repeat_summary.is_some()),
        TAB_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let list_h = layout.reveal_rows(&mut rows, window, cx);
    let mut previous_bottom = 0.;
    let headings: Vec<_> = rows
        .iter_mut()
        .filter_map(|row| {
            let gap = (row.slot_y - previous_bottom).clamp(0., heading_h);
            previous_bottom = row.slot_y + QUEUE_ROW_STRIDE;
            row.heading
                .take()
                .map(|title| (title, row.slot_y - gap, gap / heading_h))
        })
        .collect();
    let pins = window
        .use_keyed_state("queue-interaction-pins", cx, |_, _| {
            Rc::new(QueueInteractionPins::default())
        })
        .read(cx)
        .clone();
    let app_entity = cx.entity();
    let can_reorder_autoplay = rows.len() - autoplay_start > 1;
    let drag_scroll = scroll.clone();

    let app_ref = app_entity.downgrade();
    let availability = app.queue_availability();
    let autoplay_toggle = queue_autoplay_toggle(app, heading_h, theme, cx);
    let empty_alpha = spring(
        "queue-empty-opacity",
        f32::from(availability == QueueAvailability::Empty),
        TAB_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let history = app
        .playback_history()
        .map(|(index, track)| (track, FixedQueueAction::History(index)))
        .collect::<Vec<_>>();
    let top_padding = window.pixel_snap(fullscreen.map_or(px(56.), |style| style.padding));
    let history_height = if history.is_empty() {
        0.
    } else {
        f32::from(top_padding) + heading_h + history.len() as f32 * QUEUE_ROW_STRIDE
    };
    let history_gesture = window
        .use_keyed_state("queue-history-scroll", cx, |_, _| {
            Rc::new(RefCell::new(QueueHistoryScroll::default()))
        })
        .read(cx)
        .clone();
    update_queue_history_scroll(&history_gesture, history_height, scroll, theme, window, cx);
    let history_input = history_gesture.clone();
    let history_scroll = scroll.clone();
    let repeat = repeat_summary.map(|count| {
        div()
            .absolute()
            .top(px(repeat_top))
            .left_0()
            .right_0()
            .opacity(repeat_alpha)
            .when(show_repeat_source_header, |panel| {
                panel.child(labels.header(
                    QueueSection::Source,
                    0,
                    heading_h,
                    generation,
                    theme,
                    &app_ref,
                ))
            })
            .when_some(repeated_track, |panel, track| {
                panel.child(fixed_queue_rows(
                    vec![(track, FixedQueueAction::RepeatOne)],
                    theme,
                    text_scale,
                    &app_ref,
                ))
            })
            .child(queue_repeat_status(count, repeat_one, theme))
    });
    let autoplay_header = show_autoplay.then(|| {
        let opacity = ((list_h - autoplay_top) / heading_h).clamp(0., 1.);
        div()
            .absolute()
            .top(px(autoplay_top))
            .left_0()
            .right_0()
            .opacity(opacity)
            .child(labels.header(
                QueueSection::Autoplay,
                0,
                heading_h,
                generation,
                theme,
                &app_ref,
            ))
    });
    let upcoming_labels = labels.clone();
    let next = div()
        .id("queue-upcoming-content")
        .min_h(relative(1.))
        .flex_none()
        .pt(top_padding)
        .pb(fullscreen.map_or(px(120.), |style| style.padding))
        .flex()
        .flex_col()
        .children(source_demand)
        .on_scroll(move |event, window, cx| {
            if !theme.reduce_motion
                && !cx.reduce_motion()
                && !cx.has_active_drag()
                && history_input
                    .borrow_mut()
                    .scroll(event, &history_scroll, window)
            {
                cx.stop_propagation();
            }
        })
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .pl_2()
                .text_size(px(15. * text_scale))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.text_primary)
                .h(px(heading_h))
                .child(crate::labels::PLAYING_NEXT.text())
                .child(autoplay_toggle),
        )
        .children(queue_loading_status(
            crate::labels::LOADING_PLAYLIST.text(),
            availability == QueueAvailability::LoadingPlaylist,
            theme,
            window,
            cx,
        ))
        .child(viewport_elements(
            size(relative(1.).into(), px(list_h).into()),
            move |bounds, window, cx| {
                let mask = window.content_mask().bounds;
                let clip = mask.dilate(px(QUEUE_ROW_STRIDE));
                let eager = window.is_a11y_active();
                let pinned = [pins.swipe.get(), pins.drag.get()];
                let app = app_entity.read(cx);
                let context = QueueRowContext {
                    app,
                    entity: app_entity.downgrade(),
                    pins,
                    drag_scroll: Some(&drag_scroll),
                    can_reorder_upcoming,
                    can_reorder_autoplay,
                    theme,
                    text_scale,
                };
                [Some(
                    div()
                        .relative()
                        .size_full()
                        .children(repeat)
                        .children(autoplay_header)
                        .children(headings.into_iter().enumerate().map(
                            |(index, (section, top, opacity))| {
                                div()
                                    .absolute()
                                    .top(px(top))
                                    .left_0()
                                    .right_0()
                                    .opacity(opacity)
                                    .child(upcoming_labels.header(
                                        section,
                                        index,
                                        heading_h,
                                        generation,
                                        theme,
                                        &context.entity,
                                    ))
                            },
                        ))
                        .children(rows.into_iter().filter_map(|slot| {
                            let top = bounds.top() + px(slot.top());
                            (eager
                                || pinned.contains(&Some(slot.entry))
                                || mask.size.width > Pixels::ZERO
                                    && mask.size.height > Pixels::ZERO
                                    && bounds.left() < clip.right()
                                    && bounds.right() > clip.left()
                                    && top < clip.bottom()
                                    && top + px(QUEUE_ROW_H) > clip.top())
                            .then(|| context.build(slot))
                            .flatten()
                        }))
                        .into_any_element(),
                )]
            },
        ))
        .children(autoplay_loading)
        .when(empty_alpha > 0.01, |panel| {
            panel.child(
                div()
                    .id("queue-empty")
                    .role(Role::Status)
                    .flex_1()
                    .min_h(rems(3.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_center()
                    .text_size(rems(0.875 * text_scale))
                    .text_color(theme.text_secondary)
                    .opacity(empty_alpha)
                    .child(crate::labels::EMPTY_QUEUE.text()),
            )
        });

    div()
        .id("queue-scroll")
        .flex_1()
        .overflow_y_scroll()
        .restrict_scroll_to_axis()
        .track_scroll(scroll)
        .pl_5()
        .pr_6()
        .flex()
        .flex_col()
        .when(!history.is_empty(), |panel| {
            panel.child(
                div()
                    .flex_none()
                    .pt(top_padding)
                    .child(fixed_queue_rows(history, theme, text_scale, &app_ref))
                    .child(labels.header(
                        QueueSection::History,
                        0,
                        heading_h,
                        generation,
                        theme,
                        &app_ref,
                    )),
            )
        })
        .child(next)
        .into_any_element()
}

#[derive(Clone)]
struct QueueSectionLabels {
    can_clear_autoplay: bool,
    source: Option<QueueSourceLabel>,
    has_queue: bool,
}

#[derive(Clone)]
struct QueueSourceLabel {
    title: SharedString,
    cover: CoverImage,
    placeholder: CoverImage,
}

impl QueueSectionLabels {
    fn header(
        &self,
        section: QueueSection,
        index: usize,
        height: f32,
        generation: u64,
        theme: CortlandTheme,
        app: &WeakEntity<CortlandApp>,
    ) -> Div {
        let (label, clear_label) = match section {
            QueueSection::Manual => (
                crate::labels::QUEUE.text(),
                crate::labels::CLEAR_QUEUE.text(),
            ),
            QueueSection::Source => (
                if self.has_queue {
                    crate::labels::CONTINUE_PLAYING.text()
                } else {
                    crate::labels::PLAYING.text()
                },
                crate::labels::CLEAR_SOURCE.text(),
            ),
            QueueSection::AfterSource => (
                crate::labels::QUEUED_AFTER.text(),
                crate::labels::CLEAR_AFTER.text(),
            ),
            QueueSection::Last => (
                crate::labels::QUEUED_LAST.text(),
                crate::labels::CLEAR_LAST.text(),
            ),
            QueueSection::Autoplay => (
                crate::labels::AUTOPLAY.text(),
                crate::labels::CLEAR_AUTOPLAY.text(),
            ),
            QueueSection::History => (
                crate::labels::HISTORY.text(),
                crate::labels::CLEAR_HISTORY.text(),
            ),
        };
        queue_heading_row(height, theme)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .when(section == QueueSection::Autoplay, |row| {
                        row.gap_1p5().child(icon(
                            CortlandIcon::Infinity,
                            px(16.),
                            theme.text_secondary,
                        ))
                    })
                    .child(
                        div()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label),
                    )
                    .when_some(
                        self.source.as_ref().filter(|_| {
                            matches!(section, QueueSection::Source | QueueSection::AfterSource)
                        }),
                        |row, source| {
                            row.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .min_w_0()
                                    .gap_1p5()
                                    .font_weight(FontWeight::NORMAL)
                                    .text_color(theme.text_primary)
                                    .child(div().flex_none().child(ArtworkReveal::new(
                                        format!("queue-source-art-{label}-{index}"),
                                        source.cover.clone(),
                                        source.placeholder.clone(),
                                        QUEUE_SOURCE_ARTWORK_SIZE,
                                        px(3.),
                                        theme,
                                    )))
                                    .child(div().min_w_0().truncate().child(source.title.clone())),
                            )
                        },
                    ),
            )
            .when(
                section != QueueSection::Autoplay || self.can_clear_autoplay,
                |row| {
                    row.child(queue_clear_button(
                        section,
                        clear_label,
                        index,
                        height,
                        generation,
                        theme,
                        app,
                    ))
                },
            )
    }
}

fn queue_heading_row(height: f32, theme: CortlandTheme) -> Div {
    div()
        .h(px(height))
        .flex_none()
        .flex()
        .items_center()
        .justify_between()
        .gap_1()
        .pl_2()
        .text_size(rems(0.875))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(theme.text_secondary)
}

fn queue_clear_button(
    section: QueueSection,
    label: &'static str,
    index: usize,
    height: f32,
    generation: u64,
    theme: CortlandTheme,
    app: &WeakEntity<CortlandApp>,
) -> SpringIconButton {
    let app = app.clone();
    SpringIconButton::new(
        format!("queue-{label}-{index}"),
        CortlandIcon::Trash,
        height,
        14.,
        false,
        theme.destructive_text,
        theme.accent_soft,
        theme.row_hover,
        move |_, window, cx| {
            let _ = app.update(cx, |app, cx| {
                app.request_clear_section(section, generation, window, cx)
            });
        },
    )
    .tooltip(label, theme)
}

fn queue_autoplay_toggle(
    app: &CortlandApp,
    height: f32,
    theme: CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> SpringIconButton {
    let enabled = app.app_settings().playback_behavior.autoplay_similar;
    SpringIconButton::new(
        "queue-autoplay-toggle",
        SpringButtonGlyph::Custom(Box::new(move |size, _, window, cx| {
            let slash = spring(
                "queue-autoplay-slash",
                f32::from(!enabled),
                TAB_SPRING.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0., 1.);
            crate::components::glass::slashed_icon(
                CortlandIcon::Infinity,
                size,
                theme.text_secondary,
                slash,
            )
        })),
        height,
        19.,
        false,
        theme.text_secondary,
        theme.accent_soft,
        theme.row_hover,
        cx.listener(|app, _, _, cx| app.toggle_queue_autoplay(cx)),
    )
    .tooltip(
        if enabled {
            crate::labels::AUTOPLAY_OFF.text()
        } else {
            crate::labels::AUTOPLAY_ON.text()
        },
        theme,
    )
}

fn queue_loading_status(
    label: &'static str,
    loading: bool,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Option<Stateful<Div>> {
    let alpha = spring(
        ("queue-loading", label),
        f32::from(loading),
        TAB_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    (alpha > 0.01).then(|| {
        div()
            .id(label)
            .role(Role::Status)
            .aria_label(label)
            .flex()
            .items_center()
            .justify_center()
            .h(rems(1.6 * alpha))
            .opacity(alpha)
            .child(loading_indicator(&theme, theme.text_secondary))
    })
}

fn queue_repeat_status(count: usize, one: bool, theme: CortlandTheme) -> impl IntoElement {
    let glyph = if one {
        CortlandIcon::RepeatOne
    } else {
        CortlandIcon::Repeat
    };
    div()
        .id("queue-repeat-status")
        .role(Role::Status)
        .flex()
        .items_center()
        .justify_center()
        .gap_2()
        .px_2()
        .h(rems(1.5))
        .text_sm()
        .text_color(theme.text_secondary)
        .child(icon(glyph, px(14.), theme.text_secondary))
        .child(if one {
            crate::labels::REPEATING_ONE.text().to_owned()
        } else {
            crate::labels::REPEATING_SOURCE
                .with(&crate::metadata::METADATA.count(crate::metadata::Unit::Song, count as u64))
        })
}

struct QueueRowLayout {
    height: f32,
    motion: Spring,
}

impl QueueRowLayout {
    fn push(
        &mut self,
        id: SharedString,
        track: &Track,
        entry: QueueDrag,
        heading: Option<QueueSection>,
        window: &mut Window,
        cx: &mut App,
    ) -> QueueRowSlot {
        let slot_y = spring(
            ("queue-y", id.clone()),
            self.height,
            self.motion,
            window,
            cx,
        );
        self.height += QUEUE_ROW_STRIDE;
        QueueRowSlot {
            id,
            heading,
            track_id: track.id.clone(),
            entry,
            slot_y,
            reveal_alpha: 1.,
        }
    }

    fn reveal_rows(&self, rows: &mut [QueueRowSlot], window: &mut Window, cx: &mut App) -> f32 {
        let height = spring("queue-list-height", self.height, self.motion, window, cx).max(0.);
        // Clipped rows still constrain the row above them. The list edge staggers new tail rows.
        let mut bottom = height;
        for row in rows.iter_mut().rev() {
            row.reveal_alpha = ((bottom - (row.slot_y + QUEUE_ROW_STRIDE * 0.45))
                / (QUEUE_ROW_STRIDE * 0.55))
                .clamp(0., 1.);
            bottom = bottom.min(row.slot_y);
        }
        height
    }
}

struct QueueRowSlot {
    id: SharedString,
    heading: Option<QueueSection>,
    track_id: String,
    entry: QueueDrag,
    slot_y: f32,
    reveal_alpha: f32,
}

impl QueueRowSlot {
    fn top(&self) -> f32 {
        self.slot_y - (1. - self.reveal_alpha) * 6.
    }
}

#[derive(Default)]
struct QueueInteractionPins {
    swipe: Cell<Option<QueueDrag>>,
    drag: Cell<Option<QueueDrag>>,
}

struct QueueRowContext<'a> {
    app: &'a CortlandApp,
    entity: WeakEntity<CortlandApp>,
    pins: Rc<QueueInteractionPins>,
    drag_scroll: Option<&'a ScrollHandle>,
    can_reorder_upcoming: bool,
    can_reorder_autoplay: bool,
    theme: CortlandTheme,
    text_scale: f32,
}

impl QueueRowContext<'_> {
    fn build(&self, slot: QueueRowSlot) -> Option<SpringQueueRow> {
        let entry = slot.entry;
        let (track, menu, can_reorder) = match entry.entry {
            QueueDragEntry::Upcoming(occurrence) => {
                let track = self.app.library_track(&slot.track_id)?;
                let menu = MenuTarget::queue_song(&track.id, entry.generation, occurrence);
                (track, menu, self.can_reorder_upcoming)
            }
            QueueDragEntry::Autoplay { .. } => {
                let track = self.app.autoplay_track(&slot.track_id)?;
                (
                    track,
                    MenuTarget::song(&track.id),
                    self.can_reorder_autoplay,
                )
            }
        };
        let drag_scroll = self.drag_scroll.filter(|_| can_reorder);
        let swipe = drag_scroll.map(|_| {
            let app = self.entity.clone();
            let pins = self.pins.clone();
            let front_label = match entry.entry {
                QueueDragEntry::Upcoming(_) => crate::labels::PLAY_NEXT.text(),
                QueueDragEntry::Autoplay { .. } => crate::labels::MOVE_FRONT.text(),
            };
            SongQueueSwipe::reorder(front_label, move |placement, cx| {
                let _ = app.update(cx, |app, cx| entry.move_to_edge(app, placement, cx));
            })
            .pin_while_swiping(move |active| {
                if active {
                    pins.swipe.set(Some(entry));
                } else if pins.swipe.get() == Some(entry) {
                    pins.swipe.set(None);
                }
            })
        });
        let app = self.entity.clone();
        let top = slot.top();
        let mut row = self.track_row(
            track,
            slot.id,
            false,
            menu,
            Box::new(move |_, _, cx| {
                let _ = app.update(cx, |app, cx| match entry.entry {
                    QueueDragEntry::Upcoming(occurrence) => {
                        app.play_queue_entry(occurrence, &slot.track_id, cx)
                    }
                    QueueDragEntry::Autoplay { .. } => app.play_autoplay_entry(&slot.track_id, cx),
                });
            }),
        );
        row.swipe = swipe;
        row.drag = drag_scroll.cloned().map(|scroll| (entry, scroll));
        row.top = top;
        row.reveal_alpha = slot.reveal_alpha;
        Some(row)
    }

    fn track_row(
        &self,
        track: &Track,
        id: SharedString,
        current: bool,
        menu: MenuTarget,
        on_play: ClickHandler,
    ) -> SpringQueueRow {
        SpringQueueRow {
            swipe: None,
            drag: None,
            app: self.entity.clone(),
            pins: self.pins.clone(),
            id,
            cover: self.app.track_cover_art(track).clone(),
            demand: self
                .app
                .demand_track_cover(track, QUEUE_ARTWORK_SIZE, self.entity.clone()),
            placeholder: self.app.placeholder_cover(),
            current,
            playing: self.app.playback_state().is_playing,
            title: track.title.clone().into(),
            artist: track.artist.clone(),
            duration: track.duration.as_secs(),
            top: 0.,
            reveal_alpha: 1.,
            theme: self.theme,
            text_scale: self.text_scale,
            on_menu: menu_trigger(self.entity.clone(), menu),
            on_play,
        }
    }
}

#[derive(Clone, Copy)]
enum FixedQueueAction {
    History(usize),
    RepeatOne,
}

fn fixed_queue_rows(
    tracks: Vec<(&Track, FixedQueueAction)>,
    theme: CortlandTheme,
    text_scale: f32,
    app_ref: &WeakEntity<CortlandApp>,
) -> impl IntoElement {
    let tracks = tracks
        .into_iter()
        .map(|(track, action)| (track.id.clone(), action))
        .collect::<Vec<_>>();
    let height = tracks.len() as f32 * QUEUE_ROW_STRIDE;
    let app_ref = app_ref.clone();
    viewport_elements(
        size(relative(1.).into(), px(height).into()),
        move |bounds, window, cx| {
            let Some(entity) = app_ref.upgrade() else {
                return [None];
            };
            let app = entity.read(cx);
            let context = QueueRowContext {
                app,
                entity: app_ref,
                pins: Rc::new(QueueInteractionPins::default()),
                drag_scroll: None,
                can_reorder_upcoming: false,
                can_reorder_autoplay: false,
                theme,
                text_scale,
            };
            let mask = window.content_mask().bounds;
            let eager = window.is_a11y_active();
            if !eager && !mask.intersects(&bounds) {
                return [None];
            }
            let visible = mask.intersect(&bounds);
            let first = ((f32::from(visible.top() - bounds.top()) / QUEUE_ROW_STRIDE).floor()
                as usize)
                .saturating_sub(1);
            let end = ((f32::from(visible.bottom() - bounds.top()) / QUEUE_ROW_STRIDE).ceil()
                as usize
                + 1)
            .min(tracks.len());
            let range = if eager {
                0..tracks.len()
            } else {
                first.min(end)..end
            };
            let rows = range.filter_map(|index| {
                let (id, action) = &tracks[index];
                let action = *action;
                let (key, track, current) = match action {
                    FixedQueueAction::History(index) => (
                        format!("history-{index}-{id}"),
                        app.history_track(index).filter(|track| track.id == *id)?,
                        false,
                    ),
                    FixedQueueAction::RepeatOne => (
                        format!("repeat-{id}"),
                        app.current_track().filter(|track| track.id == *id)?,
                        true,
                    ),
                };
                let app = context.entity.clone();
                let id = id.clone();
                let mut row = context.track_row(
                    track,
                    key.into(),
                    current,
                    MenuTarget::song(&id),
                    Box::new(move |_, _, cx| {
                        let _ = app.update(cx, |app, cx| match action {
                            FixedQueueAction::History(index) => {
                                if app.history_track(index).is_some_and(|track| track.id == id) {
                                    app.play_history_entry(index, cx);
                                }
                            }
                            FixedQueueAction::RepeatOne => app.toggle_play_pause(cx),
                        });
                    }),
                );
                row.top = index as f32 * QUEUE_ROW_STRIDE;
                Some(row)
            });
            [Some(
                div()
                    .relative()
                    .size_full()
                    .children(rows)
                    .into_any_element(),
            )]
        },
    )
}

const HISTORY_SCROLL_THRESHOLD: f32 = 16.;
const HISTORY_SCROLL_SPRING: Spring = Spring::new(Duration::from_millis(225))
    .with_damping(0.78)
    .with_epsilon(0.1);

#[derive(Default)]
struct QueueHistoryScroll {
    height: f32,
    pull: f32,
    settle: Option<f32>,
}

impl QueueHistoryScroll {
    fn scroll(&mut self, event: &ScrollEvent, scroll: &ScrollHandle, window: &mut Window) -> bool {
        if self.height <= 0. {
            return false;
        }
        let delta = event.delta.pixel_delta(window.line_height());
        if matches!(event.touch_phase, TouchPhase::Ended | TouchPhase::Cancelled) && self.pull > 0.
        {
            self.pull = 0.;
            self.settle = Some(0.);
            window.refresh();
            return true;
        }
        if delta.y == Pixels::ZERO || delta.x.abs() > delta.y.abs() {
            return false;
        }
        let offset = f32::from(scroll.offset().y) + self.height;
        let dy = f32::from(delta.y);
        let settling = self.settle.take();
        if dy > 0.
            && let Some(target) = settling.filter(|&target| target > 0.)
        {
            self.settle = Some((target + dy).min(self.height));
            window.refresh();
            return true;
        }
        if dy > 0. && offset > HISTORY_SCROLL_THRESHOLD * 0.25 && offset < self.height {
            scroll.set_offset(point(px(0.), px((offset + dy - self.height).min(0.))));
            window.refresh();
            return true;
        }
        if dy < 0. || offset >= self.height || offset + dy <= 0. {
            self.pull = 0.;
            return false;
        }

        // Only damp the part of a gesture that crosses the Playing Next boundary.
        self.pull += (dy + offset.min(0.)).max(0.);
        let resisted = self.pull.min(HISTORY_SCROLL_THRESHOLD) * 0.25;
        scroll.set_offset(point(px(0.), px(resisted - self.height)));
        if self.pull >= HISTORY_SCROLL_THRESHOLD {
            self.settle = Some(
                (self.pull - HISTORY_SCROLL_THRESHOLD)
                    .max(24.)
                    .min(self.height),
            );
            self.pull = 0.;
        } else if !event.delta.precise() {
            self.pull = 0.;
            self.settle = Some(0.);
        }
        window.refresh();
        true
    }
}

fn update_queue_history_scroll(
    state: &RefCell<QueueHistoryScroll>,
    height: f32,
    scroll: &ScrollHandle,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) {
    let mut state = state.borrow_mut();
    let mut offset = f32::from(scroll.offset().y);
    if state.height != height {
        // An arriving history row shouldn't move Playing Next under the pointer.
        offset = (offset + state.height - height).min(0.);
        scroll.set_offset(point(px(0.), px(offset)));
        state.height = height;
        state.pull = 0.;
        state.settle = None;
    }
    let relative = offset + height;
    let value = spring(
        "queue-history-settle",
        state.settle.unwrap_or(relative),
        HISTORY_SCROLL_SPRING.with_travel(state.settle.is_some() && !theme.reduce_motion),
        window,
        cx,
    );
    if let Some(target) = state.settle {
        scroll.set_offset(point(px(0.), px((value - height).min(0.))));
        if (value - target).abs() <= 0.1 {
            state.settle = None;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct QueueDrag {
    generation: u64,
    entry: QueueDragEntry,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum QueueDragEntry {
    Upcoming(usize),
    Autoplay { revision: u64, occurrence: usize },
}

impl QueueDrag {
    fn can_drop_on(self, target: Self) -> bool {
        self.generation == target.generation
            && self != target
            && match (self.entry, target.entry) {
                (QueueDragEntry::Upcoming(_), QueueDragEntry::Upcoming(_)) => true,
                (
                    QueueDragEntry::Autoplay { revision: from, .. },
                    QueueDragEntry::Autoplay { revision: to, .. },
                ) => from == to,
                _ => false,
            }
    }

    fn move_to(self, target: Self, app: &mut CortlandApp, cx: &mut Context<CortlandApp>) {
        if !self.can_drop_on(target) || self.generation != app.queue_generation() {
            return;
        }
        match (self.entry, target.entry) {
            (QueueDragEntry::Upcoming(from), QueueDragEntry::Upcoming(to)) => {
                app.move_upcoming_track(self.generation, from, to, cx);
            }
            (
                QueueDragEntry::Autoplay {
                    revision,
                    occurrence: from,
                },
                QueueDragEntry::Autoplay { occurrence: to, .. },
            ) => {
                app.move_autoplay_track(revision, from, to, cx);
            }
            _ => {}
        }
    }

    fn move_to_edge(
        self,
        app: &mut CortlandApp,
        placement: cortland_core::QueuePlacement,
        cx: &mut Context<CortlandApp>,
    ) {
        if self.generation != app.queue_generation() {
            return;
        }
        match self.entry {
            QueueDragEntry::Upcoming(occurrence) => {
                app.move_upcoming_track_to_edge(self.generation, occurrence, placement, cx);
            }
            QueueDragEntry::Autoplay {
                revision,
                occurrence,
            } => {
                app.move_autoplay_track_to_edge(revision, occurrence, placement, cx);
            }
        }
    }
}

#[derive(Clone)]
struct QueueRowVisual {
    id: SharedString,
    title: SharedString,
    artist: String,
    duration: u64,
    cover: CoverArt,
    placeholder: CoverImage,
    current: bool,
    glyph: PlaybackGlyph,
    hover_t: f32,
    nudge_x: f32,
    theme: CortlandTheme,
    text_scale: f32,
}

impl QueueRowVisual {
    fn frame(&self, bg: Hsla) -> Div {
        let theme = self.theme;
        div()
            .relative()
            .h(px(QUEUE_ROW_H))
            .px_2()
            .rounded(px(10.))
            .bg(bg)
            .flex()
            .items_center()
            .gap_3()
            .child(
                SongArtwork {
                    id: self.id.clone(),
                    cover: self.cover.clone(),
                    size: QUEUE_ARTWORK_SIZE,
                    theme,
                    glyph: self.glyph,
                }
                .revealed(self.placeholder.clone()),
            )
            .child(
                SongRowText {
                    title: self.title.clone(),
                    title_weight: if self.current {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    },
                    title_color: theme.text_primary.alpha(0.92 + self.hover_t * 0.08),
                    explicit: false,
                    title_accessory: None,
                    subtitle: (!self.artist.trim().is_empty()).then(|| {
                        song_row_subtitle(self.artist.clone(), &theme)
                            .text_size(rems(crate::theme::SONG_ROW_SUBTITLE_SIZE * self.text_scale))
                            .into_any_element()
                    }),
                }
                .into_div_scaled(&theme, self.text_scale)
                .pl(px(self.nudge_x.max(0.))),
            )
            .child(
                div()
                    .font(tabular_sans_font())
                    .text_size(px(12. * self.text_scale))
                    .text_color(theme.text_muted)
                    .child(format_duration(self.duration)),
            )
    }
}

struct QueueDragPreview {
    visual: QueueRowVisual,
    width: Pixels,
}

impl Render for QueueDragPreview {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = self.visual.theme;
        self.visual
            .frame(theme.settings_surface)
            .w(self.width)
            .shadow(vec![
                BoxShadow::new(Pixels::ZERO, px(6.), theme.dock_shadow_color.alpha(0.4))
                    .blur_radius(px(18.)),
            ])
            .child(crate::components::glass::drag_grip(theme))
    }
}

fn scroll_queue_during_drag(
    scroll: ScrollHandle,
    source: Entity<QueueRowInteract>,
    pins: Rc<QueueInteractionPins>,
    window: &mut Window,
    cx: &mut App,
) {
    if !cx.has_active_drag() {
        pins.drag.set(None);
        source.update(cx, |state, cx| {
            state.drag_source = false;
            cx.notify();
        });
        return;
    }
    let bounds = scroll.bounds();
    let position = window.mouse_position();
    if bounds.contains(&position) {
        let edge = rems(3.).to_pixels(window.rem_size());
        let inset = bounds.top() + edge - position.y;
        let outset = position.y - (bounds.bottom() - edge);
        let step = (inset.max(px(0.)) - outset.max(px(0.))) * 0.25;
        let current = scroll.offset();
        let next = (current.y + step).clamp(-scroll.max_offset().y, px(0.));
        if next != current.y {
            scroll.set_offset(point(current.x, next));
            window.refresh();
        }
    }
    window.on_next_frame(move |window, cx| {
        scroll_queue_during_drag(scroll, source, pins, window, cx)
    });
}

#[derive(Default, Clone, Copy)]
struct QueueRowInteract {
    hovered: bool,
    pressed: bool,
    drag_over: bool,
    drag_source: bool,
}

fn queue_row_id(source_index: usize, track: &Track) -> SharedString {
    format!("queue-{}-{source_index}", track.id).into()
}

/// Spring-animated Playing Next row keyed by queue entry:
/// - Glides smoothly to its new vertical slot whenever the queue advances or reorders
/// - Reveals one-by-one as rows below glide down to open physical space
/// - Animates hover highlight, subtle horizontal nudge, and tactile press feedback
#[derive(IntoElement)]
struct SpringQueueRow {
    swipe: Option<SongQueueSwipe>,
    drag: Option<(QueueDrag, ScrollHandle)>,
    app: WeakEntity<CortlandApp>,
    pins: Rc<QueueInteractionPins>,
    id: SharedString,
    title: SharedString,
    artist: String,
    duration: u64,
    top: f32,
    reveal_alpha: f32,
    cover: CoverArt,
    demand: Option<AnyElement>,
    placeholder: CoverImage,
    current: bool,
    playing: bool,
    theme: CortlandTheme,
    text_scale: f32,
    on_menu: MenuTrigger,
    on_play: ClickHandler,
}

impl RenderOnce for SpringQueueRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let key = self.id.clone();
        let interact = window.use_keyed_state(
            (ElementId::from(self.id.clone()), "interaction"),
            cx,
            |_, _| QueueRowInteract::default(),
        );
        let snap = *interact.read(cx);

        let hover_t = spring(
            ("queue-hover", key.clone()),
            if snap.hovered { 1.0_f32 } else { 0.0 },
            QUEUE_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            ("queue-press", key),
            if snap.pressed { 1.0_f32 } else { 0.0 },
            QUEUE_PRESS_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let theme = self.theme;
        let drag_t = spring(
            ("queue-drag-over", self.id.clone()),
            f32::from(snap.drag_over && cx.has_active_drag()),
            QUEUE_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let source_t = spring(
            ("queue-drag-source", self.id.clone()),
            f32::from(snap.drag_source && cx.has_active_drag()),
            QUEUE_HOVER_SPRING.with_travel(!self.theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let hover = theme
            .row_hover
            .alpha(theme.row_hover.a * (hover_t * 0.85 + press_t * 0.35));
        let bg = hover.blend(theme.row_active.alpha(theme.row_active.a * drag_t));
        let nudge_x = hover_t * 2.0 - press_t * 1.0;

        let hover_st = interact.clone();
        let down_st = interact.clone();
        let up_st = interact.clone();
        let up_out_st = interact.clone();

        let visual = QueueRowVisual {
            id: self.id.clone(),
            title: self.title,
            artist: self.artist,
            duration: self.duration,
            cover: self.cover,
            placeholder: self.placeholder,
            current: self.current,
            glyph: PlaybackGlyph::for_song(self.current, self.playing, snap.hovered),
            hover_t,
            nudge_x,
            theme,
            text_scale: self.text_scale,
        };
        let row = visual
            .frame(bg)
            .id(self.id.clone())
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
            .on_mouse_down(MouseButton::Right, self.on_menu)
            .on_click(self.on_play)
            .when_some(self.drag.as_ref(), |row, (entry, _)| {
                let entry = *entry;
                row.on_drop(move |drag: &QueueDrag, _, cx| {
                    let _ = self.app.update(cx, |app, cx| drag.move_to(entry, app, cx));
                })
                .on_drag_move({
                    let interact = interact.clone();
                    move |event: &DragMoveEvent<QueueDrag>, _, cx| {
                        let drag = *event.drag(cx);
                        let entered =
                            drag.can_drop_on(entry) && event.bounds.contains(&event.event.position);
                        interact.update(cx, |state, cx| {
                            if state.drag_over != entered {
                                state.drag_over = entered;
                                cx.notify();
                            }
                        });
                    }
                })
            })
            .when_some(self.drag, |row, (entry, scroll)| {
                let width = Rc::new(Cell::new(Pixels::ZERO));
                let width_at_layout = width.clone();
                row.child(
                    canvas(
                        move |bounds, _, _| width_at_layout.set(bounds.size.width),
                        |_, (), _, _| {},
                    )
                    .absolute()
                    .inset_0(),
                )
                .child(
                    crate::components::glass::drag_grip(theme)
                        .id("queue-drag-handle")
                        .aria_label(crate::labels::DRAG_REORDER.text())
                        .cursor(CursorStyle::OpenHand)
                        .on_click(|_, _, cx| cx.stop_propagation()),
                )
                // Starting the drag on the row makes GPUI retain the full row's grab offset.
                .on_drag(entry, move |_, _, window, cx| {
                    interact.update(cx, |state, cx| {
                        state.drag_source = true;
                        state.pressed = false;
                        cx.notify();
                    });
                    self.pins.drag.set(Some(entry));
                    let pins = self.pins.clone();
                    let source = interact.clone();
                    let scroll = scroll.clone();
                    window.on_next_frame(move |window, cx| {
                        scroll_queue_during_drag(scroll, source, pins, window, cx)
                    });
                    let mut visual = visual.clone();
                    visual.id = format!("{}-drag", visual.id).into();
                    visual.placeholder = visual.cover.image.clone();
                    cx.new(|_| QueueDragPreview {
                        visual,
                        width: width.get(),
                    })
                })
            });
        let id = self.id.clone();
        let row = match self.swipe {
            Some(swipe) => swipe.wrap(id, row, theme, window, cx).into_any_element(),
            None => row.into_any_element(),
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            .top(px(self.top))
            .children(self.demand)
            .opacity(self.reveal_alpha * (1. - source_t))
            .child(row)
    }
}

#[cfg(test)]
mod tests {
    use super::{
        LyricLine, active_instrumental_break, group_segment_words, instrumental_break_before,
        instrumental_dot_alphas, is_active_in_viewport, stabilize_lyrics_playhead,
    };
    use cortland_core::{LyricSpan, LyricVocalist};
    use std::time::Duration;

    pub(super) fn sample_line(start_ms: u64, end_ms: u64, text: &str) -> LyricLine {
        LyricLine {
            untimed: false,
            spatial_offset_ms: None,
            start: Duration::from_millis(start_ms),
            end: Some(Duration::from_millis(end_ms)),
            text: text.to_owned(),
            spans: Vec::new(),
            vocalist: LyricVocalist::Primary,
            background: Vec::new(),
            romanization: None,
            translation: None,
        }
    }

    #[test]
    fn held_syllables_do_not_expand_over_unspaced_neighbors() {
        for text in ["今天我", "キミは", "안녕해", "ภาษา"] {
            let spans: Vec<_> = text
                .char_indices()
                .enumerate()
                .map(|(i, (start, ch))| LyricSpan {
                    range: start..start + ch.len_utf8(),
                    start: Duration::from_secs(i as u64),
                    end: Duration::from_secs(i as u64 + 1),
                })
                .collect();
            let words = group_segment_words(text, 0, &spans);
            assert_eq!(words.len(), spans.len());
            for (word, span) in words.iter().zip(spans) {
                assert!(word.syllabic);
                assert_eq!(word.visual_range, span.range);
                assert_eq!(word.end, span.end);
            }
        }
    }

    #[test]
    fn groups_adjacent_syllables_and_attached_punctuation_into_single_word() {
        let text = "\"cafe\u{301},\" now!";
        let spans = vec![
            LyricSpan {
                range: 1..4, // "caf"
                start: Duration::from_millis(1000),
                end: Duration::from_millis(1300),
            },
            LyricSpan {
                range: 4..7, // "e\u{301}"
                start: Duration::from_millis(1300),
                end: Duration::from_millis(1700),
            },
            LyricSpan {
                range: 10..13, // "now"
                start: Duration::from_millis(1900),
                end: Duration::from_millis(2300),
            },
        ];

        let words = group_segment_words(text, 0, &spans);
        assert_eq!(words.len(), 2);
        assert_eq!(&text[words[0].visual_range.clone()], "\"cafe\u{301},\"");
        assert_eq!(words[0].spans.len(), 2);
        assert_eq!(words[0].start, Duration::from_millis(1000));
        assert_eq!(words[0].end, Duration::from_millis(1700));
        assert_eq!(&text[words[1].visual_range.clone()], "now!");
        assert_eq!(words[1].spans.len(), 1);

        // Wrapped second segment must ignore earlier spans without underflowing.
        let second_seg = group_segment_words("now!", 10, &spans);
        assert_eq!(second_seg.len(), 1);
        assert_eq!(&"now!"[second_seg[0].visual_range.clone()], "now!");
    }

    #[test]
    fn playhead_stabilizer_filters_jitter_and_allows_seeks() {
        let prev = Some(Duration::from_millis(5_000));
        assert_eq!(
            stabilize_lyrics_playhead(prev, Duration::from_millis(4_980)),
            Duration::from_millis(5_000)
        );
        assert_eq!(
            stabilize_lyrics_playhead(prev, Duration::from_millis(5_020)),
            Duration::from_millis(5_020)
        );
        assert_eq!(
            stabilize_lyrics_playhead(prev, Duration::from_millis(4_200)),
            Duration::from_millis(4_200)
        );
    }

    #[test]
    fn short_backing_vocals_do_not_cut_off_a_line_timed_lead() {
        let mut line = sample_line(0, 6000, "Lead");
        line.background.push(cortland_core::LyricSubLine {
            text: "Harmony".into(),
            start: Some(Duration::ZERO),
            end: Some(Duration::from_secs(1)),
            spans: vec![],
        });
        let lines = [line, sample_line(8000, 9000, "Next")];
        assert_eq!(instrumental_break_before(&lines, 1), None);
    }

    #[test]
    fn gap_lookup_handles_equal_starts_and_exact_boundaries() {
        let lines = [
            sample_line(0, 4000, "First"),
            sample_line(0, 2000, "Harmony"),
            sample_line(8000, 9000, "Next"),
        ];
        let at = |ms| active_instrumental_break(&lines, Duration::from_millis(ms));
        assert_eq!(at(3999), None);
        assert_eq!(at(4000).unwrap().0, 2);
        assert_eq!(at(8000), None);
        assert_eq!(at(9000), None);
        assert_eq!(active_instrumental_break(&[], Duration::ZERO), None);
    }

    #[test]
    fn detects_intro_and_interlude_instrumental_breaks() {
        let lyrics = vec![
            sample_line(5_000, 8_000, "First line"),
            sample_line(10_000, 12_000, "Short pause"),
            sample_line(18_500, 21_000, "After solo"),
        ];

        assert_eq!(
            instrumental_break_before(&lyrics, 0),
            Some((Duration::ZERO, Duration::from_millis(5_000)))
        );
        assert_eq!(instrumental_break_before(&lyrics, 1), None);
        assert_eq!(
            instrumental_break_before(&lyrics, 2),
            Some((Duration::from_millis(12_000), Duration::from_millis(18_500)))
        );
        assert_eq!(
            active_instrumental_break(&lyrics, Duration::from_millis(15_000)),
            Some((
                2,
                Duration::from_millis(12_000),
                Duration::from_millis(18_500)
            ))
        );

        let dots = instrumental_dot_alphas(
            Duration::from_millis(14_500),
            Duration::from_millis(12_000),
            Duration::from_millis(18_500),
            0.3,
            0.96,
        );
        assert!(dots[0] > dots[1]);
        assert!(dots[1] >= dots[2]);
    }

    #[test]
    fn viewport_check_requires_active_line_comfortably_visible() {
        assert!(is_active_in_viewport(200.0, 40.0, 100.0, 400.0));
        assert!(!is_active_in_viewport(50.0, 40.0, 100.0, 400.0));
        assert!(!is_active_in_viewport(480.0, 40.0, 100.0, 400.0));
    }
}
