//! Floating controls above the dock: actions for the selected songs, and a
//! notice after each edit with a way to reverse it.
use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::SpringIconButton,
        item_menu::{MenuAction, MenuSubject},
        liquid_glass::{GlassKind, LiquidGlass},
    },
    labels,
    theme::DOCK_HEIGHT,
};
use gpui_kit::base::Link;
use song_edits::{Direction, EditNotice};

const BAR_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.86);
const BAR_HEIGHT: Rems = rems(2.5);
const BAR_PADDING: Rems = rems(0.875);
const BAR_GAP: Rems = rems(0.25);
/// The dock's own offset from the window, plus a gap.
const BAR_BOTTOM: Pixels = px(28.);
const BUTTON: f32 = 28.;
const GLYPH: f32 = 15.;

/// What the selection bar shows. Kept while the bar leaves the screen.
#[derive(Clone, Copy, PartialEq, Eq)]
struct SelectionBar {
    count: usize,
    queued: bool,
    can_play: bool,
    can_add: bool,
    can_remove: bool,
}

struct BarMotion {
    opacity: f32,
    rise: Rems,
}

/// Fade a bar in and out, holding its last content until it is gone.
fn presence<T: Clone + 'static>(
    id: &'static str,
    content: Option<T>,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Option<(T, BarMotion)> {
    let shown = spring(
        (id, "presence"),
        f32::from(content.is_some()),
        BAR_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0., 1.);
    let held = window.use_keyed_state((ElementId::from(id), "content"), cx, |_, _| None::<T>);
    let content = held.update(cx, |held, _| {
        if content.is_some() {
            *held = content;
        } else if shown <= 0.01 {
            *held = None;
        }
        held.clone()
    })?;
    Some((
        content,
        BarMotion {
            opacity: shown,
            rise: rems(0.75 * (1. - shown)),
        },
    ))
}

fn text_width(text: &str, window: &Window) -> Pixels {
    let mut font = ui_font();
    font.weight = FontWeight::MEDIUM;
    let run = TextRun {
        len: text.len(),
        font,
        ..Default::default()
    };
    window
        .text_system()
        .shape_line(
            SharedString::from(text.to_owned()),
            rems(0.875).to_pixels(window.rem_size()),
            &[run],
            None,
        )
        .width
        .ceil()
}

impl CortlandApp {
    pub(super) fn render_song_action_bar(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let theme = self.theme;
        let selection = self.selected_songs().map(|(scope, rows)| SelectionBar {
            count: rows.len(),
            queued: matches!(scope, SongScope::Queue(_)),
            can_play: self.can_queue_from_menu()
                && rows.iter().any(|row| self.supports_song_id(&row.id)),
            can_add: self.can_create_playlist()
                || self.available_playlist_destinations().next().is_some(),
            can_remove: self.can_remove_song_rows(&scope),
        });
        let notice = presence(
            "song-edit-notice",
            self.song_edits.notice.clone(),
            theme,
            window,
            cx,
        );
        let selection = presence("song-selection-bar", selection, theme, window, cx);
        let error_lift = spring(
            "song-bar-error-lift",
            f32::from(self.playback_error.is_some()),
            BAR_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        if notice.is_none() && selection.is_none() {
            return None;
        }
        let notice = notice.map(|(notice, motion)| self.edit_notice(notice, &motion, window, cx));
        let selection =
            selection.map(|(content, motion)| self.selection_bar(content, &motion, window, cx));
        Some(
            div()
                .absolute()
                .left_4()
                .right_4()
                .bottom(
                    DOCK_HEIGHT + BAR_BOTTOM + rems(3. * error_lift).to_pixels(window.rem_size()),
                )
                .flex()
                .flex_col()
                .items_center()
                .gap_2()
                .children(notice)
                .children(selection)
                .into_any_element(),
        )
    }

    fn bar(
        &self,
        id: &'static str,
        width: Pixels,
        motion: &BarMotion,
        window: &Window,
    ) -> LiquidGlass {
        let rem = window.rem_size();
        let (backdrop, backdrop_id) = self.active_backdrop();
        LiquidGlass::new(id, GlassKind::Pill, self.theme)
            .with_readable_body()
            .with_individual_icon_hover()
            .glass_size(width.into(), BAR_HEIGHT.to_pixels(rem).into())
            .backdrop(backdrop, backdrop_id)
            .max_w_full()
            .relative()
            .top(motion.rise)
            .opacity(motion.opacity)
            .px(BAR_PADDING)
            .flex()
            .items_center()
            .gap(BAR_GAP)
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(self.theme.text_primary)
    }

    fn edit_notice(
        &self,
        notice: EditNotice,
        motion: &BarMotion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let rem = window.rem_size();
        let action = notice.reversible.map(|direction| {
            let label = match direction {
                Direction::Undo => labels::UNDO.text(),
                Direction::Redo => labels::REDO.text(),
            };
            (direction, label)
        });
        let gap = BAR_GAP.to_pixels(rem);
        let mut width = BAR_PADDING.to_pixels(rem) * 2.
            + text_width(&notice.text, window)
            + gap * 2.
            + px(BUTTON);
        if let Some((_, label)) = action {
            width += text_width(label, window) + rems(1.).to_pixels(rem) + gap;
        }
        let shown = self.song_edits.notice.is_some();
        div().max_w_full().child(
            self.bar("song-edit-notice", width, motion, window)
                .child(
                    div()
                        .id("song-edit-notice-text")
                        .role(Role::Status)
                        .aria_label(notice.text.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(notice.text),
                )
                .children(action.map(|(direction, label)| {
                    Link::new("song-edit-reverse")
                        .accessibility_label(label)
                        .disabled(!shown)
                        .flex_none()
                        .px_2()
                        .text_color(theme.accent_text)
                        .child(label)
                        .on_activate(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.replay_song_edit(direction, cx);
                        }))
                }))
                .child(
                    self.bar_button(
                        "song-edit-dismiss",
                        CortlandIcon::Close,
                        labels::DISMISS.text(),
                        cx.listener(|app, _, _, cx| app.dismiss_edit_notice(cx)),
                    )
                    .disabled(!shown),
                ),
        )
    }

    fn selection_bar(
        &self,
        content: SelectionBar,
        motion: &BarMotion,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let rem = window.rem_size();
        let label = labels::dialogs::SELECTED.with(&content.count.to_string());
        let run = |action: MenuAction| {
            cx.listener(move |app: &mut Self, _: &ClickEvent, window, cx| {
                app.run_selection_action(action.clone(), window, cx);
            })
        };
        let mut buttons = Vec::new();
        if content.can_play {
            buttons.push(self.bar_button(
                "song-selection-play",
                CortlandIcon::Play,
                labels::PLAY_NOW.text(),
                run(MenuAction::Play),
            ));
            if !content.queued {
                buttons.push(self.bar_button(
                    "song-selection-next",
                    CortlandIcon::QueueList,
                    labels::PLAY_NEXT.text(),
                    run(MenuAction::Queue(QueuePlacement::Next)),
                ));
            }
        }
        if content.can_add {
            buttons.push(self.bar_button(
                "song-selection-playlist",
                CortlandIcon::AddToPlaylist,
                labels::ADD_PLAYLIST.text(),
                cx.listener(|app, event: &ClickEvent, window, cx| {
                    app.open_menu(MenuSubject::Selection, event.position(), window, cx);
                    app.set_playlist_menu_open(true, cx);
                }),
            ));
        }
        if content.can_remove {
            buttons.push(self.bar_button(
                "song-selection-remove",
                CortlandIcon::Trash,
                if content.queued {
                    labels::REMOVE_QUEUE.text()
                } else {
                    labels::REMOVE_PLAYLIST.text()
                },
                run(if content.queued {
                    MenuAction::RemoveFromQueue
                } else {
                    MenuAction::RemoveFromPlaylist
                }),
            ));
        }
        buttons.push(self.bar_button(
            "song-selection-more",
            CortlandIcon::Ellipsis,
            labels::MORE_ACTIONS.text(),
            cx.listener(|app, event: &ClickEvent, window, cx| {
                app.open_menu(MenuSubject::Selection, event.position(), window, cx);
            }),
        ));
        buttons.push(self.bar_button(
            "song-selection-clear",
            CortlandIcon::Close,
            labels::CLEAR_SELECTION.text(),
            cx.listener(|app, _, _, cx| {
                app.clear_song_selection();
                cx.notify();
            }),
        ));
        let shown = self.selected_songs().is_some();
        let spacer = rems(0.5).to_pixels(rem);
        let width = BAR_PADDING.to_pixels(rem) * 2.
            + text_width(&label, window)
            + spacer
            + (px(BUTTON) + BAR_GAP.to_pixels(rem)) * buttons.len() as f32;
        div().max_w_full().child(
            self.bar("song-selection-bar", width, motion, window)
                .child(
                    div()
                        .id("song-selection-count")
                        .role(Role::Status)
                        .aria_label(label.clone())
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(label),
                )
                .children(buttons.into_iter().map(|button| button.disabled(!shown))),
        )
    }

    fn bar_button(
        &self,
        id: &'static str,
        glyph: CortlandIcon,
        label: &'static str,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> SpringIconButton {
        let theme = self.theme;
        SpringIconButton::new(
            id,
            glyph,
            BUTTON,
            GLYPH,
            false,
            theme.text_primary,
            theme.accent_soft,
            theme.row_hover,
            on_click,
        )
        .tooltip(label, theme)
    }
}
