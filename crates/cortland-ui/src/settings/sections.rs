use super::section_title;
use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        explicit_badge::explicit_badge,
        glass::icon_wh,
        settings_controls::{
            SelectOption, SettingsActionButton, SettingsKeycap, SettingsOptionPill,
            SettingsSegmented, SettingsSelect, SettingsToggle, settings_card, settings_row,
            settings_row_rich, settings_section_header,
        },
    },
    theme::{CortlandTheme, tabular_sans_font, ui_font},
};
use cortland_core::{
    AccentMode, AppSettings, AtmosMode, AtmosRenderer, CompanionDefaultTab, EqPreset,
    ExplicitContentMode, FavoriteIconStyle, LibrarySortOrder, LyricAlignment, LyricHighlightMode,
    LyricTextSize, NotificationMode, SearchScope, SettingsSection, SidebarDefaultState,
    SidebarVisibility, StartupBehavior, StereoQuality, ThemePreference, TrackClickBehavior,
};
use gpui_kit::{prelude::FluentBuilder as _, *};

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
    badge: Option<SharedString>,
    rows: Vec<SettingRowSpec>,
}

impl SettingRowSpec {
    fn new(
        title: &'static str,
        description: &'static str,
        keywords: &'static str,
        control: impl IntoElement,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            search_text: format!("{title} {description} {keywords}").to_lowercase(),
            element: settings_row(title, description, control, theme).into_any_element(),
        }
    }

    fn new_rich(
        title: impl IntoElement,
        description: impl IntoElement,
        search_text: &'static str,
        control: impl IntoElement,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            search_text: search_text.to_lowercase(),
            element: settings_row_rich(title, description, control, theme).into_any_element(),
        }
    }

    fn matches(&self, section_name: &str, group_heading: &str, terms: &[String]) -> bool {
        if terms.is_empty() {
            return true;
        }
        let haystack =
            format!("{} {} {}", section_name, group_heading, self.search_text).to_lowercase();
        terms.iter().all(|term| haystack.contains(term.as_str()))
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
        .map(|group| render_group(group.heading, group.badge, group.rows, theme))
        .collect()
}

pub(super) fn render_search_content(
    app: &CortlandApp,
    query: &str,
    cx: &mut Context<CortlandApp>,
) -> Vec<AnyElement> {
    let theme = app.theme();
    let terms: Vec<String> = query
        .split_whitespace()
        .map(|term| term.to_lowercase())
        .collect();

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
                groups.push(render_group(combined_heading, None, matching_rows, theme));
            }
        }
    }
    groups
}

fn render_group(
    heading: SharedString,
    badge: Option<SharedString>,
    rows: Vec<SettingRowSpec>,
    theme: CortlandTheme,
) -> AnyElement {
    let elements: Vec<AnyElement> = rows.into_iter().map(|row| row.element).collect();
    div()
        .w_full()
        .flex()
        .flex_col()
        .gap(rems(0.5))
        .child(
            div()
                .w_full()
                .flex()
                .items_center()
                .justify_between()
                .gap(rems(0.5))
                .child(settings_section_header(heading, theme))
                .when_some(badge, |row, badge| {
                    row.child(
                        div()
                            .font(tabular_sans_font())
                            .text_size(rems(0.75))
                            .text_color(theme.text_muted)
                            .px(rems(0.25))
                            .child(badge),
                    )
                }),
        )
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
    description: &'static str,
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
    let opts = options
        .into_iter()
        .map(|(label, value)| (SharedString::from(label), value))
        .collect();
    SettingRowSpec::new(
        title,
        description,
        keywords,
        SettingsSegmented::new(id, selected, opts, theme, move |value, _, cx| {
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

fn keycap_group(keys: &[&'static str], theme: CortlandTheme) -> Div {
    let mut row = div().flex().items_center().gap(rems(0.25));
    for key in keys {
        if *key == "/" && keys.len() > 1 {
            row = row.child(
                div()
                    .font(ui_font())
                    .text_size(rems(0.75))
                    .text_color(theme.text_muted)
                    .px(px(1.))
                    .child("/"),
            );
        } else {
            row = row.child(SettingsKeycap::new(*key, theme));
        }
    }
    row
}

fn build_general(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let general = app.app_settings().general.clone();
    let explicit_entity = cx.entity();

    let explicit_control = SettingsSegmented::new(
        "gen-explicit",
        general.explicit_content,
        vec![
            (SharedString::from("Allow"), ExplicitContentMode::Allow),
            (SharedString::from("Hide"), ExplicitContentMode::Hide),
        ],
        theme,
        move |value, _, cx| {
            explicit_entity.update(cx, |app, cx| {
                let mut settings = app.app_settings().clone();
                settings.general.explicit_content = value;
                app.update_app_settings(settings, cx);
            });
        },
    );

    let explicit_description = div()
        .flex()
        .flex_wrap()
        .items_center()
        .gap(px(4.))
        .child("Allow tracks marked")
        .child(explicit_badge(theme))
        .child("in your library and catalog.");

    vec![
        SettingGroupSpec {
            heading: "General".into(),
            badge: None,
            rows: vec![
                segmented_row(
                    "gen-startup",
                    "On launch",
                    "Choose where Cortland opens when you start the app.",
                    "startup window launch home session",
                    general.startup_behavior,
                    vec![
                        ("Restore session", StartupBehavior::RestoreLastSession),
                        ("Open Home", StartupBehavior::OpenHome),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.general.startup_behavior = v,
                ),
                toggle_row(
                    "gen-prevent-sleep",
                    "Prevent sleep while playing",
                    "Keep your display and system awake during active playback.",
                    "power awake idle sleep",
                    general.prevent_sleep_while_playing,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.prevent_sleep_while_playing = v,
                ),
                segmented_row(
                    "gen-track-notif",
                    "Track change notifications",
                    "Show system banners when the current song changes.",
                    "alerts banners system notifications",
                    general.track_notifications,
                    vec![
                        ("Off", NotificationMode::Off),
                        ("When unfocused", NotificationMode::WhenUnfocused),
                        ("Always", NotificationMode::Always),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.general.track_notifications = v,
                ),
                SettingRowSpec::new_rich(
                    "Explicit content",
                    explicit_description,
                    "Explicit content Allow or hide tracks marked explicit advisory clean filter parental",
                    explicit_control,
                    theme,
                ),
            ],
        },
        SettingGroupSpec {
            heading: "Confirmations".into(),
            badge: None,
            rows: vec![
                toggle_row(
                    "gen-confirm-queue",
                    "Confirm before clearing Playing Next",
                    "Ask before discarding upcoming songs in your queue.",
                    "queue prompt dialog",
                    general.confirm_clear_queue,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.confirm_clear_queue = v,
                ),
                toggle_row(
                    "gen-confirm-remove",
                    "Confirm before removing from library",
                    "Ask before removing albums, songs, or playlists.",
                    "delete library prompt dialog",
                    general.confirm_remove_from_library,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.confirm_remove_from_library = v,
                ),
            ],
        },
    ]
}

fn build_appearance(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let appearance = app.app_settings().appearance.clone();
    let entries = &appearance.sidebar_entries;
    let enabled_badge = SharedString::from(format!(
        "{} of {} on",
        entries.enabled_count(),
        SidebarVisibility::total_count()
    ));

    vec![
        SettingGroupSpec {
            heading: "Appearance".into(),
            badge: None,
            rows: vec![
                segmented_row(
                    "app-theme-mode",
                    "Theme mode",
                    "Match system appearance or lock Cortland to dark or light.",
                    "appearance dark light system theme color scheme",
                    appearance.theme_mode,
                    vec![
                        ("System", ThemePreference::System),
                        ("Dark", ThemePreference::Dark),
                        ("Light", ThemePreference::Light),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.theme_mode = v,
                ),
                toggle_row(
                    "app-ambient-backdrop",
                    "Ambient artwork backdrop",
                    "Tint the background with artwork colors.",
                    "gradient atmosphere background color wash",
                    appearance.ambient_backdrop,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.ambient_backdrop = v,
                ),
                segmented_row(
                    "app-accent-mode",
                    "Accent color",
                    "Use Cortland's warm coral signature or adapt to the active album.",
                    "coral tint highlight color",
                    appearance.accent_mode,
                    vec![
                        ("Cortland Coral", AccentMode::CortlandCoral),
                        ("Match Album", AccentMode::MatchAlbum),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.accent_mode = v,
                ),
                segmented_row(
                    "app-favorite-icon",
                    "Favorite icon",
                    "Choose a yellow star or a red heart for favorites.",
                    "favorite icon glyph star heart",
                    appearance.favorite_icon,
                    vec![
                        ("Star", FavoriteIconStyle::Star),
                        ("Heart", FavoriteIconStyle::Heart),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.favorite_icon = v,
                ),
                toggle_row(
                    "app-reduce-transparency",
                    "Reduce Transparency",
                    "Use more opaque surfaces for Liquid Glass chrome and panels.",
                    "accessibility glass blur contrast",
                    appearance.reduce_transparency,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.reduce_transparency = v,
                ),
                toggle_row(
                    "app-reduce-motion",
                    "Reduce Motion",
                    "Replace spring transitions and crossfades with immediate updates.",
                    "accessibility animation springs motion",
                    appearance.reduce_motion,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.reduce_motion = v,
                ),
                toggle_row(
                    "app-popularity-dots",
                    "Show track popularity dots",
                    "Display subtle markers next to popular songs on albums.",
                    "tracklist songs dots markers",
                    appearance.show_popularity_dots,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.show_popularity_dots = v,
                ),
                toggle_row(
                    "app-compact-tracklist",
                    "Compact tracklist density",
                    "Tighten vertical row spacing to fit more tracks on screen.",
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
            heading: "Sidebar".into(),
            badge: Some(enabled_badge),
            rows: vec![
                segmented_row(
                    "app-sidebar-default",
                    "Default sidebar state",
                    "Choose how the navigation sidebar opens on launch.",
                    "rail collapsed expanded navigation",
                    appearance.sidebar_default,
                    vec![
                        ("Remember last", SidebarDefaultState::RememberLast),
                        ("Expanded", SidebarDefaultState::Expanded),
                        ("Collapsed", SidebarDefaultState::Collapsed),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_default = v,
                ),
                toggle_row(
                    "app-sb-home",
                    "Home",
                    "Show Home in the sidebar.",
                    "sidebar navigation menu",
                    entries.home,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.home = v,
                ),
                toggle_row(
                    "app-sb-new",
                    "New",
                    "Show New releases and charts in the sidebar.",
                    "sidebar navigation browse",
                    entries.new,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.new = v,
                ),
                toggle_row(
                    "app-sb-radio",
                    "Radio",
                    "Show Radio stations in the sidebar.",
                    "sidebar navigation",
                    entries.radio,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.radio = v,
                ),
                toggle_row(
                    "app-sb-recent",
                    "Recently Added",
                    "Show Recently Added under Library.",
                    "sidebar navigation library",
                    entries.recently_added,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.recently_added = v,
                ),
                toggle_row(
                    "app-sb-artists",
                    "Artists",
                    "Show Artists under Library.",
                    "sidebar navigation library",
                    entries.artists,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.artists = v,
                ),
                toggle_row(
                    "app-sb-albums",
                    "Albums",
                    "Show Albums under Library.",
                    "sidebar navigation library",
                    entries.albums,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.albums = v,
                ),
                toggle_row(
                    "app-sb-songs",
                    "Songs",
                    "Show Songs under Library.",
                    "sidebar navigation library",
                    entries.songs,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.songs = v,
                ),
                toggle_row(
                    "app-sb-made-for-you",
                    "Made For You",
                    "Show personalized mixes under Library.",
                    "sidebar navigation library",
                    entries.made_for_you,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.made_for_you = v,
                ),
                toggle_row(
                    "app-sb-playlists",
                    "All Playlists",
                    "Show All Playlists in the sidebar.",
                    "sidebar navigation playlists",
                    entries.all_playlists,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.all_playlists = v,
                ),
                toggle_row(
                    "app-sb-favorites",
                    "Favorite Songs",
                    "Show Favorite Songs in the sidebar.",
                    "sidebar navigation playlists hearts",
                    entries.favorite_songs,
                    false,
                    theme,
                    cx,
                    |s, v| s.appearance.sidebar_entries.favorite_songs = v,
                ),
            ],
        },
    ]
}

fn build_lyrics(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let lyrics = app.app_settings().lyrics.clone();

    vec![SettingGroupSpec {
        heading: "Lyrics & Queue".into(),
        badge: None,
        rows: vec![
            segmented_row(
                "lyr-highlight",
                "Highlighting style",
                "Sweep through letters using Apple Music’s word and syllable timing.",
                "lyrics karaoke syllable sync ttml",
                lyrics.highlight_mode,
                vec![
                    ("Letter-by-letter", LyricHighlightMode::WordByWord),
                    ("Line-by-line", LyricHighlightMode::LineByLine),
                ],
                false,
                theme,
                cx,
                |s, v| s.lyrics.highlight_mode = v,
            ),
            segmented_row(
                "lyr-text-size",
                "Lyrics text size",
                "Adjust the typography scale in the floating lyrics panel.",
                "lyrics font scale typography",
                lyrics.text_size,
                vec![
                    ("Small", LyricTextSize::Small),
                    ("Default", LyricTextSize::Default),
                    ("Large", LyricTextSize::Large),
                ],
                false,
                theme,
                cx,
                |s, v| s.lyrics.text_size = v,
            ),
            segmented_row(
                "lyr-alignment",
                "Lyrics alignment",
                "Align lyric lines along the left edge or center them.",
                "lyrics layout left center",
                lyrics.alignment,
                vec![
                    ("Left", LyricAlignment::Left),
                    ("Centered", LyricAlignment::Centered),
                ],
                false,
                theme,
                cx,
                |s, v| s.lyrics.alignment = v,
            ),
            toggle_row(
                "lyr-translations",
                "Show translations & romanization",
                "Display secondary translated or romanized lines when provided.",
                "lyrics language subtitles",
                lyrics.show_translations,
                false,
                theme,
                cx,
                |s, v| s.lyrics.show_translations = v,
            ),
            segmented_row(
                "lyr-companion-tab",
                "Default companion tab",
                "Choose whether the right panel opens to Lyrics or Playing Next.",
                "queue lyrics panel sidebar",
                lyrics.default_companion_tab,
                vec![
                    ("Remember last", CompanionDefaultTab::RememberLast),
                    ("Lyrics", CompanionDefaultTab::Lyrics),
                    ("Queue", CompanionDefaultTab::Queue),
                ],
                false,
                theme,
                cx,
                |s, v| s.lyrics.default_companion_tab = v,
            ),
        ],
    }]
}

fn build_keybindings(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let keys = app.app_settings().keybindings.clone();

    vec![
        SettingGroupSpec {
            heading: "Controls".into(),
            badge: None,
            rows: vec![
                segmented_row(
                    "kb-seek-step",
                    "Seek step",
                    "Amount of time skipped when pressing Left or Right arrow keys.",
                    "keyboard scrub jump seconds",
                    keys.seek_step_secs,
                    vec![("5s", 5), ("10s", 10), ("15s", 15), ("30s", 30)],
                    false,
                    theme,
                    cx,
                    |s, v| s.keybindings.seek_step_secs = v,
                ),
                segmented_row(
                    "kb-vol-step",
                    "Volume step",
                    "Volume change per press of the - or = keys.",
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
            heading: "Shortcuts".into(),
            badge: None,
            rows: vec![
                SettingRowSpec::new(
                    "Play / Pause",
                    "Toggle playback for the active track.",
                    "shortcut hotkey space transport playback",
                    keycap_group(&["Space"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Seek Back / Forward",
                    "Jump backward or forward by your configured seek step.",
                    "shortcut hotkey arrows scrub playback",
                    keycap_group(&["←", "/", "→"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Volume Down / Up",
                    "Adjust playback volume by your configured volume step.",
                    "shortcut hotkey minus plus sound playback",
                    keycap_group(&["-", "/", "="], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Mute / Unmute",
                    "Silence playback or restore the previous volume.",
                    "shortcut hotkey mute sound volume",
                    keycap_group(&["M"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Shuffle",
                    "Toggle shuffle order for the current queue.",
                    "shortcut hotkey random playback",
                    keycap_group(&["S"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Repeat",
                    "Cycle between Off, Repeat All, and Repeat One.",
                    "shortcut hotkey loop playback",
                    keycap_group(&["R"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Global Search",
                    "Focus the sidebar search field from anywhere.",
                    "shortcut hotkey find navigation",
                    keycap_group(
                        &[if cfg!(target_os = "macos") {
                            "⌘F"
                        } else {
                            "Ctrl+F"
                        }],
                        theme,
                    ),
                    theme,
                ),
                SettingRowSpec::new(
                    "Fullscreen Player",
                    "Show or hide the fullscreen player.",
                    "shortcut hotkey fullscreen now playing",
                    keycap_group(
                        &[if cx.platform_info().is_mac() {
                            "⌘⇧F"
                        } else {
                            "Ctrl+Shift+F"
                        }],
                        theme,
                    ),
                    theme,
                ),
                SettingRowSpec::new(
                    "Toggle Lyrics",
                    "Show or hide the synced lyrics companion panel.",
                    "shortcut hotkey panel navigation",
                    keycap_group(&["L"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Toggle Queue",
                    "Show or hide the Playing Next queue panel.",
                    "shortcut hotkey up next navigation",
                    keycap_group(&["Q"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Toggle Appearance",
                    "Quickly switch between dark and light appearance.",
                    "shortcut hotkey theme navigation",
                    keycap_group(&["T"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Open Settings",
                    "Open or dismiss the Settings panel.",
                    "shortcut hotkey preferences navigation",
                    keycap_group(&["⌘,"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Focus Settings Search",
                    "Jump straight to the search box while Settings is open.",
                    "shortcut hotkey filter slash navigation",
                    keycap_group(&["/"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    "Close / Back",
                    "Dismiss the active sheet or return to the previous view.",
                    "shortcut hotkey escape dismiss navigation",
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
        playback.quality,
        vec![
            (
                lossless_segment_label(
                    "Hi-Res Lossless",
                    playback.quality == StereoQuality::HiResLossless,
                    theme,
                ),
                StereoQuality::HiResLossless,
            ),
            (
                lossless_segment_label(
                    "Lossless",
                    playback.quality == StereoQuality::Lossless,
                    theme,
                ),
                StereoQuality::Lossless,
            ),
            (
                div().child("High Quality").into_any_element(),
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
        playback.atmos,
        vec![
            (SharedString::from("Automatic"), AtmosMode::Automatic),
            (SharedString::from("Always On"), AtmosMode::AlwaysOn),
            (SharedString::from("Off"), AtmosMode::Off),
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
        heading: "Audio & Quality".into(),
        badge: None,
        rows: vec![
            SettingRowSpec::new(
                "Audio Quality",
                "Used when Dolby Atmos is off or unavailable on the active output.",
                "lossless hi-res alac hires bitrate streaming",
                quality_control,
                theme,
            ),
            SettingRowSpec::new_rich(
                atmos_title,
                "Automatic uses Spatial Audio on compatible outputs and headphones.",
                "Dolby Atmos Automatic uses Spatial Audio on compatible outputs and headphones. spatial surround ec3 joc",
                atmos_control,
                theme,
            ),
            segmented_row(
                "aud-renderer",
                "Atmos Renderer",
                "Falls back to Custom when system spatial audio is unavailable.",
                "spatial decoder native custom",
                playback.renderer,
                vec![
                    ("Native", AtmosRenderer::Native),
                    ("Custom", AtmosRenderer::Custom),
                ],
                false,
                theme,
                cx,
                |s, v| s.playback.renderer = v,
            ),
            toggle_row(
                "aud-sound-check",
                "Sound Check",
                "Automatically level track loudness when metadata is available.",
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
    let entity = cx.entity();

    let crossfade_selected = SharedString::from(behavior.crossfade_secs.to_string());
    let crossfade_options = vec![
        SelectOption::new("2", "2s"),
        SelectOption::new("4", "4s"),
        SelectOption::new("6", "6s"),
        SelectOption::new("8", "8s"),
        SelectOption::new("12", "12s"),
    ];

    vec![SettingGroupSpec {
        heading: "Playback".into(),
        badge: None,
        rows: vec![
            toggle_row(
                "pb-crossfade",
                "Crossfade between tracks",
                "Smoothly blend the end of one song into the start of the next.",
                "gapless transition blend",
                behavior.crossfade_enabled,
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.crossfade_enabled = v,
            ),
            SettingRowSpec::new(
                "Crossfade duration",
                "Overlap length when crossfading consecutive tracks.",
                "seconds transition blend",
                SettingsSelect::new(
                    "pb-crossfade-secs",
                    crossfade_selected,
                    crossfade_options,
                    theme,
                    move |value, _, cx| {
                        if let Ok(secs) = value.as_ref().parse::<u8>() {
                            entity.update(cx, |app, cx| {
                                let mut settings = app.app_settings().clone();
                                settings.playback_behavior.crossfade_secs = secs.clamp(1, 12);
                                app.update_app_settings(settings, cx);
                            });
                        }
                    },
                )
                .min_width(px(96.))
                .disabled(!behavior.crossfade_enabled),
                theme,
            ),
            toggle_row(
                "pb-autoplay",
                "Autoplay similar music",
                "Continue with related songs when your queue reaches the end.",
                "infinity radio queue recommendations",
                behavior.autoplay_similar,
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.autoplay_similar = v,
            ),
            toggle_row(
                "pb-prev-restart",
                "Previous button restarts track after 3s",
                "Pressing Previous returns to 0:00 once past three seconds.",
                "skip back rewind transport",
                behavior.previous_restarts_track,
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.previous_restarts_track = v,
            ),
            segmented_row(
                "pb-track-click",
                "Clicking a track",
                "Replace the queue with the surrounding list or play only that song.",
                "queue play double click selection",
                behavior.track_click_behavior,
                vec![
                    ("Replace queue", TrackClickBehavior::ReplaceQueue),
                    ("Play song only", TrackClickBehavior::PlaySongOnly),
                ],
                false,
                theme,
                cx,
                |s, v| s.playback_behavior.track_click_behavior = v,
            ),
        ],
    }]
}

fn format_balance(balance: i8) -> SharedString {
    if balance == 0 {
        "Center".into()
    } else if balance < 0 {
        format!("L {}%", balance.unsigned_abs()).into()
    } else {
        format!("R {balance}%").into()
    }
}

fn format_preamp(db: i8) -> SharedString {
    if db > 0 {
        format!("+{db} dB").into()
    } else {
        format!("{db} dB").into()
    }
}

fn eq_preset_value(preset: EqPreset) -> &'static str {
    match preset {
        EqPreset::Flat => "flat",
        EqPreset::Acoustic => "acoustic",
        EqPreset::BassBooster => "bass_booster",
        EqPreset::Classical => "classical",
        EqPreset::Electronic => "electronic",
        EqPreset::LateNight => "late_night",
        EqPreset::Vocal => "vocal",
        EqPreset::Custom => "custom",
    }
}

fn parse_eq_preset(value: &str) -> EqPreset {
    match value {
        "acoustic" => EqPreset::Acoustic,
        "bass_booster" => EqPreset::BassBooster,
        "classical" => EqPreset::Classical,
        "electronic" => EqPreset::Electronic,
        "late_night" => EqPreset::LateNight,
        "vocal" => EqPreset::Vocal,
        "custom" => EqPreset::Custom,
        _ => EqPreset::Flat,
    }
}

fn build_output(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let output = app.app_settings().output.clone();

    let device_selected: SharedString = output
        .output_device
        .clone()
        .unwrap_or_else(|| "system_default".to_owned())
        .into();
    let mut device_options = vec![SelectOption::new("system_default", "System Default")];
    if let Some(custom) = &output.output_device {
        device_options.push(SelectOption::new(custom.clone(), custom.clone()));
    }
    let device_entity = cx.entity();

    let balance = output.balance;
    let bal_left_entity = cx.entity();
    let bal_center_entity = cx.entity();
    let bal_right_entity = cx.entity();
    let balance_control = div()
        .p(px(3.))
        .rounded(rems(0.5625))
        .bg(theme.settings_control_bg)
        .border_1()
        .border_color(theme.settings_card_border)
        .flex()
        .items_center()
        .gap(px(2.))
        .child(
            SettingsOptionPill::new("out-bal-left", "−", false, theme, move |_, _, cx| {
                bal_left_entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.balance = (settings.output.balance - 10).clamp(-100, 100);
                    app.update_app_settings(settings, cx);
                });
            })
            .disabled(balance <= -100),
        )
        .child(SettingsOptionPill::new(
            "out-bal-center",
            format_balance(balance),
            balance == 0,
            theme,
            move |_, _, cx| {
                bal_center_entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.balance = 0;
                    app.update_app_settings(settings, cx);
                });
            },
        ))
        .child(
            SettingsOptionPill::new("out-bal-right", "+", false, theme, move |_, _, cx| {
                bal_right_entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.balance = (settings.output.balance + 10).clamp(-100, 100);
                    app.update_app_settings(settings, cx);
                });
            })
            .disabled(balance >= 100),
        );

    let eq_entity = cx.entity();
    let eq_options = vec![
        SelectOption::new("flat", "Flat"),
        SelectOption::new("acoustic", "Acoustic"),
        SelectOption::new("bass_booster", "Bass Booster"),
        SelectOption::new("classical", "Classical"),
        SelectOption::new("electronic", "Electronic"),
        SelectOption::new("late_night", "Late Night"),
        SelectOption::new("vocal", "Vocal"),
        SelectOption::new("custom", "Custom"),
    ];

    let preamp = output.eq_preamp_db;
    let preamp_down_entity = cx.entity();
    let preamp_reset_entity = cx.entity();
    let preamp_up_entity = cx.entity();
    let preamp_control = div()
        .p(px(3.))
        .rounded(rems(0.5625))
        .bg(theme.settings_control_bg)
        .border_1()
        .border_color(theme.settings_card_border)
        .flex()
        .items_center()
        .gap(px(2.))
        .when(!output.eq_enabled, |el| el.opacity(0.55))
        .child(
            SettingsOptionPill::new("out-preamp-down", "−", false, theme, move |_, _, cx| {
                preamp_down_entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.eq_preamp_db =
                        (settings.output.eq_preamp_db - 3).clamp(-12, 12);
                    app.update_app_settings(settings, cx);
                });
            })
            .disabled(!output.eq_enabled || preamp <= -12),
        )
        .child(
            SettingsOptionPill::new(
                "out-preamp-val",
                format_preamp(preamp),
                preamp == 0 && output.eq_enabled,
                theme,
                move |_, _, cx| {
                    preamp_reset_entity.update(cx, |app, cx| {
                        let mut settings = app.app_settings().clone();
                        settings.output.eq_preamp_db = 0;
                        app.update_app_settings(settings, cx);
                    });
                },
            )
            .disabled(!output.eq_enabled),
        )
        .child(
            SettingsOptionPill::new("out-preamp-up", "+", false, theme, move |_, _, cx| {
                preamp_up_entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.eq_preamp_db =
                        (settings.output.eq_preamp_db + 3).clamp(-12, 12);
                    app.update_app_settings(settings, cx);
                });
            })
            .disabled(!output.eq_enabled || preamp >= 12),
        );

    vec![
        SettingGroupSpec {
            heading: "Output Device".into(),
            badge: None,
            rows: vec![
                SettingRowSpec::new(
                    "Output device",
                    "Audio hardware endpoint used for playback.",
                    "dac speaker headphones coreaudio",
                    SettingsSelect::new(
                        "out-device",
                        device_selected,
                        device_options,
                        theme,
                        move |value, _, cx| {
                            device_entity.update(cx, |app, cx| {
                                let mut settings = app.app_settings().clone();
                                settings.output.output_device =
                                    if value.as_ref() == "system_default" {
                                        None
                                    } else {
                                        Some(value.to_string())
                                    };
                                app.update_app_settings(settings, cx);
                            });
                        },
                    )
                    .min_width(px(164.)),
                    theme,
                ),
                toggle_row(
                    "out-exclusive",
                    "Exclusive / Hog mode",
                    "Take direct hardware control to bypass the OS mixer when supported.",
                    "bitperfect hog dac mixer",
                    output.exclusive_mode,
                    false,
                    theme,
                    cx,
                    |s, v| s.output.exclusive_mode = v,
                ),
                toggle_row(
                    "out-sample-rate",
                    "Auto sample-rate switching",
                    "Match DAC sample rate to each track's native PCM rate.",
                    "khz bitperfect lossless dac",
                    output.auto_sample_rate,
                    false,
                    theme,
                    cx,
                    |s, v| s.output.auto_sample_rate = v,
                ),
                toggle_row(
                    "out-mono",
                    "Mono audio downmix",
                    "Combine left and right stereo channels into a single mono feed.",
                    "accessibility stereo channel downmix",
                    output.mono_audio,
                    false,
                    theme,
                    cx,
                    |s, v| s.output.mono_audio = v,
                ),
                SettingRowSpec::new(
                    "Channel balance",
                    "Shift stereo output toward the left or right channel.",
                    "pan stereo left right",
                    balance_control,
                    theme,
                ),
            ],
        },
        SettingGroupSpec {
            heading: "Equalizer".into(),
            badge: None,
            rows: vec![
                toggle_row(
                    "out-eq-enabled",
                    "Enable Equalizer",
                    "Apply a 10-band graphic EQ curve to stereo playback.",
                    "eq dsp tone bass treble",
                    output.eq_enabled,
                    false,
                    theme,
                    cx,
                    |s, v| s.output.eq_enabled = v,
                ),
                SettingRowSpec::new(
                    "Preset",
                    "Select a tonal curve preset for the equalizer.",
                    "eq acoustic bass classical electronic vocal",
                    SettingsSelect::new(
                        "out-eq-preset",
                        eq_preset_value(output.eq_preset),
                        eq_options,
                        theme,
                        move |value, _, cx| {
                            eq_entity.update(cx, |app, cx| {
                                let mut settings = app.app_settings().clone();
                                settings.output.eq_preset = parse_eq_preset(value.as_ref());
                                app.update_app_settings(settings, cx);
                            });
                        },
                    )
                    .min_width(px(148.))
                    .disabled(!output.eq_enabled),
                    theme,
                ),
                SettingRowSpec::new(
                    "Preamp",
                    "Adjust overall EQ gain headroom in 3 dB steps.",
                    "eq gain db headroom",
                    preamp_control,
                    theme,
                ),
            ],
        },
    ]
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
        SelectOption::new("recently_added", "Recently Added"),
        SelectOption::new("title", "Title"),
        SelectOption::new("artist", "Artist"),
    ];

    vec![SettingGroupSpec {
        heading: "Library".into(),
        badge: None,
        rows: vec![
            toggle_row(
                "lib-auto-add-fav",
                "Automatically add favorites to Library",
                "Save songs to your library when you favorite them.",
                "favorite star love save collection",
                library.auto_add_favorites_to_library,
                false,
                theme,
                cx,
                |s, v| s.library.auto_add_favorites_to_library = v,
            ),
            SettingRowSpec::new(
                "Default library sort",
                "Ordering applied when opening Albums, Artists, or Songs.",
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
                .min_width(px(156.)),
                theme,
            ),
            toggle_row(
                "lib-group-compilations",
                "Group compilations under Various Artists",
                "Keep multi-artist soundtracks and anthologies grouped together.",
                "soundtrack albums artists",
                library.group_compilations,
                false,
                theme,
                cx,
                |s, v| s.library.group_compilations = v,
            ),
            toggle_row(
                "lib-ignore-articles",
                "Ignore leading \"The\" / \"A\" when sorting",
                "Sort titles and artists without leading English articles.",
                "alphabetical sort articles",
                library.ignore_leading_articles,
                false,
                theme,
                cx,
                |s, v| s.library.ignore_leading_articles = v,
            ),
            segmented_row(
                "lib-search-scope",
                "Default search scope",
                "Choose whether global search prioritizes Apple Music or your library.",
                "catalog filter query search",
                library.default_search_scope,
                vec![
                    ("Apple Music", SearchScope::AppleMusic),
                    ("Your Library", SearchScope::Library),
                ],
                false,
                theme,
                cx,
                |s, v| s.library.default_search_scope = v,
            ),
        ],
    }]
}

fn build_integrations(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let integrations = app.app_settings().integrations.clone();

    vec![SettingGroupSpec {
        heading: "Integrations & Privacy".into(),
        badge: None,
        rows: vec![
            toggle_row(
                "int-discord-rpc",
                "Discord Rich Presence",
                "Share your currently playing track and album in your Discord status.",
                "activity status presence",
                integrations.discord_rpc,
                false,
                theme,
                cx,
                |s, v| s.integrations.discord_rpc = v,
            ),
            toggle_row(
                "int-discord-hide-paused",
                "Hide Discord status when paused",
                "Clear your Discord activity automatically while playback is paused.",
                "presence idle paused",
                integrations.discord_hide_when_paused,
                !integrations.discord_rpc,
                theme,
                cx,
                |s, v| s.integrations.discord_hide_when_paused = v,
            ),
            toggle_row(
                "int-scrobbling",
                "Last.fm / ListenBrainz scrobbling",
                "Submit completed plays to your connected scrobbling service.",
                "lastfm listenbrainz history tracking",
                integrations.scrobbling_enabled,
                false,
                theme,
                cx,
                |s, v| s.integrations.scrobbling_enabled = v,
            ),
            toggle_row(
                "int-listening-history",
                "Save listening history",
                "Show songs you play in Cortland’s queue history.",
                "recommendations personal history privacy",
                integrations.use_listening_history,
                false,
                theme,
                cx,
                |s, v| s.integrations.use_listening_history = v,
            ),
            toggle_row(
                "int-private-session",
                "Private listening session",
                "Pause local history and session saves until you turn this off or quit. Apple Music may still record plays.",
                "incognito privacy anonymous",
                integrations.private_session,
                false,
                theme,
                cx,
                |s, v| s.integrations.private_session = v,
            ),
        ],
    }]
}

fn build_storage(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let storage = app.app_settings().storage.clone();
    let cache_entity = cx.entity();
    let clear_entity = cx.entity();
    let reset_entity = cx.entity();

    let cache_selected = SharedString::from(storage.max_audio_cache_mb.to_string());
    let cache_options = vec![
        SelectOption::new("512", "512 MB"),
        SelectOption::new("1024", "1 GB"),
        SelectOption::new("2048", "2 GB"),
        SelectOption::new("5120", "5 GB"),
        SelectOption::new("10240", "10 GB"),
    ];

    let (account_title, account_status) = if app.is_live_connected() {
        ("Apple Music", "Connected")
    } else if app.is_demo_mode() {
        ("Offline Demo", "Demo settings reset when you quit")
    } else {
        ("Local Library", "Local catalog")
    };

    vec![SettingGroupSpec {
        heading: "Storage & Account".into(),
        badge: None,
        rows: vec![
            SettingRowSpec::new(
                "Max audio cache size",
                "Disk space reserved for recently streamed tracks.",
                "disk storage offline cache mb gb",
                SettingsSelect::new(
                    "sto-cache-size",
                    cache_selected,
                    cache_options,
                    theme,
                    move |value, _, cx| {
                        if let Ok(mb) = value.as_ref().parse::<u32>() {
                            cache_entity.update(cx, |app, cx| {
                                let mut settings = app.app_settings().clone();
                                settings.storage.max_audio_cache_mb = mb;
                                app.update_app_settings(settings, cx);
                            });
                        }
                    },
                )
                .min_width(px(120.)),
                theme,
            ),
            SettingRowSpec::new(
                "Artwork cache",
                "Clear cached album covers and artist portraits from memory.",
                "images covers portraits clear memory",
                SettingsActionButton::new(
                    "sto-clear-art",
                    "Clear cache",
                    theme,
                    move |_, _, cx| {
                        clear_entity.update(cx, |app, cx| app.clear_artwork_cache(cx));
                    },
                )
                .icon(CortlandIcon::Trash),
                theme,
            ),
            SettingRowSpec::new(
                account_title,
                account_status,
                "account connection apple music sign in status",
                div()
                    .px(rems(0.5625))
                    .py(rems(0.25))
                    .rounded(rems(0.4375))
                    .bg(theme.settings_control_bg)
                    .border_1()
                    .border_color(theme.settings_card_border)
                    .font(ui_font())
                    .font_weight(FontWeight::MEDIUM)
                    .text_size(rems(0.75))
                    .text_color(if app.is_live_connected() {
                        theme.text_primary
                    } else {
                        theme.text_secondary
                    })
                    .child(if app.is_live_connected() {
                        "Connected"
                    } else if app.is_demo_mode() {
                        "Demo"
                    } else {
                        "Local"
                    }),
                theme,
            ),
            SettingRowSpec::new(
                "Reset all settings",
                "Restore every Cortland preference across all categories to defaults.",
                "factory reset defaults restore",
                SettingsActionButton::new("sto-reset-all", "Reset all", theme, move |_, _, cx| {
                    reset_entity.update(cx, |app, cx| app.reset_all_settings(cx));
                })
                .icon(CortlandIcon::RotateCcw)
                .destructive(true),
                theme,
            ),
            SettingRowSpec::new(
                "About Cortland",
                "Atmospheric Liquid Glass Apple Music client.",
                "version build info about",
                div()
                    .font(tabular_sans_font())
                    .text_size(rems(0.8125))
                    .text_color(theme.text_secondary)
                    .child(format!("v{}", env!("CARGO_PKG_VERSION"))),
                theme,
            ),
        ],
    }]
}
