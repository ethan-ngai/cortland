#[path = "settings/sections.rs"]
mod sections;
#[path = "settings/sidebar_editor.rs"]
mod sidebar_editor;

use super::*;
use crate::{
    assets::CortlandIcon,
    components::{
        glass::{SpringIconButton, icon, sheet_progress},
        scroll_edge_blur::{ScrollEdgeSurface, scroll_handle, vertical_scroll_viewport},
        settings_controls::{
            SettingsActionButton, SettingsKeycap, SettingsNavItem, flat_opaque_fill,
        },
    },
    theme::{COMPACT_SCROLL_EDGE_LENGTHS, display_font},
};
use cortland_core::{CoreError, SettingsSection, Shortcut};
use gpui_kit::base::Input;
use sections::{render_search_content, render_section_content};

const PAGE_SPRING: Spring = Spring::new(Duration::from_millis(245)).with_damping(0.93);
const NAV_SPRING: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);
const PRESS_SPRING: Spring = Spring::new(Duration::from_millis(180)).with_damping(0.62);

pub(super) type SaveSettings = Box<dyn Fn(AppSettings) -> CoreResult<()> + Send>;
pub(super) type SettingsWriter = Arc<Mutex<SaveSettings>>;

pub(super) struct SettingsState {
    pub(super) value: AppSettings,
    pub(super) active_section: SettingsSection,
    pub(super) search_query: SharedString,
    pub(super) search_input: Option<Entity<InputState>>,
    pub(super) demo: bool,
    pub(super) open: bool,
    pub(super) pending: bool,
    pub(super) error: Option<String>,
    pub(super) status_notice: Option<String>,
    pub(super) focus: FocusHandle,
    pub(super) previous_focus: Option<FocusHandle>,
    recording: Option<(Shortcut, Option<String>)>,
    committed: AppSettings,
    save: Option<SettingsWriter>,
    pending_playback: Option<AppSettings>,
    notice_timer: Option<Task<()>>,
    devices: Vec<String>,
    device_scan: Option<Task<()>>,
    discord_available: bool,
    listenbrainz_available: bool,
}

pub(super) fn shortcut_key(stroke: &Keystroke) -> Option<String> {
    let mods = stroke.modifiers;
    if mods.platform || mods.control || mods.alt || mods.function {
        return None;
    }
    let key = stroke.key.as_str();
    if !matches!(key, "space" | "left" | "right" | "up" | "down") && key.chars().count() != 1 {
        return None;
    }
    // Keyboard layouts may report Shift+= as either "+" or "=".
    if key == "+" || (mods.shift && key == "=") {
        return Some("=".into());
    }
    Some(if mods.shift {
        format!("shift-{key}")
    } else {
        key.to_owned()
    })
}

impl CortlandApp {
    pub(super) fn record_shortcut(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let Some((action, _)) = self.preferences.recording else {
            return false;
        };
        cx.stop_propagation();
        if event.is_held {
            return true;
        }
        self.preferences.recording = None;
        if event.keystroke.key != "escape" {
            let mut next = self.app_settings().clone();
            let error = match shortcut_key(&event.keystroke) {
                None => Some(crate::labels::preferences::RESERVED.text().to_owned()),
                Some(key) => match next.keybindings.bind(action, &key) {
                    Ok(()) => {
                        self.update_app_settings(next, cx);
                        None
                    }
                    Err(other) => Some(
                        crate::labels::preferences::CONFLICT.with(sections::shortcut_title(other)),
                    ),
                },
            };
            if error.is_some() {
                self.preferences.recording = Some((action, error));
            }
        }
        cx.notify();
        true
    }
}

impl SettingsState {
    pub(super) fn new(
        settings: AppSettings,
        demo: bool,
        save: Option<SettingsWriter>,
        cx: &mut App,
    ) -> Self {
        Self {
            recording: None,
            committed: settings.clone(),
            value: settings,
            active_section: SettingsSection::General,
            search_query: SharedString::default(),
            search_input: None,
            demo,
            open: false,
            pending: false,
            error: None,
            status_notice: None,
            focus: cx.focus_handle(),
            previous_focus: None,
            save,
            pending_playback: None,
            notice_timer: None,
            devices: Vec::new(),
            device_scan: None,
            discord_available: false,
            listenbrainz_available: false,
        }
    }
}

pub(super) fn section_title(section: SettingsSection) -> &'static str {
    match section {
        SettingsSection::General => crate::labels::GENERAL.text(),
        SettingsSection::Appearance => crate::labels::APPEARANCE.text(),
        SettingsSection::Lyrics => crate::labels::LYRICS_QUEUE.text(),
        SettingsSection::Keybindings => crate::labels::BINDINGS.text(),
        SettingsSection::Audio => crate::labels::QUALITY.text(),
        SettingsSection::Playback => crate::labels::PLAYBACK.text(),
        SettingsSection::Output => crate::labels::OUTPUT.text(),
        SettingsSection::Library => crate::labels::LIBRARY.text(),
        SettingsSection::Integrations => crate::labels::INTEGRATIONS.text(),
        SettingsSection::Storage => crate::labels::STORAGE.text(),
    }
}

type SettingsNavEntry = (SettingsSection, CortlandIcon);

const NAV_GROUPS: &[(Option<crate::labels::Label>, &[SettingsNavEntry])] = &[
    (
        None,
        &[
            (SettingsSection::General, CortlandIcon::SlidersHorizontal),
            (SettingsSection::Appearance, CortlandIcon::Palette),
            (SettingsSection::Lyrics, CortlandIcon::LyricsOutline),
            (SettingsSection::Keybindings, CortlandIcon::Keyboard),
        ],
    ),
    (
        Some(crate::labels::AUDIO),
        &[
            (SettingsSection::Audio, CortlandIcon::AudioLines),
            (SettingsSection::Playback, CortlandIcon::Play),
            (SettingsSection::Output, CortlandIcon::Speaker),
        ],
    ),
    (
        Some(crate::labels::CONNECTIONS),
        &[
            (SettingsSection::Library, CortlandIcon::Library),
            (SettingsSection::Integrations, CortlandIcon::Plug),
        ],
    ),
    (
        Some(crate::labels::SYSTEM),
        &[(SettingsSection::Storage, CortlandIcon::HardDrive)],
    ),
];

impl CortlandApp {
    pub fn configure_integrations(&mut self, discord: bool, listenbrainz: bool) {
        self.preferences.discord_available = discord;
        self.preferences.listenbrainz_available = listenbrainz;
    }

    pub fn integration_settings(&self) -> &cortland_core::IntegrationsSettings {
        &self.app_settings().integrations
    }

    pub fn general_settings(&self) -> &cortland_core::GeneralSettings {
        &self.app_settings().general
    }

    pub fn private_session(&self) -> bool {
        self.app_settings().integrations.private_session
    }

    pub(crate) fn app_settings(&self) -> &AppSettings {
        &self.preferences.value
    }

    pub(crate) fn is_demo_mode(&self) -> bool {
        self.preferences.demo
    }

    pub(crate) fn is_live_connected(&self) -> bool {
        self.live_player.is_some()
    }

    pub(crate) fn settings_open(&self) -> bool {
        self.preferences.open
    }

    pub(crate) fn open_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_item_menu(window, cx);
        let state = &mut self.preferences;
        if state.open {
            return;
        }
        if let Some(query) = self
            .live_player
            .as_ref()
            .and_then(|player| player.device_query)
        {
            let scan = cx.background_spawn(async move { query() });
            state.device_scan = Some(cx.spawn(async move |this, cx| {
                let names = scan.await;
                let _ = this.update(cx, |app, cx| {
                    app.preferences.devices = names;
                    cx.notify();
                });
            }));
        }
        state.previous_focus = window.focused(cx);
        state.open = true;
        state.focus.focus(window, cx);
        cx.notify();
    }

    pub(super) fn close_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let state = &mut self.preferences;
        if state.open {
            state.recording = None;
            state.open = false;
            state
                .previous_focus
                .take()
                .unwrap_or_else(|| self.focus_handle.clone())
                .focus(window, cx);
            cx.notify();
        }
    }

    fn ensure_settings_search_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(input) = &self.preferences.search_input {
            return input.clone();
        }
        let theme = self.theme;
        let input = cx.new(|cx| {
            let mut input = InputState::new(window, cx).placeholder(crate::labels::SEARCH.text());
            input.set_editor_style(theme.search_input_style());
            input.set_accessibility(
                InputAccessibility::new(Some(Role::SearchInput))
                    .with_label(Some(crate::labels::SEARCH_SETTINGS.text().into())),
            );
            input
        });
        let input_focus = input.read(cx).focus_handle(cx);
        cx.on_focus_in(&input_focus, window, |_, _, cx| cx.notify())
            .detach();
        cx.on_blur(&input_focus, window, |_, _, cx| cx.notify())
            .detach();
        cx.subscribe_in(&input, window, |this, input, event: &InputEvent, _, cx| {
            if matches!(event, InputEvent::Change) {
                this.preferences.search_query = input.read(cx).value();
                cx.notify();
            }
        })
        .detach();
        self.preferences.search_input = Some(input.clone());
        input
    }

    pub(crate) fn focus_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = self.ensure_settings_search_input(window, cx);
        input.read(cx).focus_handle(cx).focus(window, cx);
        cx.notify();
    }

    fn clear_settings_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.preferences.search_query = SharedString::default();
        if let Some(input) = self.preferences.search_input.clone() {
            input.update(cx, |input, cx| input.replace_all("", window, cx));
        }
        cx.notify();
    }

    pub(super) fn select_settings_section(
        &mut self,
        section: SettingsSection,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.preferences.recording = None;
        self.preferences.active_section = section;
        if !self.preferences.search_query.is_empty() {
            self.clear_settings_search(window, cx);
        } else {
            cx.notify();
        }
    }

    pub(crate) fn update_app_settings(&mut self, next: AppSettings, cx: &mut Context<Self>) {
        if self.preferences.value == next && self.preferences.error.is_none() {
            return;
        }
        self.preferences.error = None;
        let previous = std::mem::replace(&mut self.preferences.value, next);
        self.apply_app_settings(&previous, cx);
        self.persist_settings(cx);
    }

    fn persist_settings(&mut self, cx: &mut Context<Self>) {
        let state = &mut self.preferences;
        if state.pending {
            return;
        }
        let Some(save) = state.save.clone() else {
            return;
        };
        let next = state.value.clone();
        let previous = state.committed.clone();

        // Keep whole-file writes ordered across the audio and background workers.
        state.pending = true;
        if (next.playback != previous.playback || next.output != previous.output)
            && self.supports_playback_settings()
        {
            self.preferences.pending_playback = Some(next.clone());
            if !self.send_settings(previous, next) {
                self.settings_player_disconnected(cx);
            }
        } else {
            let settings = next.clone();
            let task =
                cx.background_spawn(async move { save.lock().expect("settings writer")(settings) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |app, cx| app.finish_settings(next, result, cx));
            })
            .detach();
        }
    }

    pub(super) fn settings_player_disconnected(&mut self, cx: &mut Context<Self>) {
        if let Some(next) = self.preferences.pending_playback.clone() {
            self.finish_settings(
                next,
                Err(CoreError::Unavailable("Apple Music playback")),
                cx,
            );
        }
    }

    pub(super) fn finish_settings(
        &mut self,
        next: AppSettings,
        result: CoreResult<()>,
        cx: &mut Context<Self>,
    ) {
        let state = &mut self.preferences;
        let was_playback = state.pending_playback.take().is_some();
        let has_newer_edit = state.value != next;
        state.pending = false;
        match result {
            Ok(()) => state.committed = next,
            Err(error) => {
                state.error = Some(error.to_string());
                if was_playback && state.value.playback == next.playback {
                    state.value.playback = state.committed.playback;
                }
                if was_playback && state.value.output == next.output {
                    state.value.output = state.committed.output.clone();
                }
            }
        }

        // Retry only for a newer edit or for unrelated settings from a failed playback change.
        if has_newer_edit || (was_playback && state.value != state.committed) {
            self.persist_settings(cx);
        }
        cx.notify();
    }

    pub(crate) fn reset_settings_section(
        &mut self,
        section: SettingsSection,
        cx: &mut Context<Self>,
    ) {
        let mut next = self.app_settings().clone();
        self.preferences.recording = None;
        next.reset_section(section);
        self.update_app_settings(next, cx);
    }

    pub(crate) fn reset_all_settings(&mut self, cx: &mut Context<Self>) {
        self.update_app_settings(AppSettings::default(), cx);
    }

    pub(crate) fn clear_artwork_cache(&mut self, cx: &mut Context<Self>) {
        let count = self.cover_cache.len() + self.artist_portrait_cache.len();
        self.cover_cache.clear();
        self.artist_portrait_cache.clear();
        self.preferences.status_notice = Some(crate::labels::ART_CLEARED.with(&count.to_string()));
        self.preferences.notice_timer = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(3)).await;
            let _ = this.update(cx, |app, cx| {
                app.preferences.status_notice = None;
                cx.notify();
            });
        }));
        cx.notify();
    }

    pub(super) fn render_settings(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<Div>> {
        let theme = self.theme;
        let open = self.preferences.open;
        let progress = sheet_progress("playback-settings", open, theme, window, cx);
        if progress < 0.01 && !open {
            return None;
        }

        let search_input = self.ensure_settings_search_input(window, cx);
        let search_focused = search_input.read(cx).focus_handle(cx).is_focused(window);
        let search_query = self.preferences.search_query.clone();
        let trimmed_query = search_query.trim().to_owned();
        let is_searching = !trimmed_query.is_empty();
        let active_section = self.preferences.active_section;

        let rem = window.rem_size();
        let viewport = window.viewport_size();
        let sheet_w = (viewport.width - rems(3.).to_pixels(rem))
            .min(rems(58.).to_pixels(rem))
            .max(rems(36.).to_pixels(rem));
        let sheet_h = (viewport.height - rems(3.).to_pixels(rem))
            .min(rems(44.).to_pixels(rem))
            .max(rems(24.).to_pixels(rem));

        let error_text = self.preferences.error.clone();
        let notice_text = self.preferences.status_notice.clone();
        let error_progress =
            sheet_progress("settings-error", error_text.is_some(), theme, window, cx);
        let notice_progress =
            sheet_progress("settings-notice", notice_text.is_some(), theme, window, cx);

        let search_focus_t = spring(
            "settings-search-focus",
            if search_focused { 1.0_f32 } else { 0.0 },
            NAV_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let nav_scroll = scroll_handle("settings-nav-scroll-handle", window, cx);
        let content_scroll = scroll_handle("settings-content-scroll-handle", window, cx);
        // Search is one page. Refining the query should never restart its entrance.
        let page = (!is_searching).then_some(active_section);
        let transition = window.use_keyed_state("settings-page", cx, |_, _| (page, 0_u64));
        let revision = transition.update(cx, |(previous, revision), _| {
            if *previous != page {
                *previous = page;
                *revision += 1;
                content_scroll.set_offset(Point::default());
            }
            *revision as f32
        });
        let position = spring(
            "settings-page-position",
            revision,
            PAGE_SPRING.with_travel(!theme.reduce_motion && !cx.reduce_motion()),
            window,
            cx,
        );
        let page_remaining = (revision - position).clamp(0., 1.);
        let left_rail = self.render_settings_nav_rail(
            &search_input,
            search_focus_t,
            !search_query.is_empty(),
            active_section,
            is_searching,
            &nav_scroll,
            cx,
        );

        let right_pane = self.render_settings_content_pane(
            active_section,
            &trimmed_query,
            error_text,
            error_progress,
            notice_text,
            notice_progress,
            &content_scroll,
            page_remaining,
            cx,
        );

        let focus_handle = self.preferences.focus.clone();

        Some(
            div()
                .id("playback-settings-scrim")
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .p(rems(1.5))
                .bg(theme.sheet_scrim.alpha(theme.sheet_scrim.a * progress))
                .when(open, |scrim| {
                    scrim.occlude().on_click(
                        cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
                    )
                })
                .child(
                    div()
                        .id("playback-settings-sheet")
                        .max_w_full()
                        .rounded(rems(1.25))
                        .bg(flat_opaque_fill(theme.settings_surface))
                        .border_1()
                        .border_color(theme.glass_dock_border)
                        .shadow(vec![
                            BoxShadow::new(Pixels::ZERO, px(24.), theme.dock_shadow_color)
                                .blur_radius(px(58.)),
                        ])
                        .track_focus(&focus_handle)
                        .tab_group()
                        .w(sheet_w)
                        .h(sheet_h)
                        .overflow_hidden()
                        .relative()
                        .top(if theme.reduce_motion {
                            Pixels::ZERO
                        } else {
                            rems((1.0 - progress) * 0.5).to_pixels(rem)
                        })
                        .when(progress < 0.999, |sheet| sheet.opacity(progress))
                        .flex()
                        .flex_row()
                        .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if event.keystroke.key.as_str() == "/"
                                && !event.keystroke.modifiers.modified()
                            {
                                let already_focused =
                                    this.preferences.search_input.as_ref().is_some_and(|input| {
                                        input.read(cx).focus_handle(cx).is_focused(window)
                                    });
                                if !already_focused {
                                    cx.stop_propagation();
                                    this.focus_settings_search(window, cx);
                                }
                            }
                        }))
                        .when(open, |sheet| {
                            sheet.on_click(|_, _, cx| cx.stop_propagation())
                        })
                        .child(left_rail)
                        .child(right_pane),
                ),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_nav_rail(
        &self,
        search_input: &Entity<InputState>,
        search_focus_t: f32,
        has_query: bool,
        active_section: SettingsSection,
        is_searching: bool,
        scroll: &ScrollHandle,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let search_border = lerp_color(
            theme.settings_card_border,
            theme.glass_dock_border,
            search_focus_t,
        );

        let search_box = div()
            .id("settings-search-box")
            .w_full()
            .h(rems(2.0))
            .px(rems(0.5625))
            .rounded(rems(0.5625))
            .bg(theme.settings_control_bg)
            .border_1()
            .border_color(search_border)
            .flex()
            .items_center()
            .gap(rems(0.4375))
            .cursor_text()
            .on_click(cx.listener(|this, _, window, cx| {
                cx.stop_propagation();
                this.focus_settings_search(window, cx);
            }))
            .child(icon(
                CortlandIcon::Search,
                px(13.5),
                lerp_color(theme.text_muted, theme.text_primary, search_focus_t),
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .text_size(rems(0.8125))
                    .child(Input::new(search_input)),
            )
            .child(if has_query {
                SpringIconButton::new(
                    "settings-clear-search",
                    CortlandIcon::Close,
                    18.,
                    10.,
                    false,
                    theme.text_muted,
                    theme.row_active,
                    theme.row_hover,
                    cx.listener(|this, _, window, cx| {
                        cx.stop_propagation();
                        this.clear_settings_search(window, cx);
                    }),
                )
                .accessibility_label(crate::labels::CLEAR_SETTINGS.text())
                .into_any_element()
            } else {
                SettingsKeycap::new("/", theme).into_any_element()
            });

        let mut nav_list = div()
            .id("settings-nav-scroll")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .px(rems(0.625))
            .pb(rems(0.625))
            .flex()
            .flex_col()
            .gap(rems(0.125));

        for (group_idx, (group_label, items)) in NAV_GROUPS.iter().enumerate() {
            if let Some(label) = group_label {
                nav_list = nav_list.child(
                    div()
                        .pt(if group_idx == 0 {
                            rems(0.25)
                        } else {
                            rems(0.875)
                        })
                        .pb(rems(0.25))
                        .px(rems(0.625))
                        .font(ui_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(rems(0.6875))
                        .line_height(rems(0.9375))
                        .text_color(theme.text_muted)
                        .child(label.text()),
                );
            }
            for &(section, glyph) in *items {
                let is_active = !is_searching && active_section == section;
                nav_list = nav_list.child(SettingsNavItem::new(
                    SharedString::from(format!("settings-nav-{section:?}")),
                    glyph,
                    section_title(section),
                    is_active,
                    theme,
                    cx.listener(move |this, _, window, cx| {
                        this.select_settings_section(section, window, cx);
                    }),
                ));
            }
        }

        let (account_name, account_status) = if self.is_live_connected() {
            ("Apple Music", crate::labels::CONNECTED.text())
        } else if self.is_demo_mode() {
            (crate::labels::DEMO.text(), crate::labels::DEMO_MODE.text())
        } else {
            (
                crate::labels::LOCAL.text(),
                crate::labels::LOCAL_CATALOG.text(),
            )
        };

        let account_footer = div()
            .flex_none()
            .border_t_1()
            .border_color(theme.row_divider)
            .p(rems(0.625))
            .child(SettingsAccountFooter {
                title: self
                    .account_name()
                    .unwrap_or(account_name)
                    .to_owned()
                    .into(),
                subtitle: account_status.into(),
                active: !is_searching && active_section == SettingsSection::Storage,
                avatar: self.account_avatar(),
                theme,
                on_click: Box::new(cx.listener(|this, _, window, cx| {
                    this.select_settings_section(SettingsSection::Storage, window, cx);
                })),
            });

        div()
            .w(rems(13.75))
            .flex_none()
            .h_full()
            .bg(flat_opaque_fill(theme.settings_nav_bg))
            .border_r_1()
            .border_color(theme.settings_card_border)
            .flex()
            .flex_col()
            .child(div().flex_none().p(rems(0.75)).child(search_box))
            .child(
                vertical_scroll_viewport(
                    nav_list,
                    scroll,
                    ScrollEdgeSurface::Solid(theme.settings_nav_bg),
                    COMPACT_SCROLL_EDGE_LENGTHS,
                )
                .flex_1(),
            )
            .child(account_footer)
    }

    #[allow(clippy::too_many_arguments)]
    fn render_settings_content_pane(
        &self,
        active_section: SettingsSection,
        trimmed_query: &str,
        error_text: Option<String>,
        error_progress: f32,
        notice_text: Option<String>,
        notice_progress: f32,
        scroll: &ScrollHandle,
        page_remaining: f32,
        cx: &mut Context<Self>,
    ) -> Div {
        let theme = self.theme;
        let is_searching = !trimmed_query.is_empty();
        let active_label = if is_searching {
            crate::labels::SEARCH_RESULTS.text()
        } else {
            section_title(active_section)
        };

        let header = div()
            .h(rems(3.25))
            .flex_none()
            .px(rems(1.5))
            .border_b_1()
            .border_color(theme.row_divider)
            .flex()
            .items_center()
            .justify_between()
            .gap(rems(1.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(rems(0.4375))
                    .min_w_0()
                    .child(
                        div()
                            .font(display_font())
                            .text_size(rems(0.9375))
                            .text_color(theme.text_muted)
                            .child(crate::labels::SETTINGS.text()),
                    )
                    .child(
                        div()
                            .font(ui_font())
                            .text_size(rems(0.875))
                            .text_color(theme.text_muted)
                            .child("/"),
                    )
                    .child(
                        div()
                            .font(display_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(rems(0.9375))
                            .text_color(theme.text_primary)
                            .truncate()
                            .child(active_label),
                    ),
            )
            .child(
                div()
                    .flex_none()
                    .flex()
                    .items_center()
                    .gap(rems(0.25))
                    .when(
                        !is_searching && active_section != SettingsSection::Storage,
                        |actions| {
                            actions.child(
                                SpringIconButton::new(
                                    "settings-restore-defaults",
                                    CortlandIcon::RotateCcw,
                                    28.,
                                    14.,
                                    false,
                                    theme.text_secondary,
                                    theme.row_active,
                                    theme.settings_control_hover,
                                    cx.listener(move |this, _, _, cx| {
                                        this.reset_settings_section(active_section, cx);
                                    }),
                                )
                                .tooltip(crate::labels::RESTORE_DEFAULTS.text(), theme),
                            )
                        },
                    )
                    .child(
                        SpringIconButton::new(
                            "close-playback-settings",
                            CortlandIcon::Close,
                            28.,
                            14.,
                            false,
                            theme.text_secondary,
                            theme.row_active,
                            theme.settings_control_hover,
                            cx.listener(|this, _, window, cx| this.close_settings(window, cx)),
                        )
                        .tooltip(crate::labels::CLOSE.text(), theme),
                    ),
            );

        let body_groups = if is_searching {
            render_search_content(self, trimmed_query, cx)
        } else {
            render_section_content(self, active_section, cx)
        };

        let mut inner = div()
            .relative()
            .top(rems(0.5 * page_remaining))
            .opacity(1. - 0.85 * page_remaining)
            .w_full()
            .max_w(rems(42.))
            .mx_auto()
            .flex()
            .flex_col()
            .gap(rems(1.5));

        if is_searching && body_groups.is_empty() {
            inner = inner.child(
                div()
                    .w_full()
                    .py(rems(3.5))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(rems(0.75))
                    .child(icon(CortlandIcon::Search, px(22.), theme.text_muted))
                    .child(
                        div()
                            .font(ui_font())
                            .text_size(rems(0.875))
                            .text_color(theme.text_secondary)
                            .child(crate::labels::SETTINGS_EMPTY.with(trimmed_query)),
                    )
                    .child(SettingsActionButton::new(
                        "settings-empty-clear",
                        crate::labels::CLEAR_SEARCH.text(),
                        theme,
                        cx.listener(|this, _, window, cx| this.clear_settings_search(window, cx)),
                    )),
            );
        } else {
            inner = inner.children(body_groups);
        }

        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .child(header)
            .when_some(error_text, |pane, error| {
                pane.child(
                    div()
                        .flex_none()
                        .px(rems(1.5))
                        .py(rems(0.5625))
                        .bg(theme.accent_soft)
                        .border_b_1()
                        .border_color(theme.accent.alpha(0.28))
                        .opacity(error_progress)
                        .font(ui_font())
                        .text_size(rems(0.78125))
                        .text_color(theme.accent_text)
                        .child(error),
                )
            })
            .when_some(notice_text, |pane, notice| {
                pane.child(
                    div()
                        .flex_none()
                        .px(rems(1.5))
                        .py(rems(0.5625))
                        .bg(theme.settings_card_bg)
                        .border_b_1()
                        .border_color(theme.row_divider)
                        .opacity(notice_progress)
                        .font(ui_font())
                        .text_size(rems(0.78125))
                        .text_color(theme.text_secondary)
                        .child(notice),
                )
            })
            .child(
                vertical_scroll_viewport(
                    div()
                        .id("settings-content-scroll")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .px(rems(2.))
                        .py(rems(1.5))
                        .child(inner),
                    scroll,
                    ScrollEdgeSurface::Solid(theme.settings_surface),
                    COMPACT_SCROLL_EDGE_LENGTHS,
                )
                .flex_1(),
            )
    }
}

fn lerp_color(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let a = from.to_rgb();
    let b = to.to_rgb();
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

#[derive(Default, Clone, Copy)]
struct FooterState {
    hovered: bool,
    pressed: bool,
}

type FooterClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

#[derive(IntoElement)]
struct SettingsAccountFooter {
    title: SharedString,
    subtitle: SharedString,
    active: bool,
    avatar: Option<crate::artwork::ArtworkWithBleed>,
    theme: CortlandTheme,
    on_click: FooterClick,
}

impl RenderOnce for SettingsAccountFooter {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let state =
            window.use_keyed_state("settings-account-footer", cx, |_, _| FooterState::default());
        let snap = *state.read(cx);
        let reduced = self.theme.reduce_motion || cx.reduce_motion();

        let active_t = spring(
            "saf-active",
            if self.active { 1.0_f32 } else { 0.0 },
            NAV_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let hover_t = spring(
            "saf-hover",
            if snap.hovered { 1.0_f32 } else { 0.0 },
            NAV_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);
        let press_t = spring(
            "saf-press",
            if snap.pressed { 1.0_f32 } else { 0.0 },
            PRESS_SPRING.with_travel(!reduced),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let inactive_bg = lerp_color(hsla(0., 0., 0., 0.), self.theme.sidebar_item_hover, hover_t);
        let bg = lerp_color(inactive_bg, self.theme.sidebar_item_active, active_t);

        let hover_state = state.clone();
        let down_state = state.clone();
        let up_state = state.clone();
        let up_out_state = state;

        div()
            .id("settings-account-footer-btn")
            .w_full()
            .px(rems(0.5))
            .py(rems(0.4375))
            .rounded(rems(0.5625))
            .bg(bg)
            .flex()
            .items_center()
            .gap(rems(0.5625))
            .cursor_pointer()
            .focusable()
            .tab_stop(true)
            .focus_visible(|s| s.opacity(0.76))
            .opacity(1.0 - press_t * 0.12)
            .role(Role::Button)
            .on_hover(move |entered, _, cx| {
                let entered = *entered;
                hover_state.update(cx, |s, cx| {
                    if s.hovered != entered {
                        s.hovered = entered;
                        cx.notify();
                    }
                });
            })
            .on_mouse_down(MouseButton::Left, move |_, _, cx| {
                down_state.update(cx, |s, cx| {
                    s.pressed = true;
                    cx.notify();
                });
            })
            .on_mouse_up(MouseButton::Left, move |_, _, cx| {
                up_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
                up_out_state.update(cx, |s, cx| {
                    if s.pressed {
                        s.pressed = false;
                        cx.notify();
                    }
                });
            })
            .on_click(self.on_click)
            .child(crate::components::sidebar::account_avatar(
                "settings-avatar",
                self.avatar,
                rems(1.75).to_pixels(window.rem_size()),
                self.theme,
                window,
                cx,
            ))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .font(ui_font())
                            .font_weight(FontWeight::MEDIUM)
                            .text_size(rems(0.78125))
                            .line_height(rems(1.0))
                            .text_color(self.theme.text_primary)
                            .truncate()
                            .child(self.title),
                    )
                    .child(
                        div()
                            .font(ui_font())
                            .text_size(rems(0.6875))
                            .line_height(rems(0.9375))
                            .text_color(self.theme.text_muted)
                            .truncate()
                            .child(self.subtitle),
                    ),
            )
    }
}

#[cfg(test)]
mod shortcut_tests {
    use super::{Keystroke, shortcut_key};
    #[test]
    fn recorder_and_playback_use_the_same_key_names() {
        for (raw, expected) in [
            ("shift-p", Some("shift-p")),
            ("shift-=", Some("=")),
            ("left", Some("left")),
            ("space", Some("space")),
            ("escape", None),
            ("ctrl-f", None),
            ("tab", None),
        ] {
            let stroke = Keystroke::parse(raw).unwrap();
            assert_eq!(shortcut_key(&stroke).as_deref(), expected);
        }
    }
}
