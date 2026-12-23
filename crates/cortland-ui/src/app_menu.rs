use super::*;
use crate::components::item_menu::MenuAction;
use cortland_core::{SettingsSection, media_session::MediaCommand};
use gpui_kit::base::input::{Copy, Cut, Paste, Redo, SelectAll, Undo};

#[derive(Clone, Copy)]
pub enum AccountAction {
    Reconnect,
    Switch,
    Disconnect,
}

pub(super) enum AccountHandler {
    Profile {
        managed: bool,
        profile: Option<std::path::PathBuf>,
        run: Box<dyn Fn(AccountAction) -> CoreResult<()>>,
    },
    Session(Box<dyn FnOnce()>),
}

impl AccountHandler {
    fn supports(&self, action: AccountAction) -> bool {
        match self {
            Self::Session(_) => matches!(action, AccountAction::Disconnect),
            Self::Profile {
                managed, profile, ..
            } => matches!(action, AccountAction::Reconnect) || (!managed && profile.is_some()),
        }
    }

    /// Return true only when the caller should quit. Keep the current
    /// connection during a switch or a failed launch.
    fn perform(slot: &mut Option<Self>, action: AccountAction) -> CoreResult<bool> {
        let Some(handler) = slot.take() else {
            return Ok(false);
        };
        if !handler.supports(action) {
            *slot = Some(handler);
            return Ok(false);
        }
        match handler {
            Self::Session(disconnect) => disconnect(),
            Self::Profile { ref run, .. } => {
                let result = run(action);
                if result.is_err() || matches!(action, AccountAction::Switch) {
                    *slot = Some(handler);
                    return result.map(|()| false);
                }
            }
        }
        Ok(true)
    }
}

actions!(
    cortland_menu,
    [
        Settings,
        NewPlaylist,
        Find,
        Back,
        Forward,
        Sidebar,
        NowPlaying,
        FullscreenPlayer,
        MiniPlayer,
        Lyrics,
        Queue,
        PlayPause,
        Stop,
        NextTrack,
        PreviousTrack,
        Shuffle,
        Repeat,
        SeekBack,
        SeekForward,
        Mute,
        VolumeUp,
        VolumeDown,
        PlayAllSongs,
        ShuffleAllSongs,
        CancelLibraryPlay,
        RefreshLibrary,
        LibrarySongs,
        LibraryAlbums,
        LibraryArtists,
        Playlists,
        FavoriteSongs,
        AccountSettings,
        SwitchAccount,
        Disconnect,
        KeyboardShortcuts,
        CloseWindow,
        Minimize,
        Zoom,
        Quit,
    ]
);

actions!(
    cortland_menu,
    [Hide, HideOthers, ShowAll, FocusMenuBar, LeaveMenuBar]
);

pub fn install_app_menu(cx: &mut App) {
    let primary = if cfg!(target_os = "macos") {
        "cmd"
    } else {
        "ctrl"
    };
    let bindings: [(&str, Box<dyn Action>); 18] = [
        (",", Box::new(Settings)),
        ("n", Box::new(NewPlaylist)),
        ("f", Box::new(Find)),
        ("r", Box::new(RefreshLibrary)),
        ("[", Box::new(Back)),
        ("]", Box::new(Forward)),
        ("l", Box::new(NowPlaying)),
        ("shift-f", Box::new(FullscreenPlayer)),
        ("shift-m", Box::new(MiniPlayer)),
        ("alt-l", Box::new(Lyrics)),
        ("alt-u", Box::new(Queue)),
        (".", Box::new(Stop)),
        ("left", Box::new(PreviousTrack)),
        ("right", Box::new(NextTrack)),
        ("up", Box::new(VolumeUp)),
        ("down", Box::new(VolumeDown)),
        ("w", Box::new(CloseWindow)),
        ("q", Box::new(Quit)),
    ];
    let bindings = bindings.map(|(key, action)| {
        KeyBinding::load(&format!("{primary}-{key}"), action, None, false, None, cx)
            .expect("valid menu shortcut")
    });
    cx.bind_keys(bindings);
    if !cfg!(target_os = "macos") {
        cx.bind_keys([
            KeyBinding::new("f10", FocusMenuBar, None),
            KeyBinding::new("escape", LeaveMenuBar, Some(MENU_CONTEXT)),
        ]);
    }
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-m", Minimize, None),
        KeyBinding::new("cmd-h", Hide, None),
        KeyBinding::new("cmd-alt-h", HideOthers, None),
    ]);

    cx.on_action(|_: &Quit, cx| cx.quit());
    cx.on_action(|_: &CloseWindow, cx| with_active_window(cx, |w| w.remove_window()));
    cx.on_action(|_: &Minimize, cx| with_active_window(cx, |w| w.minimize_window()));
    cx.on_action(|_: &Zoom, cx| with_active_window(cx, |w| w.zoom_window()));
    #[cfg(target_os = "macos")]
    {
        cx.on_action(|_: &Hide, cx| cx.hide());
        cx.on_action(|_: &HideOthers, cx| cx.hide_other_apps());
        cx.on_action(|_: &ShowAll, cx| cx.unhide_other_apps());
        cx.set_menus(menus(true));
    }
}

fn with_active_window(cx: &mut App, run: impl FnOnce(&mut Window) + 'static) {
    if let Some(active) = cx.active_window() {
        // Global actions can run while their originating window is borrowed.
        cx.defer(move |cx| {
            let _ = active.update(cx, |_, window, _| run(window));
        });
    }
}

fn menus(native: bool) -> Vec<Menu> {
    let mut menus = Vec::new();
    if native {
        menus.push(Menu::new("Cortland").items([
            MenuItem::action(format!("{}…", crate::labels::SETTINGS.text()), Settings),
            MenuItem::separator(),
            MenuItem::os_submenu(crate::labels::SERVICES.text(), SystemMenuType::Services),
            MenuItem::separator(),
            MenuItem::action(crate::labels::HIDE_APP.text(), Hide),
            MenuItem::action(crate::labels::HIDE_OTHERS.text(), HideOthers),
            MenuItem::action(crate::labels::SHOW_ALL.text(), ShowAll),
            MenuItem::separator(),
            MenuItem::action(crate::labels::QUIT.text(), Quit),
        ]));
    }

    let edit = [
        MenuItem::os_action(crate::labels::UNDO.text(), Undo, OsAction::Undo),
        MenuItem::os_action(crate::labels::REDO.text(), Redo, OsAction::Redo),
        MenuItem::separator(),
        MenuItem::os_action(crate::labels::CUT.text(), Cut, OsAction::Cut),
        MenuItem::os_action(crate::labels::COPY.text(), Copy, OsAction::Copy),
        MenuItem::os_action(crate::labels::PASTE.text(), Paste, OsAction::Paste),
        MenuItem::os_action(
            crate::labels::SELECT_ALL.text(),
            SelectAll,
            OsAction::SelectAll,
        ),
        MenuItem::separator(),
        MenuItem::action(crate::labels::FIND.text(), Find),
    ];
    let mut file = vec![
        MenuItem::action(
            format!("{}…", crate::labels::NEW_PLAYLIST.text()),
            NewPlaylist,
        ),
        MenuItem::separator(),
        MenuItem::action(crate::labels::CLOSE_WINDOW.text(), CloseWindow),
    ];
    if !native {
        file.insert(
            0,
            MenuItem::action(format!("{}…", crate::labels::SETTINGS.text()), Settings),
        );
        file.extend([
            MenuItem::separator(),
            MenuItem::action(crate::labels::QUIT.text(), Quit),
        ]);
    }
    menus.extend([
        Menu::new(crate::labels::FILE.text()).items(file),
        Menu::new(crate::labels::EDIT.text()).items(edit),
        Menu::new(crate::labels::VIEW.text()).items([
            MenuItem::action(crate::labels::BACK.text(), Back),
            MenuItem::action(crate::labels::FORWARD.text(), Forward),
            MenuItem::separator(),
            MenuItem::action(crate::labels::SIDEBAR.text(), Sidebar),
            MenuItem::action(crate::labels::CURRENT.text(), NowPlaying),
            MenuItem::action(crate::labels::FULLSCREEN.text(), FullscreenPlayer),
            MenuItem::action(crate::labels::MINI_PLAYER.text(), MiniPlayer),
            MenuItem::separator(),
            MenuItem::action(crate::labels::TOGGLE_LYRICS.text(), Lyrics),
            MenuItem::action(crate::labels::TOGGLE_QUEUE.text(), Queue),
        ]),
        Menu::new(crate::labels::CONTROLS.text()).items([
            MenuItem::action(crate::labels::PLAY_PAUSE.text(), PlayPause),
            MenuItem::action("Stop", Stop),
            MenuItem::action(crate::labels::NEXT_TRACK.text(), NextTrack),
            MenuItem::action(crate::labels::PREVIOUS_TRACK.text(), PreviousTrack),
            MenuItem::action(crate::labels::SEEK_BACK.text(), SeekBack),
            MenuItem::action(crate::labels::SEEK_FORWARD.text(), SeekForward),
            MenuItem::separator(),
            MenuItem::action(crate::labels::TOGGLE_SHUFFLE.text(), Shuffle),
            MenuItem::action(crate::labels::CYCLE_REPEAT.text(), Repeat),
            MenuItem::separator(),
            MenuItem::action(crate::labels::VOLUME_UP.text(), VolumeUp),
            MenuItem::action(crate::labels::VOLUME_DOWN.text(), VolumeDown),
            MenuItem::action(crate::labels::TOGGLE_MUTE.text(), Mute),
        ]),
        Menu::new(crate::labels::LIBRARY.text()).items([
            MenuItem::action(crate::labels::ARTISTS.text(), LibraryArtists),
            MenuItem::action(crate::labels::ALBUMS.text(), LibraryAlbums),
            MenuItem::action(crate::labels::SONGS.text(), LibrarySongs),
            MenuItem::separator(),
            MenuItem::action(crate::labels::PLAYLISTS.text(), Playlists),
            MenuItem::action(crate::labels::FAVORITES.text(), FavoriteSongs),
            MenuItem::separator(),
            MenuItem::action(crate::labels::PLAY_SONGS.text(), PlayAllSongs),
            MenuItem::action(crate::labels::SHUFFLE_SONGS.text(), ShuffleAllSongs),
            MenuItem::action(crate::labels::CANCEL_LOADING.text(), CancelLibraryPlay),
            MenuItem::separator(),
            MenuItem::action(crate::labels::REFRESH_LIBRARY.text(), RefreshLibrary),
        ]),
        Menu::new(crate::labels::ACCOUNT.text()).items([
            MenuItem::action(
                format!("{}…", crate::labels::STORAGE.text()),
                AccountSettings,
            ),
            MenuItem::separator(),
            MenuItem::action(crate::labels::SWITCH_ACCOUNT.text(), SwitchAccount),
            MenuItem::action(crate::labels::DISCONNECT.text(), Disconnect),
        ]),
        Menu::new(crate::labels::WINDOW.text()).items([
            MenuItem::action(crate::labels::MINIMIZE.text(), Minimize),
            MenuItem::action(
                if native {
                    crate::labels::ZOOM.text()
                } else {
                    crate::labels::MAXIMIZE.text()
                },
                Zoom,
            ),
        ]),
        Menu::new(crate::labels::HELP.text()).items([MenuItem::action(
            crate::labels::SHORTCUTS.text(),
            KeyboardShortcuts,
        )]),
    ]);
    menus
}

impl CortlandApp {
    pub fn set_account_handler(
        &mut self,
        managed: bool,
        profile: Option<std::path::PathBuf>,
        handler: impl Fn(AccountAction) -> CoreResult<()> + 'static,
    ) {
        self.account_handler = Some(AccountHandler::Profile {
            managed,
            profile,
            run: Box::new(handler),
        });
    }

    pub fn set_session_disconnect(&mut self, disconnect: impl FnOnce() + 'static) {
        self.account_handler = Some(AccountHandler::Session(Box::new(disconnect)));
    }

    pub(super) fn supports_account_action(&self, action: AccountAction) -> bool {
        self.account_handler
            .as_ref()
            .is_some_and(|handler| handler.supports(action))
    }

    pub(crate) fn connect_demo(&mut self, cx: &mut Context<Self>) {
        if self.is_demo_mode() {
            self.leave_account(AccountAction::Reconnect, cx);
        }
    }

    fn confirm_disconnect(&self, window: &mut Window, cx: &mut Context<Self>) {
        use crate::sign_in as text;
        let (profile, detail) = match &self.account_handler {
            Some(AccountHandler::Profile {
                managed: false,
                profile: Some(path),
                ..
            }) => (Some(path.clone()), text::LOCAL_ONLY.text()),
            Some(AccountHandler::Session(_)) => (None, text::END_SESSION.text()),
            _ => return,
        };
        let mut choices = vec![text::CANCEL.text()];
        if profile.is_some() {
            choices.push(text::REVEAL.text());
        }
        let disconnect = choices.len();
        choices.push(crate::labels::DISCONNECT.text());
        let response = window.prompt(
            PromptLevel::Warning,
            text::LEAVE.text(),
            Some(detail),
            &choices,
            cx,
        );
        cx.spawn(async move |app, cx| {
            let Ok(choice) = response.await else { return };
            let _ = app.update(cx, |app, cx| {
                if choice == disconnect {
                    app.leave_account(AccountAction::Disconnect, cx);
                } else if choice == 1
                    && let Some(path) = profile
                {
                    cx.reveal_path(&path);
                }
            });
        })
        .detach();
    }

    pub(super) fn leave_account(&mut self, action: AccountAction, cx: &mut Context<Self>) {
        match AccountHandler::perform(&mut self.account_handler, action) {
            Ok(true) => cx.quit(),
            Ok(false) => {}
            Err(error) => {
                self.playback_error = Some(error.into());
                cx.notify();
            }
        }
    }

    pub(crate) fn app_menu_inset(&self, window: &Window) -> Pixels {
        if !cfg!(target_os = "macos") && !self.fullscreen_player.is_open() {
            return crate::theme::APP_MENU_HEIGHT.to_pixels(window.rem_size());
        }
        Pixels::ZERO
    }

    pub(super) fn menu_actions(&self, root: Stateful<Div>, cx: &Context<Self>) -> Stateful<Div> {
        if self.playlist_editor.is_open() {
            return root;
        }
        let browsing = !self.fullscreen_player.is_open() && !self.settings_open();
        let current = self.current_track();
        let ready = !self.playback_pending();
        self.transport_actions(root, cx)
            .on_action(|_: &CloseWindow, window, _| window.remove_window())
            .on_action(|_: &Minimize, window, _| window.minimize_window())
            .on_action(|_: &Zoom, window, _| window.zoom_window())
            .on_action(|_: &Quit, _, cx| cx.quit())
            .on_action(cx.listener(|app, _: &Settings, window, cx| {
                if app.settings_open() {
                    app.close_settings(window, cx);
                } else {
                    app.open_settings(window, cx);
                }
            }))
            .when(
                !self.fullscreen_player.is_open() || self.settings_open(),
                |root| {
                    root.on_action(cx.listener(|app, _: &Find, window, cx| {
                        if app.settings_open() {
                            app.focus_settings_search(window, cx);
                        } else {
                            app.focus_search(window, cx);
                        }
                    }))
                },
            )
            // Text fields handle these first while they have focus.
            .when(browsing, |root| {
                root.on_action(cx.listener(|app, _: &SelectAll, _, cx| app.select_all_songs(cx)))
            })
            .when(!self.settings_open() && !self.playlist_editor.is_open(), |root| {
                root.on_action(cx.listener(|app, _: &Undo, _, cx| {
                    app.replay_song_edit(song_edits::Direction::Undo, cx);
                }))
                .on_action(cx.listener(|app, _: &Redo, _, cx| {
                    app.replay_song_edit(song_edits::Direction::Redo, cx);
                }))
            })
            .when(browsing && self.has_selected_songs(), |root| {
                root.on_action(cx.listener(|app, _: &Copy, window, cx| {
                    app.run_selection_action(MenuAction::CopyLink, window, cx);
                }))
            })
            .when(browsing && self.can_create_playlist(), |root| {
                root.on_action(cx.listener(|app, _: &NewPlaylist, window, cx| {
                    app.open_new_playlist(Vec::new(), window, cx);
                }))
            })
            .when(
                browsing
                    && ready
                    && self.can_play_queue()
                    && self.stage_view == StageView::Library(LibrarySection::Songs)
                    && !self.library_play_pending(),
                |root| {
                    root.on_action(
                        cx.listener(|app, _: &PlayAllSongs, _, cx| {
                            app.play_library_songs(false, cx)
                        }),
                    )
                    .on_action(cx.listener(
                        |app, _: &ShuffleAllSongs, _, cx| app.play_library_songs(true, cx),
                    ))
                },
            )
            .when(self.library_play_pending(), |root| {
                root.on_action(cx.listener(|app, _: &CancelLibraryPlay, _, cx| {
                    app.cancel_library_play();
                    cx.notify();
                }))
            })
            .when(browsing && self.is_live(), |root| {
                root.on_action(
                    cx.listener(|app, _: &RefreshLibrary, _, cx| app.refresh_library(cx)),
                )
            })
            .when(browsing && self.can_go_back(), |root| {
                root.on_action(
                    cx.listener(|app, _: &Back, window, cx| app.navigate_back(window, cx)),
                )
            })
            .when(browsing && self.can_go_forward(), |root| {
                root.on_action(
                    cx.listener(|app, _: &Forward, window, cx| app.navigate_forward(window, cx)),
                )
            })
            .when(browsing, |root| {
                root.on_action(cx.listener(|app, _: &Sidebar, _, cx| app.toggle_sidebar(cx)))
                    .on_action(cx.listener(|app, _: &LibraryArtists, _, cx| {
                        app.select_nav(SidebarNav::Artists, cx)
                    }))
                    .on_action(cx.listener(|app, _: &LibraryAlbums, _, cx| {
                        app.select_nav(SidebarNav::Albums, cx)
                    }))
                    .on_action(cx.listener(|app, _: &LibrarySongs, _, cx| {
                        app.select_nav(SidebarNav::Songs, cx)
                    }))
                    .on_action(cx.listener(|app, _: &Playlists, _, cx| {
                        app.select_nav(SidebarNav::AllPlaylists, cx)
                    }))
                    .on_action(cx.listener(|app, _: &FavoriteSongs, _, cx| {
                        app.select_nav(SidebarNav::FavoriteSongs, cx)
                    }))
            })
            .when(
                browsing && current.is_some_and(|track| self.can_open_playing_context(track)),
                |root| {
                    root.on_action(
                        cx.listener(|app, _: &NowPlaying, _, cx| app.open_playing_context(cx)),
                    )
                },
            )
            .on_action(cx.listener(|app, _: &FullscreenPlayer, window, cx| {
                app.toggle_fullscreen_player(window, cx)
            }))
            .when(!self.settings_open(), |root| {
                root.on_action(cx.listener(|app, _: &Lyrics, _, cx| {
                    app.toggle_companion(CompanionTab::Lyrics, cx)
                }))
                .on_action(cx.listener(|app, _: &Queue, _, cx| {
                    app.toggle_companion(CompanionTab::Queue, cx)
                }))
            })
            .on_action(
                cx.listener(|app, _: &MiniPlayer, window, cx| app.open_mini_player(window, cx)),
            )
            .when(
                browsing && self.supports_account_action(AccountAction::Switch),
                |root| {
                    root.on_action(cx.listener(|app, _: &SwitchAccount, _, cx| {
                        app.leave_account(AccountAction::Switch, cx)
                    }))
                },
            )
            .when(
                browsing && self.supports_account_action(AccountAction::Disconnect),
                |root| {
                    root.on_action(cx.listener(|app, _: &Disconnect, window, cx| {
                        app.confirm_disconnect(window, cx)
                    }))
                },
            )
            .on_action(cx.listener(|app, _: &AccountSettings, window, cx| {
                app.open_settings(window, cx);
                app.select_settings_section(SettingsSection::Storage, window, cx);
            }))
            .on_action(cx.listener(|app, _: &KeyboardShortcuts, window, cx| {
                app.open_settings(window, cx);
                app.select_settings_section(SettingsSection::Keybindings, window, cx);
            }))
    }

    pub(super) fn transport_actions(
        &self,
        root: Stateful<Div>,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let current = self.current_track();
        let ready = !self.playback_pending();
        let can_skip = ready && self.stations.broadcast_track().is_none() && current.is_some();
        root.when(ready, |root| {
            root.on_action(cx.listener(|app, _: &PlayPause, _, cx| app.toggle_play_pause(cx)))
        })
        .when(current.is_some() || !ready, |root| {
            root.on_action(
                cx.listener(|app, _: &Stop, _, cx| {
                    app.handle_media_command(MediaCommand::Stop, cx)
                }),
            )
        })
        .when(can_skip, |root| {
            root.on_action(cx.listener(|app, _: &NextTrack, _, cx| app.next_track(cx)))
                .on_action(cx.listener(|app, _: &PreviousTrack, _, cx| app.prev_track(cx)))
        })
        .on_action(cx.listener(|app, _: &Shuffle, _, cx| app.toggle_shuffle(cx)))
        .on_action(cx.listener(|app, _: &Repeat, _, cx| app.cycle_repeat(cx)))
        .when(self.can_seek(), |root| {
            root.on_action(cx.listener(|app, _: &SeekBack, _, cx| app.step_seek(false, cx)))
                .on_action(cx.listener(|app, _: &SeekForward, _, cx| app.step_seek(true, cx)))
        })
        .when(self.can_adjust_volume(), |root| {
            root.on_action(cx.listener(|app, _: &VolumeUp, _, cx| app.step_volume(true, cx)))
                .on_action(cx.listener(|app, _: &Mute, _, cx| app.toggle_mute(cx)))
                .on_action(cx.listener(|app, _: &VolumeDown, _, cx| app.step_volume(false, cx)))
        })
    }

    pub(super) fn step_seek(&mut self, forward: bool, cx: &mut Context<Self>) {
        let seconds = f64::from(self.app_settings().keybindings.seek_step_secs);
        self.handle_media_command(
            MediaCommand::SeekBy(if forward { seconds } else { -seconds }),
            cx,
        );
    }

    pub(super) fn step_volume(&mut self, up: bool, cx: &mut Context<Self>) {
        let current = self.playback.volume;
        let step = self.app_settings().keybindings.volume_step_pct;
        let volume = if up {
            current.saturating_add(step).min(100)
        } else {
            current.saturating_sub(step)
        };
        self.set_volume(volume, cx);
    }
}

pub(super) fn style_in_window_menu(theme: CortlandTheme, cx: &mut App) {
    if cfg!(target_os = "macos") {
        return;
    }

    // Kit draws the popup and caption controls. Match their default surfaces to Cortland.
    gpui_kit::component::Theme::update(cx, |kit| {
        kit.radius = crate::theme::APP_MENU_POPUP_RADIUS;
        kit.colors.popover = theme.settings_dropdown_bg;
        kit.colors.popover_foreground = theme.text_primary;
        kit.colors.foreground = theme.text_primary;
        kit.colors.muted_foreground = theme.text_muted;
        kit.colors.accent = theme.row_hover;
        kit.colors.accent_foreground = theme.text_primary;
        kit.colors.secondary_hover = theme.row_hover;
        kit.colors.secondary_foreground = theme.text_primary;
    });
}

const MENU_CONTEXT: &str = "CortlandMenuBar";

pub(super) fn menu_has_focus(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|context| context.contains(MENU_CONTEXT))
}

struct MenuFocus {
    first: FocusHandle,
    interrupted: RefCell<Option<FocusHandle>>,
}

fn menu_focus(window: &mut Window, cx: &mut App) -> Rc<MenuFocus> {
    window
        .use_keyed_state("app-menu-focus", cx, |_, cx| {
            Rc::new(MenuFocus {
                first: cx.focus_handle(),
                interrupted: RefCell::new(None),
            })
        })
        .read(cx)
        .clone()
}

pub(super) fn with_app_menu(
    root: Stateful<Div>,
    app: &CortlandApp,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let focus = menu_focus(window, cx);
    let enter = focus.clone();
    root.on_action(move |_: &FocusMenuBar, window, cx| {
        if !menu_has_focus(window) {
            *enter.interrupted.borrow_mut() = window.focused(cx);
            enter.first.focus(window, cx);
        }
    })
    .child(render_app_menu(app, focus, window, cx))
}

#[derive(Default)]
struct MenuTriggerState {
    hovered: bool,
    open: bool,
}

fn render_app_menu(
    app: &CortlandApp,
    focus: Rc<MenuFocus>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    use gpui_kit::component::{
        Sizable, TitleBar,
        button::{Button, ButtonCustomVariant, ButtonVariants},
        menu::{DropdownMenu, PopupMenuItem},
    };
    let theme = app.theme();
    let fallback = app.focus_handle.clone();
    let pointer_focus = focus.clone();
    let leave_focus = focus.clone();
    let leave_fallback = fallback.clone();
    let variant = ButtonCustomVariant::new(cx).foreground(theme.text_secondary);
    let motion = Spring::new(Duration::from_millis(165))
        .with_travel(!theme.reduce_motion && !cx.reduce_motion());
    let menus = div()
        .id("cortland-menu-bar")
        .role(Role::MenuBar)
        .key_context(MENU_CONTEXT)
        .capture_any_mouse_down(move |_, window, cx| {
            if !menu_has_focus(window) {
                *pointer_focus.interrupted.borrow_mut() = window.focused(cx);
            }
        })
        .on_action(move |_: &LeaveMenuBar, window, cx| {
            let target = leave_focus.interrupted.borrow().clone();
            target.as_ref().unwrap_or(&leave_fallback).focus(window, cx);
        })
        .h_full()
        .flex()
        .items_center()
        .occlude()
        .children(menus(false).into_iter().enumerate().map(|(index, menu)| {
            let fallback = fallback.clone();
            let OwnedMenu { name, items, .. } = menu.owned();
            let focus = focus.clone();
            let state = window.use_keyed_state(("app-menu-trigger", index), cx, |_, _| {
                MenuTriggerState::default()
            });
            let visual = state.read(cx);
            let highlight = spring(
                ("app-menu-highlight", name.clone()),
                f32::from(visual.hovered || visual.open),
                motion,
                window,
                cx,
            )
            .clamp(0., 1.);
            let hover_state = state.clone();
            Button::new(name.clone())
                .custom(variant)
                .small()
                .accessibility_label(name.clone())
                .rounded_full()
                .child(
                    div()
                        .text_size(crate::theme::ITEM_MENU_TEXT_SIZE)
                        .child(name),
                )
                .bg(theme.row_hover.opacity(highlight))
                .on_hover(move |hovered, _, cx| {
                    hover_state.update(cx, |state, cx| {
                        state.hovered = *hovered;
                        cx.notify();
                    });
                })
                .when(index == 0, |button| button.track_focus(&focus.first))
                .dropdown_menu(move |mut popup, window, _| {
                    let target = focus
                        .interrupted
                        .borrow()
                        .clone()
                        .unwrap_or_else(|| fallback.clone());
                    popup = popup.action_context(target.clone());
                    for item in &items {
                        popup = match item {
                            OwnedMenuItem::Separator => popup.separator(),
                            OwnedMenuItem::Action { name, action, .. } => popup.item(
                                PopupMenuItem::new(name.clone())
                                    .action(action.boxed_clone())
                                    .disabled(
                                        !window.is_action_available_in(action.as_ref(), &target),
                                    ),
                            ),
                            _ => popup,
                        };
                    }
                    popup
                })
                .on_open_change(move |open, _, cx| {
                    state.update(cx, |state, cx| {
                        state.open = *open;
                        cx.notify();
                    });
                })
        }));
    div().absolute().top_0().left_0().right_0().child(
        TitleBar::new()
            .h(crate::theme::APP_MENU_HEIGHT)
            .pl_3()
            .bg(transparent_black())
            .border_b_0()
            .child(menus),
    )
}

#[cfg(test)]
mod tests {
    use super::{AccountAction, AccountHandler};
    use std::{cell::Cell, rc::Rc};

    #[test]
    fn temporary_session_disconnects_once_before_quit() {
        let released = Rc::new(Cell::new(false));
        let signal = released.clone();
        let mut slot = Some(AccountHandler::Session(Box::new(move || signal.set(true))));
        for action in [AccountAction::Reconnect, AccountAction::Switch] {
            assert!(!AccountHandler::perform(&mut slot, action).unwrap());
            assert!(!released.get());
        }
        assert!(AccountHandler::perform(&mut slot, AccountAction::Disconnect).unwrap());
        assert!(released.get());
        assert!(!AccountHandler::perform(&mut slot, AccountAction::Disconnect).unwrap());
    }

    #[test]
    fn switching_or_failing_to_launch_keeps_the_saved_connection() {
        let mut slot = Some(AccountHandler::Profile {
            managed: false,
            profile: Some("saved".into()),
            run: Box::new(|action| match action {
                AccountAction::Reconnect => Err(cortland_core::CoreError::Unavailable("login")),
                _ => Ok(()),
            }),
        });
        assert!(!AccountHandler::perform(&mut slot, AccountAction::Switch).unwrap());
        assert!(AccountHandler::perform(&mut slot, AccountAction::Reconnect).is_err());
        assert!(AccountHandler::perform(&mut slot, AccountAction::Disconnect).unwrap());
        assert!(slot.is_none());
    }
}
