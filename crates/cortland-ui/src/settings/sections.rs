use super::section_title;
use crate::labels::preferences as prefs;
use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::{icon, icon_wh},
        settings_controls::{
            SelectOption, SettingsActionButton, SettingsKeycap, SettingsSegmented, SettingsSelect,
            SettingsToggle, ShortcutButton, settings_card, settings_row, settings_row_rich,
            settings_section_header,
        },
    },
    metadata::search_key,
    theme::{CortlandTheme, tabular_sans_font, ui_font},
};
use cortland_core::{
    AccentMode, AppSettings, AtmosMode, AtmosRenderer, CompanionDefaultTab, FavoriteIconStyle,
    LibrarySortOrder, LyricAlignment, LyricHighlightMode, LyricTextSize, NotificationMode,
    SearchScope, SettingsSection, Shortcut, SidebarDefaultState, SidebarItem, StartupBehavior,
    StereoQuality, ThemePreference, TrackClickBehavior,
};
use gpui_kit::*;

pub(super) const ALL_SECTIONS: [SettingsSection; 10] = [
    SettingsSection::General,
    SettingsSection::Appearance,
    SettingsSection::Lyrics,
    SettingsSection::Keybindings,
    SettingsSection::Audio,
    SettingsSection::Playback,
    SettingsSection::Output,
    SettingsSection::Library,
    SettingsSection::Integrations,
    SettingsSection::Storage,
];

struct SettingRowSpec {
    search_text: String,
    element: AnyElement,
}

struct SettingGroupSpec {
    heading: SharedString,
    rows: Vec<SettingRowSpec>,
}

impl SettingRowSpec {
    fn new(
        title: &'static str,
        description: impl Into<SharedString>,
        keywords: impl std::fmt::Display,
        control: impl IntoElement,
        theme: CortlandTheme,
    ) -> Self {
        let description: SharedString = description.into();
        Self {
            search_text: format!("{title} {description} {keywords}"),
            element: settings_row(title, description, control, theme).into_any_element(),
        }
    }

    fn unavailable(
        title: &'static str,
        reason: &'static str,
        keywords: &'static str,
        theme: CortlandTheme,
    ) -> Self {
        Self::new(
            title,
            reason,
            keywords,
            div()
                .flex_none()
                .text_sm()
                .text_color(theme.text_secondary)
                .child(crate::labels::UNAVAILABLE.text()),
            theme,
        )
    }

    fn new_rich(
        title: impl IntoElement,
        description: impl IntoElement,
        search_text: String,
        control: impl IntoElement,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            search_text,
            element: settings_row_rich(title, description, control, theme).into_any_element(),
        }
    }

    /// Search and display dependent controls together with their parent.
    fn with_children(
        mut self,
        children: impl IntoIterator<Item = Self>,
        theme: CortlandTheme,
    ) -> Self {
        let rows = children
            .into_iter()
            .map(|row| {
                self.search_text.push(' ');
                self.search_text.push_str(&row.search_text);
                row.element
            })
            .collect::<Vec<_>>();
        if !rows.is_empty() {
            self.element = div()
                .w_full()
                .flex()
                .flex_col()
                .child(self.element)
                .child(
                    div()
                        .ml_3()
                        .pl_4()
                        .border_l_1()
                        .border_color(theme.row_divider)
                        .child(settings_card(theme, rows)),
                )
                .into_any_element();
        }
        self
    }

    fn matches(&self, section_name: &str, group_heading: &str, terms: &[&str]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let haystack = search_key(&format!(
            "{section_name} {group_heading} {}",
            self.search_text
        ));
        terms.iter().all(|term| haystack.contains(*term))
    }
}

pub(super) fn render_section_content(
    app: &CortlandApp,
    section: SettingsSection,
    cx: &mut Context<CortlandApp>,
) -> Vec<AnyElement> {
    let theme = app.theme();
    build_section_groups(app, section, cx)
        .into_iter()
        .map(|group| render_group(group.heading, group.rows, theme))
        .collect()
}

pub(super) fn render_search_content(
    app: &CortlandApp,
    query: &str,
    cx: &mut Context<CortlandApp>,
) -> Vec<AnyElement> {
    let theme = app.theme();
    let normalized = search_key(query);
    let terms: Vec<_> = normalized.split_whitespace().collect();

    let mut groups = Vec::new();
    for section in ALL_SECTIONS {
        let section_name = section_title(section);
        for group in build_section_groups(app, section, cx) {
            let heading = group.heading.clone();
            let matching_rows: Vec<SettingRowSpec> = group
                .rows
                .into_iter()
                .filter(|row| row.matches(section_name, heading.as_ref(), &terms))
                .collect();
            if !matching_rows.is_empty() {
                let combined_heading = if group.heading.as_ref() == section_name {
                    SharedString::from(section_name)
                } else {
                    SharedString::from(format!("{section_name} · {}", group.heading))
                };
                groups.push(render_group(combined_heading, matching_rows, theme));
            }
        }
    }
    groups
}

fn render_group(
    heading: SharedString,
    rows: Vec<SettingRowSpec>,
    theme: CortlandTheme,
) -> AnyElement {
    let elements: Vec<AnyElement> = rows.into_iter().map(|row| row.element).collect();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(0.5))
        .child(settings_section_header(heading, theme))
        .child(settings_card(theme, elements))
        .into_any_element()
}

fn build_section_groups(
    app: &CortlandApp,
    section: SettingsSection,
    cx: &mut Context<CortlandApp>,
) -> Vec<SettingGroupSpec> {
    match section {
        SettingsSection::General => build_general(app, cx),
        SettingsSection::Appearance => build_appearance(app, cx),
        SettingsSection::Lyrics => build_lyrics(app, cx),
        SettingsSection::Keybindings => build_keybindings(app, cx),
        SettingsSection::Audio => build_audio(app, cx),
        SettingsSection::Playback => build_playback(app, cx),
        SettingsSection::Output => build_output(app, cx),
        SettingsSection::Library => build_library(app, cx),
        SettingsSection::Integrations => build_integrations(app, cx),
        SettingsSection::Storage => build_storage(app, cx),
    }
}

#[allow(clippy::too_many_arguments)]
fn toggle_row(
    id: &'static str,
    title: &'static str,
    description: impl Into<SharedString>,
    keywords: &'static str,
    checked: bool,
    disabled: bool,
    theme: CortlandTheme,
    cx: &mut Context<CortlandApp>,
    apply: impl Fn(&mut AppSettings, bool) + Copy + 'static,
) -> SettingRowSpec {
    let entity = cx.entity();
    SettingRowSpec::new(
        title,
        description,
        keywords,
        SettingsToggle::new(id, checked, theme, move |next, _, cx| {
            entity.update(cx, |app, cx| {
                let mut settings = app.app_settings().clone();
                apply(&mut settings, next);
                app.update_app_settings(settings, cx);
            });
        })
        .disabled(disabled)
        .aria_label(title),
        theme,
    )
}

#[allow(clippy::too_many_arguments)]
fn segmented_row<T: Clone + PartialEq + 'static>(
    id: &'static str,
    title: &'static str,
    description: &'static str,
    keywords: &'static str,
    selected: T,
    options: Vec<(&'static str, T)>,
    disabled: bool,
    theme: CortlandTheme,
    cx: &mut Context<CortlandApp>,
    apply: impl Fn(&mut AppSettings, T) + Copy + 'static,
) -> SettingRowSpec {
    let entity = cx.entity();
    let keywords = format!(
        "{keywords} {}",
        options
            .iter()
            .map(|(label, _)| *label)
            .collect::<Vec<_>>()
            .join(" ")
    );
    let opts = options
        .into_iter()
        .map(|(label, value)| (SharedString::from(label), value))
        .collect();
    SettingRowSpec::new(
        title,
        description,
        keywords,
        SettingsSegmented::new(id, title, selected, opts, theme, move |value, _, cx| {
            entity.update(cx, |app, cx| {
                let mut settings = app.app_settings().clone();
                apply(&mut settings, value);
                app.update_app_settings(settings, cx);
            });
        })
        .disabled(disabled),
        theme,
    )
}

fn keycap_group(keys: &[&str], theme: CortlandTheme) -> Div {
    div().flex().items_center().gap_1().children(
        keys.iter()
            .map(|key| SettingsKeycap::new((*key).to_owned(), theme)),
    )
}

pub(super) fn shortcut_title(action: Shortcut) -> &'static str {
    use Shortcut::*;
    match action {
        PlayPause => crate::labels::PLAY_PAUSE,
        SeekBack => crate::labels::SEEK_BACK,
        SeekForward => crate::labels::SEEK_FORWARD,
        VolumeDown => crate::labels::VOLUME_DOWN,
        VolumeUp => crate::labels::VOLUME_UP,
        Mute => crate::labels::TOGGLE_MUTE,
        Shuffle => crate::labels::SHUFFLE,
        Repeat => prefs::REPEAT,
        Lyrics => crate::labels::TOGGLE_LYRICS,
        Queue => crate::labels::TOGGLE_QUEUE,
        Appearance => prefs::SWITCH,
    }
    .text()
}

fn shortcut_row(
    app: &CortlandApp,
    action: Shortcut,
    cx: &mut Context<CortlandApp>,
) -> SettingRowSpec {
    let theme = app.theme();
    let title = shortcut_title(action);
    let key = app.app_settings().keybindings.key(action);
    let mut keys = Vec::new();
    let base = if let Some(key) = key.strip_prefix("shift-") {
        keys.push(if cfg!(target_os = "macos") {
            "⇧"
        } else {
            "Shift"
        });
        key
    } else {
        key
    };
    let upper = base.to_uppercase();
    keys.push(match base {
        "space" => prefs::SPACE.text(),
        "left" => "←",
        "right" => "→",
        "up" => "↑",
        "down" => "↓",
        _ => &upper,
    });
    let recording = app
        .preferences
        .recording
        .as_ref()
        .filter(|(target, _)| *target == action);
    let owner = cx.entity();
    let id = SharedString::from(format!("shortcut-{action:?}"));
    let mut control = div()
        .id(id.clone())
        .role(Role::Button)
        .aria_label(format!("{title}, {}", keys.join(" ")))
        .focusable()
        .tab_stop(true)
        .cursor_pointer()
        .rounded_md()
        .p_1()
        .focus_visible(|el| el.bg(theme.row_active))
        .on_click(move |_, window, cx| {
            owner.update(cx, |app, cx| {
                app.preferences.focus.focus(window, cx);
                app.preferences.recording = if app
                    .preferences
                    .recording
                    .as_ref()
                    .is_some_and(|(target, _)| *target == action)
                {
                    None
                } else {
                    Some((action, None))
                };
                cx.notify();
            })
        });
    if let Some((_, error)) = recording {
        control = control
            .on_mouse_down_out(cx.listener(|app, _, _, cx| {
                app.preferences.recording = None;
                cx.notify();
            }))
            .child(SettingsKeycap::new(prefs::RECORD.text(), theme));
        if let Some(message) = error {
            control = control.child(
                div()
                    .text_xs()
                    .text_color(theme.accent_text)
                    .child(message.clone()),
            );
        }
    } else {
        control = control.child(keycap_group(&keys, theme));
    }
    use Shortcut::*;
    let help = match action {
        PlayPause => prefs::PLAY_HELP,
        SeekBack | SeekForward => prefs::SKIP_HELP,
        VolumeDown | VolumeUp => prefs::LEVEL_HELP,
        Mute => prefs::MUTE_HELP,
        Shuffle => prefs::SHUFFLE_HELP,
        Repeat => prefs::REPEAT_HELP,
        Lyrics => prefs::LYRICS_HELP,
        Queue => prefs::QUEUE_HELP,
        Appearance => prefs::SWITCH_HELP,
    };
    SettingRowSpec::new(
        title,
        "",
        format!("shortcut hotkey {key} {}", help.text()),
        ShortcutButton {
            id,
            control,
            recording: recording.is_some(),
            theme,
        },
        theme,
    )
}

fn build_general(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let general = app.app_settings().general.clone();
    vec![
        SettingGroupSpec {
            heading: crate::labels::GENERAL.text().into(),
            rows: vec![
                segmented_row(
                    "gen-startup",
                    prefs::START.text(),
                    prefs::START_HELP.text(),
                    "startup window launch home session",
                    general.startup_behavior,
                    vec![
                        (prefs::RESTORE.text(), StartupBehavior::RestoreLastSession),
                        (prefs::OPEN_HOME.text(), StartupBehavior::OpenHome),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.general.startup_behavior = v,
                ),
                toggle_row(
                    "gen-idle-sleep",
                    prefs::AWAKE.text(),
                    prefs::AWAKE_HELP.text(),
                    "power idle awake",
                    general.prevent_sleep_while_playing,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.prevent_sleep_while_playing = v,
                ),
                segmented_row(
                    "gen-track-banners",
                    prefs::ALERTS.text(),
                    prefs::ALERTS_HELP.text(),
                    "alerts notifications",
                    general.track_notifications,
                    vec![
                        (prefs::OFF.text(), NotificationMode::Off),
                        (prefs::BACKGROUND.text(), NotificationMode::WhenUnfocused),
                        (prefs::ALWAYS.text(), NotificationMode::Always),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.general.track_notifications = v,
                ),
                toggle_row(
                    "gen-explicit",
                    prefs::EXPLICIT.text(),
                    prefs::EXPLICIT_HELP.text(),
                    "allow hide advisory clean parental filter",
                    general.explicit_content == cortland_core::ExplicitContentMode::Hide,
                    false,
                    theme,
                    cx,
                    |s, enabled| {
                        s.general.explicit_content = if enabled {
                            cortland_core::ExplicitContentMode::Hide
                        } else {
                            cortland_core::ExplicitContentMode::Allow
                        }
                    },
                ),
            ],
        },
        SettingGroupSpec {
            heading: prefs::CONFIRM.text().into(),
            rows: vec![
                toggle_row(
                    "gen-confirm-queue",
                    prefs::CLEAR.text(),
                    prefs::CLEAR_HELP.text(),
                    "queue prompt dialog",
                    general.confirm_clear_queue,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.confirm_clear_queue = v,
                ),
                SettingRowSpec::new(
                    prefs::DELETE.text(),
                    prefs::DELETE_HELP.text(),
                    "confirm remove library",
                    div()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .child(prefs::ASK.text()),
                    theme,
                ),
            ],
        },
    ]
}

fn favorite_icon_row(
    selected: FavoriteIconStyle,
    theme: CortlandTheme,
    cx: &mut Context<CortlandApp>,
) -> SettingRowSpec {
    let owner = cx.entity();
    let title = prefs::ICON.text();
    let star = prefs::STAR.text();
    let heart = prefs::HEART.text();
    let options = [
        (star, FavoriteIconStyle::Star),
        (heart, FavoriteIconStyle::Heart),
    ]
    .into_iter()
    .map(|(label, style)| {
        let glyph = icon(
            CortlandIcon::favorite(style, true),
            px(17.),
            theme.favorite_icon_color(style),
        );
        (glyph.into_any_element(), label, style)
    })
    .collect();
    SettingRowSpec::new(
        title,
        prefs::ICON_HELP.text(),
        format!("favorite icon glyph star heart {star} {heart}"),
        SettingsSegmented::new_rich(
            "app-favorite-icon",
            title,
            selected,
            options,
            theme,
            move |style, _, cx| {
                owner.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.appearance.favorite_icon = style;
                    app.update_app_settings(settings, cx);
                });
            },
        ),
        theme,
    )
}

fn build_appearance(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let appearance = app.app_settings().appearance.clone();
    vec![
        SettingGroupSpec {
            heading: crate::labels::APPEARANCE.text().into(),
            rows: vec![
                segmented_row(
                    "app-theme-mode",
                    prefs::MODE.text(),
                    prefs::MODE_HELP.text(),
                    "appearance dark light system theme color scheme",
                    appearance.theme_mode,
                    vec![
                        (crate::labels::SYSTEM.text(), ThemePreference::System),
                        (prefs::DARK.text(), ThemePreference::Dark),
                        (prefs::LIGHT.text(), ThemePreference::Light),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.theme_mode = v,
                ),
                toggle_row(
                    "app-ambient-backdrop",
                    prefs::BACKDROP.text(),
                    prefs::BACKDROP_HELP.text(),
                    "gradient atmosphere background color wash",
                    appearance.ambient_backdrop,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.ambient_backdrop = v,
                ),
                segmented_row(
                    "app-accent-mode",
                    prefs::ACCENT.text(),
                    prefs::ACCENT_HELP.text(),
                    "coral tint highlight color",
                    appearance.accent_mode,
                    vec![
                        (prefs::CORAL.text(), AccentMode::CortlandCoral),
                        (prefs::ALBUM.text(), AccentMode::MatchAlbum),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.accent_mode = v,
                ),
                favorite_icon_row(appearance.favorite_icon, theme, cx),
            ],
        },
        SettingGroupSpec {
            heading: prefs::ACCESS.text().into(),
            rows: vec![
                toggle_row(
                    "app-increase-contrast",
                    crate::labels::INCREASE_CONTRAST.text(),
                    crate::labels::CONTRAST_DESCRIPTION.text(),
                    "accessibility contrast visibility legibility",
                    appearance.increase_contrast,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.increase_contrast = v,
                ),
                toggle_row(
                    "app-reduce-transparency",
                    crate::labels::REDUCE_TRANSPARENCY.text(),
                    crate::labels::TRANSPARENCY_DESCRIPTION.text(),
                    "accessibility glass blur contrast",
                    appearance.reduce_transparency,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.reduce_transparency = v,
                ),
                toggle_row(
                    "app-reduce-motion",
                    crate::labels::REDUCE_MOTION.text(),
                    crate::labels::MOTION_DESCRIPTION.text(),
                    "accessibility animation springs motion",
                    appearance.reduce_motion,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.reduce_motion = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: prefs::TRACKS.text().into(),
            rows: vec![
                toggle_row(
                    "app-popularity-dots",
                    prefs::DOTS.text(),
                    prefs::DOTS_HELP.text(),
                    "tracklist songs dots markers",
                    appearance.show_popularity_dots,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.show_popularity_dots = v,
                ),
                toggle_row(
                    "app-compact-tracklist",
                    prefs::COMPACT.text(),
                    prefs::COMPACT_HELP.text(),
                    "tracklist rows density spacing",
                    appearance.compact_tracklist,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.compact_tracklist = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: prefs::SIDEBAR.text().into(),
            rows: vec![
                segmented_row(
                    "app-sidebar-default",
                    prefs::STATE.text(),
                    prefs::STATE_HELP.text(),
                    prefs::NAV.text(),
                    appearance.sidebar_default,
                    vec![
                        (prefs::REMEMBER.text(), SidebarDefaultState::RememberLast),
                        (prefs::EXPAND.text(), SidebarDefaultState::Expanded),
                        (prefs::COLLAPSE.text(), SidebarDefaultState::Collapsed),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_default = v,
                ),
                SettingRowSpec {
                    search_text: format!(
                        "{} {} sidebar navigation show hide reorder {}",
                        prefs::NAV.text(),
                        prefs::EDIT_SIDEBAR.text(),
                        SidebarItem::GROUPS
                            .into_iter()
                            .flatten()
                            .map(|item| crate::components::sidebar::sidebar_item(*item).1)
                            .collect::<Vec<_>>()
                            .join(" ")
                    ),
                    element: super::sidebar_editor::SidebarEditor {
                        owner: cx.weak_entity(),
                        appearance,
                        theme,
                    }
                    .into_any_element(),
                },
            ],
        },
    ]
}

fn build_lyrics(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let lyrics = app.app_settings().lyrics.clone();

    vec![
        SettingGroupSpec {
            heading: crate::labels::LYRICS.text().into(),
            rows: vec![
                segmented_row(
                    "lyr-highlight",
                    prefs::HIGHLIGHT.text(),
                    prefs::HIGHLIGHT_HELP.text(),
                    "lyrics karaoke syllable sync ttml",
                    lyrics.highlight_mode,
                    vec![
                        (prefs::LETTER.text(), LyricHighlightMode::WordByWord),
                        (prefs::LINE.text(), LyricHighlightMode::LineByLine),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.lyrics.highlight_mode = v,
                ),
                segmented_row(
                    "lyr-text-size",
                    prefs::SIZE.text(),
                    prefs::SIZE_HELP.text(),
                    "lyrics font scale typography",
                    lyrics.text_size,
                    vec![
                        (prefs::SMALL.text(), LyricTextSize::Small),
                        (prefs::DEFAULT.text(), LyricTextSize::Default),
                        (prefs::LARGE.text(), LyricTextSize::Large),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.lyrics.text_size = v,
                ),
                segmented_row(
                    "lyr-alignment",
                    prefs::ALIGN.text(),
                    prefs::ALIGN_HELP.text(),
                    "lyrics layout left center",
                    lyrics.alignment,
                    vec![
                        (prefs::LEFT.text(), LyricAlignment::Left),
                        (prefs::CENTERED.text(), LyricAlignment::Centered),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.lyrics.alignment = v,
                ),
                toggle_row(
                    "lyr-translations",
                    prefs::TRANSLATE.text(),
                    prefs::TRANSLATE_HELP.text(),
                    "lyrics language subtitles",
                    lyrics.show_translations,
                    false,
                    theme,
                    cx,
                    |s, v| s.lyrics.show_translations = v,
                ),
                toggle_row(
                    "lyr-lrclib",
                    prefs::LRCLIB.text(),
                    prefs::LRCLIB_HELP.text(),
                    "lyrics word timing privacy lrclib",
                    lyrics.lrclib_enabled,
                    false,
                    theme,
                    cx,
                    |s, v| s.lyrics.lrclib_enabled = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: crate::labels::QUEUE.text().into(),
            rows: vec![segmented_row(
                "lyr-companion-tab",
                prefs::TAB.text(),
                prefs::TAB_HELP.text(),
                "queue lyrics panel sidebar",
                lyrics.default_companion_tab,
                vec![
                    (prefs::REMEMBER.text(), CompanionDefaultTab::RememberLast),
                    (crate::labels::LYRICS.text(), CompanionDefaultTab::Lyrics),
                    (crate::labels::QUEUE.text(), CompanionDefaultTab::Queue),
                ],
                false,
                theme,
                cx,
                |s, v| s.lyrics.default_companion_tab = v,
            )],
        },
    ]
}

fn build_keybindings(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let keys = &app.app_settings().keybindings;

    let primary = if cfg!(target_os = "macos") {
        "⌘"
    } else {
        "Ctrl"
    };
    let shift = if cfg!(target_os = "macos") {
        "⇧"
    } else {
        "Shift"
    };
    use Shortcut::*;
    vec![
        SettingGroupSpec {
            heading: crate::labels::SHORTCUTS.text().into(),
            rows: [PlayPause, Mute, Shuffle, Repeat, Lyrics, Queue, Appearance]
                .into_iter()
                .map(|action| shortcut_row(app, action, cx))
                .collect(),
        },
        SettingGroupSpec {
            heading: prefs::SKIP.text().into(),
            rows: vec![
                shortcut_row(app, SeekBack, cx),
                shortcut_row(app, SeekForward, cx),
                segmented_row(
                    "kb-seek-step",
                    prefs::SEEK.text(),
                    "",
                    "keyboard scrub jump seconds",
                    keys.seek_step_secs,
                    vec![("5s", 5), ("10s", 10), ("15s", 15), ("30s", 30)],
                    false,
                    theme,
                    cx,
                    |s, v| s.keybindings.seek_step_secs = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: prefs::LEVEL.text().into(),
            rows: vec![
                shortcut_row(app, VolumeDown, cx),
                shortcut_row(app, VolumeUp, cx),
                segmented_row(
                    "kb-vol-step",
                    prefs::VOLUME.text(),
                    "",
                    "keyboard volume percentage",
                    keys.volume_step_pct,
                    vec![("2%", 2), ("5%", 5), ("10%", 10)],
                    false,
                    theme,
                    cx,
                    |s, v| s.keybindings.volume_step_pct = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: prefs::FIXED.text().into(),
            rows: vec![
                SettingRowSpec::new(
                    prefs::SEARCH.text(),
                    prefs::SEARCH_HELP.text(),
                    "shortcut navigation",
                    keycap_group(&[primary, "F"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    prefs::FULL.text(),
                    prefs::FULL_HELP.text(),
                    "shortcut navigation",
                    keycap_group(&[primary, shift, "F"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    prefs::SETTINGS.text(),
                    prefs::SETTINGS_HELP.text(),
                    "shortcut navigation",
                    keycap_group(&[primary, ","], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    prefs::FIND.text(),
                    prefs::FIND_HELP.text(),
                    "shortcut navigation",
                    keycap_group(&["/"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    prefs::BACK.text(),
                    prefs::BACK_HELP.text(),
                    "shortcut navigation",
                    keycap_group(&["Esc"], theme),
                    theme,
                ),
            ],
        },
    ]
}

fn lossless_segment_label(label: &'static str, active: bool, theme: CortlandTheme) -> AnyElement {
    let icon_color = if active {
        theme.text_primary
    } else {
        theme.text_secondary
    };
    div()
        .flex()
        .items_center()
        .gap(px(5.))
        .child(icon_wh(
            CortlandIcon::LosslessWave,
            px(15.5),
            px(10.5),
            icon_color,
        ))
        .child(label)
        .into_any_element()
}

fn build_audio(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let playback = app.app_settings().playback;
    let quality_entity = cx.entity();
    let atmos_entity = cx.entity();

    let quality_control = SettingsSegmented::new_rich(
        "aud-quality",
        prefs::QUALITY.text(),
        playback.quality,
        vec![
            (
                lossless_segment_label(
                    prefs::HIRES.text(),
                    playback.quality == StereoQuality::HiResLossless,
                    theme,
                ),
                prefs::HIRES.text(),
                StereoQuality::HiResLossless,
            ),
            (
                lossless_segment_label(
                    prefs::LOSSLESS.text(),
                    playback.quality == StereoQuality::Lossless,
                    theme,
                ),
                prefs::LOSSLESS.text(),
                StereoQuality::Lossless,
            ),
            (
                div().child(prefs::HIGH.text()).into_any_element(),
                prefs::HIGH.text(),
                StereoQuality::HighQuality,
            ),
        ],
        theme,
        move |value, _, cx| {
            quality_entity.update(cx, |app, cx| {
                let mut settings = app.app_settings().clone();
                settings.playback.quality = value;
                app.update_app_settings(settings, cx);
            });
        },
    );

    let atmos_title = div().flex().items_center().h(rems(1.1875)).child(icon_wh(
        CortlandIcon::DolbyAtmos,
        px(84.),
        px(13.5),
        theme.text_primary,
    ));

    let atmos_control = SettingsSegmented::new(
        "aud-atmos",
        "Dolby Atmos",
        playback.atmos,
        vec![
            (SharedString::from(prefs::AUTO.text()), AtmosMode::Automatic),
            (SharedString::from(prefs::ON.text()), AtmosMode::AlwaysOn),
            (SharedString::from(prefs::OFF.text()), AtmosMode::Off),
        ],
        theme,
        move |value, _, cx| {
            atmos_entity.update(cx, |app, cx| {
                let mut settings = app.app_settings().clone();
                settings.playback.atmos = value;
                app.update_app_settings(settings, cx);
            });
        },
    );

    vec![SettingGroupSpec {
        heading: crate::labels::QUALITY.text().into(),
        rows: vec![
            SettingRowSpec::new(
                prefs::QUALITY.text(),
                prefs::QUALITY_HELP.text(),
                format!(
                    "lossless hi-res alac hires bitrate streaming {} {} {}",
                    prefs::HIRES.text(),
                    prefs::LOSSLESS.text(),
                    prefs::HIGH.text()
                ),
                quality_control,
                theme,
            ),
            SettingRowSpec::new_rich(
                atmos_title,
                prefs::ATMOS_HELP.text(),
                format!(
                    "Dolby Atmos {} {} {} {} spatial surround ec3 joc",
                    prefs::ATMOS_HELP.text(),
                    prefs::AUTO.text(),
                    prefs::ON.text(),
                    prefs::OFF.text()
                ),
                atmos_control,
                theme,
            )
            .with_children(
                [segmented_row(
                    "aud-renderer",
                    prefs::RENDER.text(),
                    prefs::RENDER_HELP.text(),
                    "spatial decoder native custom",
                    playback.renderer,
                    vec![
                        (prefs::NATIVE.text(), AtmosRenderer::Native),
                        (prefs::CUSTOM.text(), AtmosRenderer::Custom),
                    ],
                    playback.atmos == AtmosMode::Off,
                    theme,
                    cx,
                    |s, v| s.playback.renderer = v,
                )],
                theme,
            ),
            toggle_row(
                "aud-sound-check",
                prefs::SOUND.text(),
                prefs::SOUND_HELP.text(),
                "normalization replaygain volume loudness",
                playback.sound_check,
                false,
                theme,
                cx,
                |s, v| s.playback.sound_check = v,
            ),
        ],
    }]
}

fn build_playback(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let behavior = app.app_settings().playback_behavior.clone();
    let owner = cx.entity();
    let disabled = !app.supports_playback_settings();
    let duration = SettingsSelect::new(
        "crossfade-seconds",
        behavior.crossfade_secs.to_string(),
        (1..=12)
            .map(|seconds| {
                SelectOption::new(
                    seconds.to_string(),
                    prefs::SECONDS.with(&seconds.to_string()),
                )
            })
            .collect(),
        theme,
        move |value, _, cx| {
            if let Ok(seconds @ 1..=12) = value.parse::<u8>() {
                owner.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.playback_behavior.crossfade_secs = seconds;
                    app.update_app_settings(settings, cx);
                });
            }
        },
    )
    .aria_label(prefs::LENGTH.text())
    .disabled(disabled || !behavior.crossfade_enabled);
    vec![SettingGroupSpec {
        heading: crate::labels::PLAYBACK.text().into(),
        rows: vec![
            toggle_row(
                "crossfade-tracks",
                prefs::FADE.text(),
                prefs::FADE_HELP.text(),
                "gapless transition blend overlap",
                behavior.crossfade_enabled,
                disabled,
                theme,
                cx,
                |s, enabled| s.playback_behavior.crossfade_enabled = enabled,
            )
            .with_children(
                [SettingRowSpec::new(
                    prefs::LENGTH.text(),
                    prefs::LENGTH_HELP.text(),
                    "transition seconds overlap",
                    duration,
                    theme,
                )],
                theme,
            ),
            toggle_row(
                "pb-autoplay",
                prefs::AUTOPLAY.text(),
                prefs::AUTOPLAY_HELP.text(),
                "infinity radio queue recommendations",
                behavior.autoplay_similar,
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.autoplay_similar = v,
            ),
            toggle_row(
                "pb-prev-restart",
                prefs::PREVIOUS.text(),
                prefs::PREVIOUS_HELP.text(),
                "skip back rewind transport",
                behavior.previous_restarts_track,
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.previous_restarts_track = v,
            ),
            segmented_row(
                "pb-track-click",
                prefs::CLICK.text(),
                prefs::CLICK_HELP.text(),
                "queue play double click selection",
                behavior.track_click_behavior,
                vec![
                    (prefs::REPLACE.text(), TrackClickBehavior::ReplaceQueue),
                    (prefs::ONLY.text(), TrackClickBehavior::PlaySongOnly),
                ],
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.track_click_behavior = v,
            ),
        ],
    }]
}

fn build_output(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    use cortland_core::EqPreset;
    let theme = app.theme();
    let output = &app.app_settings().output;
    let disabled = !app.supports_playback_settings();
    let route = output.output_device.as_deref().unwrap_or_default();
    let available = !route.is_empty() && app.preferences.devices.iter().any(|name| name == route);
    let mut options = vec![SelectOption::new("", prefs::SYSTEM.text())];
    for name in &app.preferences.devices {
        options.push(SelectOption::new(name.clone(), name.clone()));
    }
    if !route.is_empty() && !available {
        options.push(SelectOption::new(
            route.to_owned(),
            prefs::MISSING.with(route),
        ));
    }
    let owner = cx.entity();
    let device = SettingsSelect::new(
        "pcm-device",
        route.to_owned(),
        options,
        theme,
        move |value, _, cx| {
            owner.update(cx, |app, cx| {
                let mut settings = app.app_settings().clone();
                if value.is_empty() {
                    settings.output.exclusive_mode = false;
                }
                settings.output.output_device = (!value.is_empty()).then(|| value.to_string());
                app.update_app_settings(settings, cx);
            });
        },
    )
    .aria_label(prefs::DEVICE.text())
    .disabled(disabled || (app.preferences.devices.is_empty() && route.is_empty()));
    let mut groups = vec![SettingGroupSpec {
        heading: prefs::OUTPUT.text().into(),
        rows: vec![
            SettingRowSpec::new(
                prefs::DEVICE.text(),
                prefs::DEVICE_HELP.text(),
                "speaker headphones dac",
                device,
                theme,
            )
            .with_children(
                [toggle_row(
                    "pcm-exclusive",
                    prefs::EXCLUSIVE.text(),
                    if available {
                        prefs::EXCLUSIVE_HELP.text()
                    } else {
                        prefs::CONNECT.text()
                    },
                    "hog mixer wasapi alsa",
                    output.exclusive_mode,
                    disabled || (!available && !output.exclusive_mode),
                    theme,
                    cx,
                    |settings, enabled| settings.output.exclusive_mode = enabled,
                )],
                theme,
            ),
            SettingRowSpec::new(
                prefs::RATE.text(),
                prefs::RATE_HELP.text(),
                "automatic khz switching",
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child(prefs::AUTO.text()),
                theme,
            ),
        ],
    }];
    if disabled {
        groups.push(SettingGroupSpec {
            heading: prefs::STEREO.text().into(),
            rows: vec![SettingRowSpec::unavailable(
                prefs::MIX.text(),
                prefs::PLAYER.text(),
                "eq preamp channels",
                theme,
            )],
        });
        return groups;
    }
    let presets = [
        ("Flat", prefs::FLAT.text(), EqPreset::Flat),
        ("Acoustic", prefs::ACOUSTIC.text(), EqPreset::Acoustic),
        ("BassBooster", prefs::BASS.text(), EqPreset::BassBooster),
        ("Classical", prefs::CLASSICAL.text(), EqPreset::Classical),
        ("Electronic", prefs::ELECTRONIC.text(), EqPreset::Electronic),
        ("LateNight", prefs::NIGHT.text(), EqPreset::LateNight),
        ("Vocal", prefs::VOCAL.text(), EqPreset::Vocal),
        ("Custom", prefs::CUSTOM.text(), EqPreset::Custom),
    ];
    let selected = presets
        .iter()
        .find(|(_, _, preset)| *preset == output.eq_preset)
        .unwrap()
        .0;
    let entity = cx.entity();
    let preset = SettingsSelect::new(
        "stereo-preset",
        selected,
        presets
            .iter()
            .map(|(key, name, _)| SelectOption::new(*key, *name))
            .collect(),
        theme,
        move |name, _, cx| {
            if let Some((_, _, preset)) = presets.iter().find(|(key, _, _)| *key == name.as_ref()) {
                entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.eq_preset = *preset;
                    app.update_app_settings(settings, cx);
                });
            }
        },
    )
    .aria_label(prefs::PRESET.text())
    .disabled(!output.eq_enabled);
    let level =
        |id: &'static str, value: i8, band: Option<usize>, cx: &mut Context<CortlandApp>| {
            let entity = cx.entity();
            SettingsSelect::new(
                id,
                value.to_string(),
                (-12i8..=12)
                    .rev()
                    .map(|db| SelectOption::new(db.to_string(), format!("{db:+} dB")))
                    .collect(),
                theme,
                move |value, _, cx| {
                    if let Ok(db) = value.parse::<i8>() {
                        entity.update(cx, |app, cx| {
                            let mut settings = app.app_settings().clone();
                            if let Some(i) = band {
                                settings.output.eq_bands_db[i] = db;
                            } else {
                                settings.output.eq_preamp_db = db;
                            }
                            app.update_app_settings(settings, cx);
                        });
                    }
                },
            )
            .aria_label(if band.is_some() {
                id
            } else {
                prefs::PREAMP.text()
            })
            .disabled(!output.eq_enabled)
        };
    let mut rows = vec![
        toggle_row(
            "stereo-mono",
            prefs::MONO.text(),
            prefs::MONO_HELP.text(),
            "downmix stereo",
            output.mono_audio,
            false,
            theme,
            cx,
            |s, v| s.output.mono_audio = v,
        ),
        segmented_row(
            "stereo-balance",
            prefs::BALANCE.text(),
            prefs::BALANCE_HELP.text(),
            "left right stereo",
            output.balance,
            vec![
                (prefs::L.text(), -100),
                (prefs::L50.text(), -50),
                (prefs::CENTER.text(), 0),
                (prefs::R50.text(), 50),
                (prefs::R.text(), 100),
            ],
            false,
            theme,
            cx,
            |s, v| s.output.balance = v,
        ),
    ];
    let equalizer = toggle_row(
        "stereo-eq",
        prefs::EQ.text(),
        prefs::EQ_HELP.text(),
        "eq stereo bands",
        output.eq_enabled,
        false,
        theme,
        cx,
        |s, v| s.output.eq_enabled = v,
    );
    let mut eq_rows = vec![
        SettingRowSpec::new(
            prefs::PRESET.text(),
            prefs::PRESET_HELP.text(),
            format!(
                "flat acoustic bass vocal custom {}",
                presets
                    .iter()
                    .map(|(_, label, _)| *label)
                    .collect::<Vec<_>>()
                    .join(" ")
            ),
            preset,
            theme,
        ),
        SettingRowSpec::new(
            prefs::PREAMP.text(),
            prefs::PREAMP_HELP.text(),
            "eq gain level",
            level("eq-preamp", output.eq_preamp_db, None, cx),
            theme,
        ),
    ];
    if output.eq_enabled && output.eq_preset == EqPreset::Custom {
        for (i, label) in [
            "31 Hz", "63 Hz", "125 Hz", "250 Hz", "500 Hz", "1 kHz", "2 kHz", "4 kHz", "8 kHz",
            "16 kHz",
        ]
        .into_iter()
        .enumerate()
        {
            eq_rows.push(SettingRowSpec::new(
                label,
                "",
                format!("custom equalizer {}", prefs::BAND.text()),
                level(label, output.eq_bands_db[i], Some(i), cx),
                theme,
            ));
        }
    }
    rows.push(equalizer.with_children(eq_rows, theme));
    groups.push(SettingGroupSpec {
        heading: prefs::STEREO.text().into(),
        rows,
    });
    groups
}

fn sort_order_value(order: LibrarySortOrder) -> &'static str {
    match order {
        LibrarySortOrder::RecentlyAdded => "recently_added",
        LibrarySortOrder::Title => "title",
        LibrarySortOrder::Artist => "artist",
    }
}

fn parse_sort_order(value: &str) -> LibrarySortOrder {
    match value {
        "title" => LibrarySortOrder::Title,
        "artist" => LibrarySortOrder::Artist,
        _ => LibrarySortOrder::RecentlyAdded,
    }
}

fn build_library(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let library = app.app_settings().library.clone();
    let sort_entity = cx.entity();

    let sort_options = vec![
        SelectOption::new("recently_added", crate::labels::RECENT.text()),
        SelectOption::new("title", crate::labels::LIB_TITLE.text()),
        SelectOption::new("artist", crate::labels::ARTIST.text()),
    ];

    vec![
        SettingGroupSpec {
            heading: crate::labels::LIBRARY.text().into(),
            rows: vec![
                toggle_row(
                    "lib-auto-add-fav",
                    crate::labels::AUTO_FAVORITES.text(),
                    crate::labels::AUTO_FAVORITES_HELP.text(),
                    "favorite star love save collection",
                    library.auto_add_favorites_to_library,
                    false,
                    theme,
                    cx,
                    |s, v| s.library.auto_add_favorites_to_library = v,
                ),
                SettingRowSpec::new(
                    crate::labels::SORT_DEFAULT.text(),
                    crate::labels::SORT_DEFAULT_HELP.text(),
                    "order alphabetical recent",
                    SettingsSelect::new(
                        "lib-default-sort",
                        sort_order_value(library.default_sort),
                        sort_options,
                        theme,
                        move |value, _, cx| {
                            sort_entity.update(cx, |app, cx| {
                                let mut settings = app.app_settings().clone();
                                settings.library.default_sort = parse_sort_order(value.as_ref());
                                app.update_app_settings(settings, cx);
                            });
                        },
                    )
                    .aria_label(crate::labels::SORT_DEFAULT.text())
                    .min_width(px(156.)),
                    theme,
                ),
                toggle_row(
                    "lib-compilations",
                    crate::labels::COMPILATIONS.text(),
                    crate::labels::COMPILATIONS_HELP.text(),
                    "various artists soundtrack",
                    library.group_compilations,
                    false,
                    theme,
                    cx,
                    |s, v| s.library.group_compilations = v,
                ),
                toggle_row(
                    "lib-ignore-articles",
                    crate::labels::ARTICLES.text(),
                    crate::labels::ARTICLES_HELP.text(),
                    "alphabetical sort articles",
                    library.ignore_leading_articles,
                    false,
                    theme,
                    cx,
                    |s, v| s.library.ignore_leading_articles = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: crate::labels::SEARCH.text().into(),
            rows: vec![segmented_row(
                "lib-search-scope",
                crate::labels::SEARCH_SCOPE.text(),
                crate::labels::SEARCH_SCOPE_HELP.text(),
                "catalog filter query search",
                library.default_search_scope,
                vec![
                    ("Apple Music", SearchScope::AppleMusic),
                    (crate::labels::YOUR_LIBRARY.text(), SearchScope::Library),
                ],
                false,
                theme,
                cx,
                |s, v| s.library.default_search_scope = v,
            )],
        },
    ]
}

fn build_integrations(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let integrations = app.app_settings().integrations.clone();

    vec![
        SettingGroupSpec {
            heading: crate::labels::PRIVACY_INTEGRATIONS.text().into(),
            rows: vec![
                toggle_row(
                    "int-private-session",
                    crate::labels::PRIVATE_SESSION.text(),
                    crate::labels::PRIVATE_HELP.text(),
                    "incognito privacy anonymous",
                    integrations.private_session,
                    false,
                    theme,
                    cx,
                    |s, v| s.integrations.private_session = v,
                ),
                toggle_row(
                    "int-listening-history",
                    crate::labels::SAVE_HISTORY.text(),
                    crate::labels::SAVE_HISTORY_HELP.text(),
                    "recommendations personal history privacy",
                    integrations.use_listening_history,
                    integrations.private_session,
                    theme,
                    cx,
                    |s, v| s.integrations.use_listening_history = v,
                ),
            ],
        },
        SettingGroupSpec {
            heading: crate::labels::INTEGRATIONS.text().into(),
            rows: vec![
                if app.preferences.discord_available {
                    toggle_row(
                        "int-discord",
                        "Discord Rich Presence",
                        crate::labels::DISCORD_HELP.text(),
                        "presence status",
                        integrations.discord_rpc,
                        integrations.private_session,
                        theme,
                        cx,
                        |s, v| s.integrations.discord_rpc = v,
                    )
                    .with_children(
                        [toggle_row(
                            "int-discord-paused",
                            crate::labels::HIDE_PAUSED.text(),
                            crate::labels::HIDE_PAUSED_HELP.text(),
                            "presence paused activity",
                            integrations.discord_hide_when_paused,
                            integrations.private_session || !integrations.discord_rpc,
                            theme,
                            cx,
                            |s, v| s.integrations.discord_hide_when_paused = v,
                        )],
                        theme,
                    )
                } else {
                    SettingRowSpec::unavailable(
                        "Discord Rich Presence",
                        crate::labels::DISCORD_SETUP.text(),
                        "presence status",
                        theme,
                    )
                },
                if app.preferences.listenbrainz_available {
                    toggle_row(
                        "int-listens",
                        crate::labels::LISTENS.text(),
                        crate::labels::LISTENS_HELP.text(),
                        "history tracking",
                        integrations.scrobbling_enabled,
                        integrations.private_session,
                        theme,
                        cx,
                        |s, v| s.integrations.scrobbling_enabled = v,
                    )
                } else {
                    SettingRowSpec::unavailable(
                        crate::labels::LISTENS.text(),
                        crate::labels::LISTENS_SETUP.text(),
                        "tracking",
                        theme,
                    )
                },
            ],
        },
    ]
}

fn build_storage(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let clear_entity = cx.entity();
    let reset_entity = cx.entity();

    let connect_entity = cx.entity();
    let (account_title, account_status) = if app.is_live_connected() {
        (
            "Apple Music",
            app.account_name()
                .unwrap_or(crate::labels::CONNECTED.text()),
        )
    } else if app.is_demo_mode() {
        (crate::labels::DEMO.text(), crate::labels::DEMO_RESET.text())
    } else {
        (
            crate::labels::LOCAL.text(),
            crate::labels::LOCAL_CATALOG.text(),
        )
    };

    vec![
        SettingGroupSpec {
            heading: crate::labels::STORAGE.text().into(),
            rows: vec![
                SettingRowSpec::unavailable(
                    crate::labels::AUDIO_CACHE.text(),
                    crate::labels::AUDIO_CACHE_HELP.text(),
                    "disk storage offline cache mb gb",
                    theme,
                ),
                SettingRowSpec::new(
                    crate::labels::ART_CACHE.text(),
                    crate::labels::ART_CACHE_HELP.text(),
                    "images covers portraits clear memory",
                    SettingsActionButton::new(
                        "sto-clear-art",
                        crate::labels::CLEAR_CACHE.text(),
                        theme,
                        move |_, _, cx| {
                            clear_entity.update(cx, |app, cx| app.clear_artwork_cache(cx));
                        },
                    )
                    .icon(CortlandIcon::Trash),
                    theme,
                ),
            ],
        },
        SettingGroupSpec {
            heading: crate::labels::ACCOUNT.text().into(),
            rows: vec![SettingRowSpec::new(
                account_title,
                account_status.to_owned(),
                "account connection apple music sign in status",
                if app.is_demo_mode() {
                    SettingsActionButton::new(
                        "demo-connect",
                        crate::sign_in::CONNECT.text(),
                        theme,
                        move |_, _, cx| connect_entity.update(cx, |app, cx| app.connect_demo(cx)),
                    )
                    .primary(true)
                    .into_any_element()
                } else {
                    div()
                        .px(rems(0.5625))
                        .py(rems(0.25))
                        .rounded(rems(0.4375))
                        .bg(theme.settings_control_bg)
                        .font(ui_font())
                        .font_weight(FontWeight::MEDIUM)
                        .text_size(rems(0.75))
                        .text_color(if app.is_live_connected() {
                            theme.text_primary
                        } else {
                            theme.text_secondary
                        })
                        .child(if app.is_live_connected() {
                            crate::labels::CONNECTED.text()
                        } else {
                            crate::labels::SHORT_LOCAL.text()
                        })
                        .into_any_element()
                },
                theme,
            )],
        },
        SettingGroupSpec {
            heading: crate::labels::SETTINGS.text().into(),
            rows: vec![
                SettingRowSpec::new(
                    crate::labels::RESET_SETTINGS.text(),
                    crate::labels::RESET_HELP.text(),
                    "factory reset defaults restore",
                    SettingsActionButton::new(
                        "sto-reset-all",
                        crate::labels::RESET_ALL.text(),
                        theme,
                        move |_, _, cx| {
                            reset_entity.update(cx, |app, cx| app.reset_all_settings(cx));
                        },
                    )
                    .icon(CortlandIcon::RotateCcw)
                    .destructive(true),
                    theme,
                ),
                SettingRowSpec::new(
                    crate::labels::ABOUT_APP.text(),
                    crate::labels::ABOUT_HELP.text(),
                    "version build info about",
                    div()
                        .font(tabular_sans_font())
                        .text_size(rems(0.8125))
                        .text_color(theme.text_secondary)
                        .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                    theme,
                ),
            ],
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::{IntoElement, div};
    use super::{SettingRowSpec, search_key};

    #[test]
    fn settings_match_localized_terms_across_headings_and_descriptions() {
        let row = SettingRowSpec {
            search_text: "Écoute Ｄｉｓｃｏｒｄ カタカナ".into(),
            element: div().into_any_element(),
        };
        let query = search_key("PRIVÉE　écoute Discord ｶﾀｶﾅ");
        let terms: Vec<_> = query.split_whitespace().collect();
        assert!(row.matches("Session privée", "Intégrations", &terms));
        assert!(!row.matches("Général", "Intégrations", &terms));
    }
}
