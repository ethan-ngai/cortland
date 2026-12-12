use super::section_title;
use crate::{
    app::CortlandApp,
    assets::CortlandIcon,
    components::{
        glass::icon_wh,
        settings_controls::{
            SelectOption, SettingsActionButton, SettingsKeycap, SettingsSegmented, SettingsSelect,
            SettingsToggle, settings_card, settings_row, settings_row_rich,
            settings_section_header,
        },
    },
    metadata::search_key,
    theme::{CortlandTheme, tabular_sans_font, ui_font},
};
use cortland_core::{
    AccentMode, AppSettings, AtmosMode, AtmosRenderer, CompanionDefaultTab, FavoriteIconStyle,
    LibrarySortOrder, LyricAlignment, LyricHighlightMode, LyricTextSize, NotificationMode,
    SearchScope, SettingsSection, SidebarDefaultState, SidebarVisibility, StartupBehavior,
    StereoQuality, ThemePreference, TrackClickBehavior,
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
        search_text: &'static str,
        control: impl IntoElement,
        theme: CortlandTheme,
    ) -> Self {
        Self {
            search_text: search_text.to_owned(),
            element: settings_row_rich(title, description, control, theme).into_any_element(),
        }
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
        .map(|group| render_group(group.heading, group.badge, group.rows, theme))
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
    vec![
        SettingGroupSpec {
            heading: crate::labels::GENERAL.text().into(),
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
                    "gen-idle-sleep",
                    "Prevent sleep while playing",
                    "Ask the system to stay awake during playback. The display can still turn off.",
                    "power idle awake",
                    general.prevent_sleep_while_playing,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.prevent_sleep_while_playing = v,
                ),
                segmented_row(
                    "gen-track-banners",
                    "Track change notifications",
                    "Show the song and artist in a system banner. Private listening silences banners.",
                    "alerts notifications",
                    general.track_notifications,
                    vec![
                        ("Off", NotificationMode::Off),
                        ("In background", NotificationMode::WhenUnfocused),
                        ("Always", NotificationMode::Always),
                    ],
                    false,
                    theme,
                    cx,
                    |s, v| s.general.track_notifications = v,
                ),
                toggle_row(
                    "gen-explicit",
                    "Skip explicit songs",
                    "Hide marked songs and albums in search and discovery. Skip marked songs during playback. Unrated audio, live broadcasts and videos can still contain explicit content.",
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
            heading: "Confirmations".into(),
            badge: None,
            rows: vec![
                toggle_row(
                    "gen-confirm-queue",
                    "Confirm before clearing a queue section",
                    "Ask before clearing upcoming songs or local listening history.",
                    "queue prompt dialog",
                    general.confirm_clear_queue,
                    false,
                    theme,
                    cx,
                    |s, v| s.general.confirm_clear_queue = v,
                ),
                SettingRowSpec::new(
                    "Playlist deletion",
                    "Cortland always asks before deleting a playlist.",
                    "confirm remove library",
                    div()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .child("Always ask"),
                    theme,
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
            heading: crate::labels::APPEARANCE.text().into(),
            badge: None,
            rows: vec![
                segmented_row(
                    "app-theme-mode",
                    "Theme mode",
                    "Match system appearance or lock Cortland to dark or light.",
                    "appearance dark light system theme color scheme",
                    appearance.theme_mode,
                    vec![
                        (crate::labels::SYSTEM.text(), ThemePreference::System),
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
                    crate::labels::HOME.text(),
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
                    crate::labels::NEW_MUSIC.text(),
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
                    crate::labels::RADIO.text(),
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
                    crate::labels::RECENT.text(),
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
                    crate::labels::ARTISTS.text(),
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
                    crate::labels::ALBUMS.text(),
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
                    crate::labels::SONGS.text(),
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
                    crate::labels::MADE_FOR_YOU.text(),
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
                    crate::labels::ALL_PLAYLISTS.text(),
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
                    crate::labels::FAVORITES.text(),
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
        heading: crate::labels::LYRICS_QUEUE.text().into(),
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
                    (crate::labels::LYRICS.text(), CompanionDefaultTab::Lyrics),
                    (crate::labels::QUEUE.text(), CompanionDefaultTab::Queue),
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
            heading: crate::labels::CONTROLS.text().into(),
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
                    crate::labels::PLAY_PAUSE.text(),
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
                    crate::labels::TOGGLE_MUTE.text(),
                    "Silence playback or restore the previous volume.",
                    "shortcut hotkey mute sound volume",
                    keycap_group(&["M"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    crate::labels::SHUFFLE.text(),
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
                    crate::labels::TOGGLE_LYRICS.text(),
                    "Show or hide the synced lyrics companion panel.",
                    "shortcut hotkey panel navigation",
                    keycap_group(&["L"], theme),
                    theme,
                ),
                SettingRowSpec::new(
                    crate::labels::TOGGLE_QUEUE.text(),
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
        heading: crate::labels::QUALITY.text().into(),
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
    let owner = cx.entity();
    let disabled = !app.supports_playback_settings();
    let duration = SettingsSelect::new(
        "crossfade-seconds",
        behavior.crossfade_secs.to_string(),
        (1..=12)
            .map(|seconds| SelectOption::new(seconds.to_string(), format!("{seconds} s")))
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
    .disabled(disabled || !behavior.crossfade_enabled);
    vec![SettingGroupSpec {
        heading: crate::labels::PLAYBACK.text().into(),
        badge: None,
        rows: vec![
            toggle_row(
                "crossfade-tracks",
                "Crossfade between tracks",
                "Blend compatible stereo songs. Live radio and spatial audio play without overlap.",
                "gapless transition blend overlap",
                behavior.crossfade_enabled,
                disabled,
                theme,
                cx,
                |s, enabled| s.playback_behavior.crossfade_enabled = enabled,
            ),
            SettingRowSpec::new(
                "Crossfade duration",
                "Short songs and late arrivals may use a shorter fade.",
                "transition seconds overlap",
                duration,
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

fn build_output(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    use cortland_core::EqPreset;
    let theme = app.theme();
    let output = &app.app_settings().output;
    let disabled = !app.supports_playback_settings();
    let route = output.output_device.as_deref().unwrap_or_default();
    let available = !route.is_empty() && app.preferences.devices.iter().any(|name| name == route);
    let mut options = vec![SelectOption::new("", "System default")];
    for name in &app.preferences.devices {
        options.push(SelectOption::new(name.clone(), name.clone()));
    }
    if !route.is_empty() && !available {
        options.push(SelectOption::new(
            route.to_owned(),
            format!("{route} (unavailable)"),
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
    .disabled(disabled || (app.preferences.devices.is_empty() && route.is_empty()));
    let mut groups = vec![SettingGroupSpec {
        heading: "Audio Output".into(),
        badge: None,
        rows: vec![
            SettingRowSpec::new(
                "Output device",
                "Applies when the next PCM stream opens. System spatial audio follows the system output.",
                "speaker headphones dac",
                device,
                theme,
            ),
            SettingRowSpec::new(
                "Sample rate",
                "Cortland negotiates a supported rate when opening the audio stream.",
                "automatic khz switching",
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child("Automatic"),
                theme,
            ),
            toggle_row(
                "pcm-exclusive",
                "Exclusive mode",
                if available {
                    "Reserve this device for stereo playback starting with the next stream. Pausing releases it. Other apps may go silent."
                } else {
                    "Choose a connected output device to reserve it for stereo playback."
                },
                "hog mixer wasapi alsa",
                output.exclusive_mode,
                disabled || (!available && !output.exclusive_mode),
                theme,
                cx,
                |settings, enabled| settings.output.exclusive_mode = enabled,
            ),
        ],
    }];
    if disabled {
        groups.push(SettingGroupSpec {
            heading: "Stereo Processing".into(),
            badge: None,
            rows: vec![SettingRowSpec::unavailable(
                "Mono, balance and equalizer",
                "Connect the Apple Music player to adjust stereo output.",
                "eq preamp channels",
                theme,
            )],
        });
        return groups;
    }
    let presets = [
        ("Flat", EqPreset::Flat),
        ("Acoustic", EqPreset::Acoustic),
        ("Bass Booster", EqPreset::BassBooster),
        ("Classical", EqPreset::Classical),
        ("Electronic", EqPreset::Electronic),
        ("Late Night", EqPreset::LateNight),
        ("Vocal", EqPreset::Vocal),
        ("Custom", EqPreset::Custom),
    ];
    let selected = presets
        .iter()
        .find(|(_, preset)| *preset == output.eq_preset)
        .unwrap()
        .0;
    let entity = cx.entity();
    let preset = SettingsSelect::new(
        "stereo-preset",
        selected,
        presets
            .iter()
            .map(|(name, _)| SelectOption::new(*name, *name))
            .collect(),
        theme,
        move |name, _, cx| {
            if let Some((_, preset)) = presets.iter().find(|(label, _)| *label == name.as_ref()) {
                entity.update(cx, |app, cx| {
                    let mut settings = app.app_settings().clone();
                    settings.output.eq_preset = *preset;
                    app.update_app_settings(settings, cx);
                });
            }
        },
    )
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
            .disabled(!output.eq_enabled)
        };
    let mut rows = vec![
        toggle_row(
            "stereo-mono",
            "Mono audio",
            "Mix the left and right channels before applying balance.",
            "downmix stereo",
            output.mono_audio,
            false,
            theme,
            cx,
            |s, v| s.output.mono_audio = v,
        ),
        segmented_row(
            "stereo-balance",
            "Balance",
            "Attenuate one channel without boosting the other.",
            "left right stereo",
            output.balance,
            vec![
                ("L", -100),
                ("L 50", -50),
                ("Center", 0),
                ("R 50", 50),
                ("R", 100),
            ],
            false,
            theme,
            cx,
            |s, v| s.output.balance = v,
        ),
        toggle_row(
            "stereo-eq",
            "Equalizer",
            "Stereo PCM only. Native spatial streams bypass these controls.",
            "eq stereo bands",
            output.eq_enabled,
            false,
            theme,
            cx,
            |s, v| s.output.eq_enabled = v,
        ),
        SettingRowSpec::new(
            "Preset",
            "Choose a tone curve or edit ten frequency bands.",
            "flat acoustic bass vocal custom",
            preset,
            theme,
        ),
        SettingRowSpec::new(
            "Preamp",
            "Applied after reserving headroom for boosted bands. High levels can clip.",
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
            rows.push(SettingRowSpec::new(
                label,
                "Adjust this frequency band.",
                "custom equalizer",
                level(label, output.eq_bands_db[i], Some(i), cx),
                theme,
            ));
        }
    }
    groups.push(SettingGroupSpec {
        heading: "Stereo Processing".into(),
        badge: None,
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

    vec![SettingGroupSpec {
        heading: crate::labels::LIBRARY.text().into(),
        badge: None,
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
            segmented_row(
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
            ),
        ],
    }]
}

fn build_integrations(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let integrations = app.app_settings().integrations.clone();

    vec![SettingGroupSpec {
        heading: crate::labels::PRIVACY_INTEGRATIONS.text().into(),
        badge: None,
        rows: vec![
            if app.preferences.discord_available {
                toggle_row(
                    "int-discord",
                    "Discord Rich Presence",
                    crate::labels::DISCORD_HELP.text(),
                    "presence status",
                    integrations.discord_rpc,
                    false,
                    theme,
                    cx,
                    |s, v| s.integrations.discord_rpc = v,
                )
            } else {
                SettingRowSpec::unavailable(
                    "Discord Rich Presence",
                    crate::labels::DISCORD_SETUP.text(),
                    "presence status",
                    theme,
                )
            },
            toggle_row(
                "int-discord-paused",
                crate::labels::HIDE_PAUSED.text(),
                crate::labels::HIDE_PAUSED_HELP.text(),
                "presence paused activity",
                integrations.discord_hide_when_paused,
                !integrations.discord_rpc,
                theme,
                cx,
                |s, v| s.integrations.discord_hide_when_paused = v,
            ),
            if app.preferences.listenbrainz_available {
                toggle_row(
                    "int-listens",
                    crate::labels::LISTENS.text(),
                    crate::labels::LISTENS_HELP.text(),
                    "history tracking",
                    integrations.scrobbling_enabled,
                    false,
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
            toggle_row(
                "int-listening-history",
                crate::labels::SAVE_HISTORY.text(),
                crate::labels::SAVE_HISTORY_HELP.text(),
                "recommendations personal history privacy",
                integrations.use_listening_history,
                false,
                theme,
                cx,
                |s, v| s.integrations.use_listening_history = v,
            ),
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
        ],
    }]
}

fn build_storage(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Vec<SettingGroupSpec> {
    let theme = app.theme();
    let clear_entity = cx.entity();
    let reset_entity = cx.entity();

    let (account_title, account_status) = if app.is_live_connected() {
        ("Apple Music", crate::labels::CONNECTED.text())
    } else if app.is_demo_mode() {
        (crate::labels::DEMO.text(), crate::labels::DEMO_RESET.text())
    } else {
        (
            crate::labels::LOCAL.text(),
            crate::labels::LOCAL_CATALOG.text(),
        )
    };

    vec![SettingGroupSpec {
        heading: crate::labels::STORAGE.text().into(),
        badge: None,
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
                        crate::labels::CONNECTED.text()
                    } else if app.is_demo_mode() {
                        crate::labels::SHORT_DEMO.text()
                    } else {
                        crate::labels::SHORT_LOCAL.text()
                    }),
                theme,
            ),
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
    }]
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
