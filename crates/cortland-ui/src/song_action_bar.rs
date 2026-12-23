//! Floating controls above the dock: actions for the selected songs, and a
//! notice after each edit with a way to reverse it.
use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::{SpringButtonGlyph, SpringIconButton},
        item_menu::MenuSubject,
        liquid_glass::{GlassKind, LiquidGlass},
    },
    labels,
    theme::{DOCK_HEIGHT, RADIUS_FULL},
};
use song_edits::{Direction, EditNotice};

const ENTER_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(0.86);
const EXIT_SPRING: Spring = Spring::new(Duration::from_millis(130)).with_damping(1.);
const RESIZE_SPRING: Spring = Spring::new(Duration::from_millis(210)).with_damping(1.);
const BAR_HEIGHT: Rems = rems(2.5);
const BAR_GAP: Rems = rems(0.5);
const BAR_RISE: Rems = rems(0.5);
/// The dock's own offset from the window edge, plus a gap.
const BAR_OFFSET: Pixels = px(28.);
const LABEL_INSET: Rems = rems(1.);
const LABEL_GAP: Rems = rems(0.5);
const BUTTON: f32 = 28.;
const BUTTON_GAP: Pixels = px(2.);
const GLYPH: f32 = 15.;

/// Fade content in and out, holding the last of it until it is gone.
fn presence<T: Clone + 'static>(
    id: &'static str,
    content: Option<T>,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> Option<(T, f32)> {
    let motion = if content.is_some() {
        ENTER_SPRING
    } else {
        EXIT_SPRING
    };
    let shown = spring(
        (id, "presence"),
        f32::from(content.is_some()),
        motion.with_travel(!theme.reduce_motion),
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
    Some((content, shown))
}

/// Fades a label in each time its text changes. Returns its opacity.
fn label_reveal(
    id: &'static str,
    text: &str,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
) -> f32 {
    let label = window.use_keyed_state((ElementId::from(id), "label"), cx, |_, _| {
        (text.to_owned(), 0_u32)
    });
    let changes = label.update(cx, |(shown, changes), _| {
        if shown != text {
            text.clone_into(shown);
            *changes += 1;
        }
        *changes as f32
    });
    let progress = spring(
        (id, "label-reveal"),
        changes,
        RESIZE_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    );
    1. - (changes - progress).abs().min(1.)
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
        let selection = self
            .selected_songs()
            .filter(|_| !self.fullscreen_player.is_open())
            .map(|(_, rows)| rows.len());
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
            ENTER_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let rem = window.rem_size();
        let step = (BAR_HEIGHT + BAR_GAP).to_pixels(rem);
        // The notice rests on the selection bar and settles once that bar is gone.
        let stacked = spring(
            "song-edit-notice-lift",
            f32::from(selection.is_some()),
            RESIZE_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let notice = notice.map(|(notice, shown)| {
            let bar = self.edit_notice(notice, window, cx);
            self.bar_slot(bar, shown, step * stacked, rem)
        });
        let selection = selection.map(|(count, shown)| {
            let bar = self.selection_bar(count, window, cx);
            self.bar_slot(bar, shown, Pixels::ZERO, rem)
        });
        if notice.is_none() && selection.is_none() {
            return None;
        }
        let anchor = div().absolute().left_0().right_0();
        // The fullscreen player keeps its controls and lyrics where the dock would be.
        let anchor = if self.fullscreen_player.is_open() {
            anchor.top(BAR_OFFSET + BAR_HEIGHT.to_pixels(rem))
        } else {
            anchor.bottom(DOCK_HEIGHT + BAR_OFFSET + rems(3. * error_lift).to_pixels(rem))
        };
        Some(
            anchor
                .children(notice)
                .children(selection)
                .into_any_element(),
        )
    }

    /// Place a bar above the dock. Opacity goes here because the glass ignores its own.
    fn bar_slot(&self, bar: LiquidGlass, shown: f32, lift: Pixels, rem: Pixels) -> Div {
        let sink = if self.theme.reduce_motion {
            Pixels::ZERO
        } else {
            BAR_RISE.to_pixels(rem) * (1. - shown)
        };
        div()
            .absolute()
            .left_0()
            .right_0()
            .bottom(lift - sink)
            .flex()
            .justify_center()
            .opacity(shown)
            .child(bar)
    }

    /// A label, then buttons inset evenly from the end of the pill.
    fn bar(
        &self,
        id: &'static str,
        label: String,
        buttons: Vec<(SpringIconButton, f32)>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LiquidGlass {
        let theme = self.theme;
        let rem = window.rem_size();
        let height = BAR_HEIGHT.to_pixels(rem);
        let inset = LABEL_INSET.to_pixels(rem);
        let end = (height - px(BUTTON)) / 2.;
        let controls = buttons
            .iter()
            .fold(-BUTTON_GAP, |sum, (_, width)| sum + px(*width) + BUTTON_GAP);
        let chrome = inset + LABEL_GAP.to_pixels(rem) + controls + end;
        let limit = px(self.viewport_metrics(window).stage_w) - inset * 2.;
        let label_width = text_width(&label, window).min(limit - chrome);
        let reveal = label_reveal(id, &label, theme, window, cx);
        let (backdrop, backdrop_id) = self.active_backdrop();
        LiquidGlass::new(id, GlassKind::Pill, theme)
            .with_readable_body()
            .with_individual_icon_hover()
            .glass_size((chrome + label_width).into(), height.into())
            .animate_width(RESIZE_SPRING, limit)
            .backdrop(backdrop, backdrop_id)
            .overflow_hidden()
            .rounded(RADIUS_FULL)
            .pl(inset)
            .pr(end)
            .flex()
            .items_center()
            .justify_between()
            .text_sm()
            .font_weight(FontWeight::MEDIUM)
            .text_color(theme.text_primary)
            .child(
                div()
                    .id((ElementId::from(id), "status"))
                    .role(Role::Status)
                    .aria_label(label.clone())
                    .flex_none()
                    .w(label_width)
                    .truncate()
                    .opacity(reveal)
                    .child(label),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(BUTTON_GAP)
                    .children(buttons.into_iter().map(|(button, _)| button)),
            )
    }

    fn edit_notice(
        &self,
        notice: EditNotice,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LiquidGlass {
        let theme = self.theme;
        let shown = self.song_edits.notice.is_some();
        let mut buttons = Vec::new();
        if let Some(direction) = notice.reversible {
            let label = match direction {
                Direction::Undo => labels::UNDO.text(),
                Direction::Redo => labels::REDO.text(),
            };
            let width =
                f32::from(text_width(label, window) + rems(1.25).to_pixels(window.rem_size()));
            let button = SpringIconButton::new(
                "song-edit-reverse",
                SpringButtonGlyph::Custom(Box::new(move |_, _, _, _| {
                    div()
                        .whitespace_nowrap()
                        .text_color(theme.accent_text)
                        .child(label)
                })),
                BUTTON,
                GLYPH,
                false,
                theme.accent_text,
                theme.accent_soft,
                theme.row_hover,
                cx.listener(move |app, _, _, cx| app.replay_song_edit(direction, cx)),
            )
            .width(width)
            .accessibility_label(label)
            .disabled(!shown);
            buttons.push((button, width));
        }
        let dismiss = self
            .bar_button(
                "song-edit-dismiss",
                CortlandIcon::Close,
                labels::DISMISS.text(),
                cx.listener(|app, _, _, cx| app.dismiss_edit_notice(cx)),
            )
            .disabled(!shown);
        buttons.push((dismiss, BUTTON));
        self.bar("song-edit-notice", notice.text, buttons, window, cx)
    }

    /// The count, the menu a right-click opens, and a way out.
    fn selection_bar(
        &self,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> LiquidGlass {
        let label = labels::dialogs::SELECTED.with(&count.to_string());
        let shown = self.selected_songs().is_some();
        let buttons = [
            self.bar_button(
                "song-selection-actions",
                CortlandIcon::Ellipsis,
                labels::MORE_ACTIONS.text(),
                cx.listener(|app, event: &ClickEvent, window, cx| {
                    app.open_menu(MenuSubject::Selection, event.position(), window, cx);
                }),
            ),
            self.bar_button(
                "song-selection-clear",
                CortlandIcon::Close,
                labels::CLEAR_SELECTION.text(),
                cx.listener(|app, _, _, cx| {
                    app.clear_song_selection();
                    cx.notify();
                }),
            ),
        ]
        .map(|button| (button.disabled(!shown), BUTTON))
        .into();
        self.bar("song-selection-bar", label, buttons, window, cx)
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
