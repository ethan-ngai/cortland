#[path = "playlist_editor/tracks.rs"]
mod tracks;
use super::item_actions::PendingAppend;
use super::*;
use crate::components::{
    glass::opaque_sheet,
    loading_indicator::loading_indicator,
    settings_controls::{SettingsActionButton, SettingsToggle},
};
use cortland_core::{LibraryUpdate, PlaylistDetails};
use gpui_kit::base::{
    Dialog,
    input::{Input, Textarea, TextareaState},
};

#[derive(Default)]
pub(super) struct PlaylistEditorState {
    dialog: Option<PlaylistDialog>,
    created: HashSet<String>,
    deleted: HashSet<String>,
    serial: u64,
}

struct PlaylistDialog {
    focus: FocusHandle,
    previous_focus: Option<FocusHandle>,
    window: AnyWindowHandle,
    mode: DialogMode,
    busy: bool,
    error: Option<String>,
}

enum DialogMode {
    Tracks(Box<tracks::TrackEditor>),
    LinkedMedia {
        station: bool,
        media: Option<cortland_core::DiscoveryLink>,
    },
    ClearSection {
        section: QueueSection,
        generation: u64,
    },
    Duplicates {
        pending: Option<Box<PendingAppend>>,
        name: String,
        count: usize,
    },
    Details {
        id: Option<String>,
        initial: PlaylistDetails,
        name: Entity<InputState>,
        description: Entity<TextareaState>,
        public: Option<bool>,
        tracks: Vec<SearchResultId>,
        source: Option<String>,
    },
    Delete {
        id: String,
        name: String,
    },
}

impl PlaylistEditorState {
    pub(super) fn is_open(&self) -> bool {
        self.dialog.is_some()
    }

    pub(super) fn is_deleted(&self, id: &str) -> bool {
        self.deleted.contains(id)
    }

    pub(super) fn mark_created(&mut self, id: String) {
        self.created.insert(id);
    }

    pub(super) fn mark_deleted(&mut self, id: &str) {
        self.created.remove(id);
        self.deleted.insert(id.to_owned());
    }

    pub(super) fn retain_created(&mut self, ids: &mut Vec<String>) {
        self.created.retain(|id| {
            if ids.contains(id) {
                return false;
            }
            ids.push(id.clone());
            true
        });
    }
}

impl CortlandApp {
    pub(crate) fn can_create_playlist(&self) -> bool {
        self.is_live()
    }

    pub(crate) fn can_manage_playlist(&self, id: &str) -> bool {
        self.is_live()
            && !self.playlist_editor.is_deleted(id)
            && self.favorite_playlist_id() != Some(id)
            && !self.playlist_writes.contains(id)
            && self
                .library
                .collection(id)
                .is_some_and(|item| self.playlist_can_edit(item))
    }

    pub(crate) fn open_new_playlist(
        &mut self,
        tracks: Vec<SearchResultId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.can_create_playlist() && !self.playlist_editor.is_open() {
            self.open_playlist_details(
                None,
                PlaylistDetails {
                    name: String::new(),
                    description: String::new(),
                    is_public: Some(false),
                },
                tracks,
                window,
                cx,
            );
        }
    }

    pub(super) fn open_playlist_from_item(
        &mut self,
        target: &crate::components::item_menu::MenuTarget,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_create_playlist() || self.playlist_editor.is_open() {
            return;
        }
        self.open_new_playlist(Vec::new(), window, cx);
        let serial = self.playlist_editor.serial;
        let dialog = self.playlist_editor.dialog.as_mut().unwrap();
        if let DialogMode::Details { source, .. } = &mut dialog.mode {
            *source = Some(
                target
                    .collection_id()
                    .and_then(|id| self.library.collection(id))
                    .map_or_else(
                        || "Selected item".into(),
                        |collection| collection.title.clone(),
                    ),
            );
        }
        self.with_playlist_items(target, cx, move |app, result, cx| {
            if app.playlist_editor.serial == serial
                && let Some(dialog) = &mut app.playlist_editor.dialog
            {
                match result {
                    Ok(items) => {
                        if let DialogMode::Details { tracks, .. } = &mut dialog.mode {
                            *tracks = items;
                        }
                    }
                    Err(error) => dialog.error = Some(error),
                }
                cx.notify();
            }
        });
    }

    pub(crate) fn open_playlist_editor(
        &mut self,
        id: &str,
        delete: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.can_manage_playlist(id) || self.playlist_editor.is_open() {
            return;
        }
        let collection = self.library.collection(id).unwrap();
        let name = collection.title.clone();
        if delete {
            self.show_playlist_dialog(
                DialogMode::Delete {
                    id: id.into(),
                    name,
                },
                window,
                cx,
            );
        } else {
            let description = collection.editorial_notes.clone().unwrap_or_default();
            let public = collection.playlist_public;
            self.open_playlist_details(
                Some(id.into()),
                PlaylistDetails {
                    name,
                    description,
                    is_public: public,
                },
                Vec::new(),
                window,
                cx,
            );
        }
    }

    fn open_playlist_details(
        &mut self,
        id: Option<String>,
        initial: PlaylistDetails,
        tracks: Vec<SearchResultId>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let style = self.theme.search_input_style();
        let name = cx.new(|cx| {
            let mut input = InputState::new(window, cx).default_value(initial.name.clone());
            input.set_editor_style(style.clone());
            input.set_accessibility(
                InputAccessibility::new(None).with_label(Some("Playlist name".into())),
            );
            input
        });
        let description = cx.new(|cx| {
            let mut input = TextareaState::new(window, cx)
                .rows(3)
                .default_value(initial.description.clone());
            input.set_editor_style(style);
            input.set_accessibility(
                InputAccessibility::new(None).with_label(Some("Description".into())),
            );
            input
        });
        cx.subscribe_in(
            &name,
            window,
            |app, _, event: &InputEvent, _, cx| match event {
                InputEvent::Change => cx.notify(),
                InputEvent::PressEnter { .. } => app.submit_playlist_dialog(cx),
                _ => {}
            },
        )
        .detach();
        self.show_playlist_dialog(
            DialogMode::Details {
                id,
                public: initial.is_public,
                initial,
                name: name.clone(),
                description,
                tracks,
                source: None,
            },
            window,
            cx,
        );
        name.read(cx).focus_handle(cx).focus(window, cx);
    }

    pub(super) fn confirm_linked_media(
        &mut self,
        link: cortland_core::MusicLink,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_editor.is_open() {
            return;
        }
        let station = matches!(link, cortland_core::MusicLink::Station(_));
        self.show_playlist_dialog(
            DialogMode::LinkedMedia {
                station,
                media: None,
            },
            window,
            cx,
        );
        let serial = self.playlist_editor.serial;
        self.catalog_request(
            cx,
            move |provider| provider.linked_media(&link),
            move |app, result, cx| {
                if app.playlist_editor.serial == serial
                    && let Some(dialog) = &mut app.playlist_editor.dialog
                    && let DialogMode::LinkedMedia { media, .. } = &mut dialog.mode
                {
                    match result {
                        Ok(item) => *media = Some(item),
                        Err(error) => dialog.error = Some(error.to_string()),
                    }
                    cx.notify();
                }
            },
        );
    }

    pub(crate) fn request_clear_section(
        &mut self,
        section: QueueSection,
        generation: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_editor.is_open()
            || self.playback_pending()
            || generation != self.queue_generation()
        {
            return;
        }
        if self.app_settings().general.confirm_clear_queue {
            self.show_playlist_dialog(
                DialogMode::ClearSection {
                    section,
                    generation,
                },
                window,
                cx,
            );
        } else {
            self.clear_queue_section(section, generation, cx);
        }
    }

    pub(super) fn confirm_duplicates(
        &mut self,
        pending: PendingAppend,
        name: String,
        count: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_editor.is_open() {
            self.playback_error = Some("Finish the open playlist edit and try again.".into());
            cx.notify();
            return;
        }
        self.show_playlist_dialog(
            DialogMode::Duplicates {
                pending: Some(Box::new(pending)),
                name,
                count,
            },
            window,
            cx,
        );
    }

    fn show_playlist_dialog(
        &mut self,
        mode: DialogMode,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let focus = cx.focus_handle();
        let previous_focus = window.focused(cx);
        focus.focus(window, cx);
        self.playlist_editor.serial += 1;
        self.playlist_editor.dialog = Some(PlaylistDialog {
            focus,
            previous_focus,
            window: window.window_handle(),
            mode,
            busy: false,
            error: None,
        });
        cx.notify();
    }

    fn close_playlist_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self
            .playlist_editor
            .dialog
            .as_ref()
            .is_some_and(|dialog| !dialog.busy)
            && let Some(dialog) = self.playlist_editor.dialog.take()
        {
            if let Some(previous) = dialog.previous_focus {
                previous.focus(window, cx);
            }
            cx.notify();
        }
    }

    fn finish_playlist_dialog(&mut self, cx: &mut Context<Self>) {
        if let Some(dialog) = self.playlist_editor.dialog.take()
            && let Some(previous) = dialog.previous_focus
        {
            cx.defer(move |cx| {
                let _ = dialog
                    .window
                    .update(cx, |_, window, cx| previous.focus(window, cx));
            });
        }
    }

    fn submit_playlist_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self
            .playlist_editor
            .dialog
            .as_mut()
            .filter(|dialog| !dialog.busy)
        else {
            return;
        };
        match &mut dialog.mode {
            DialogMode::Tracks(_) => self.save_playlist_draft(cx),
            DialogMode::Details {
                id,
                initial,
                name,
                description,
                public,
                tracks,
                source,
            } => {
                let name = name.read(cx).value().trim().to_owned();
                if name.is_empty() || (source.is_some() && tracks.is_empty()) {
                    return;
                }
                let details = PlaylistDetails {
                    name,
                    description: description.read(cx).value().to_string(),
                    is_public: *public,
                };
                let id = id.clone();
                let tracks = tracks.clone();
                dialog.busy = true;
                dialog.error = None;
                if let Some(id) = id {
                    let Some(edits) = details.changes_since(initial) else {
                        self.finish_playlist_dialog(cx);
                        cx.notify();
                        return;
                    };
                    let update = LibraryUpdate::EditPlaylist {
                        playlist: id.clone(),
                        edits: edits.clone(),
                    };
                    self.submit_existing_playlist(update, cx, move |app, cx| {
                        app.apply_playlist_details(&id, edits, cx);
                    });
                } else {
                    self.catalog_request(
                        cx,
                        move |provider| provider.create_playlist(details, tracks),
                        |app, result, cx| match result {
                            Ok(collection) => {
                                app.finish_playlist_dialog(cx);
                                app.register_created_playlist(collection, cx);
                            }
                            Err(error) => app.playlist_dialog_error(error, cx),
                        },
                    );
                }
            }
            DialogMode::LinkedMedia { station, media } => {
                let station = *station;
                if let Some(item) = media.take() {
                    self.finish_playlist_dialog(cx);
                    if station {
                        self.play_station(item, cx);
                    } else {
                        self.play_music_video(item, cx);
                    }
                }
            }
            DialogMode::ClearSection {
                section,
                generation,
            } => {
                let (section, generation) = (*section, *generation);
                self.finish_playlist_dialog(cx);
                self.clear_queue_section(section, generation, cx);
            }
            DialogMode::Duplicates { pending, .. } => {
                if let Some(pending) = pending.take() {
                    self.finish_playlist_dialog(cx);
                    self.append_checked(*pending, cx);
                    cx.notify();
                }
            }
            DialogMode::Delete { id, .. } => {
                let id = id.clone();
                dialog.busy = true;
                dialog.error = None;
                self.submit_existing_playlist(
                    LibraryUpdate::DeletePlaylist {
                        playlist: id.clone(),
                    },
                    cx,
                    move |app, cx| app.forget_deleted_playlist(&id, cx),
                );
            }
        }
        cx.notify();
    }

    fn submit_existing_playlist(
        &mut self,
        update: LibraryUpdate,
        cx: &mut Context<Self>,
        apply: impl FnOnce(&mut Self, &mut Context<Self>) + 'static,
    ) {
        if !self.request_library_update(cx, update, move |app, result, cx| match result {
            Ok(()) => {
                app.finish_playlist_dialog(cx);
                apply(app, cx);
            }
            Err(error) => app.playlist_dialog_error(error, cx),
        }) {
            self.playlist_dialog_error("A playlist edit is already in progress.", cx);
        }
    }

    fn playlist_dialog_error(&mut self, error: impl ToString, cx: &mut Context<Self>) {
        if let Some(dialog) = &mut self.playlist_editor.dialog {
            dialog.busy = false;
            dialog.error = Some(error.to_string());
            cx.notify();
        }
    }

    pub(super) fn playlist_move_destination(
        &self,
        id: &str,
        index: usize,
        direction: i8,
    ) -> Option<usize> {
        if !self.can_manage_playlist(id) || !self.collection_load_complete(id) {
            return None;
        }
        let to = index.checked_add_signed(isize::from(direction))?;
        (to < self.library.collection(id)?.tracks.len()).then_some(to)
    }

    pub(super) fn move_playlist_track(
        &mut self,
        target: &crate::components::item_menu::MenuTarget,
        direction: i8,
        cx: &mut Context<Self>,
    ) {
        let Some((id, from)) = &target.collection_row else {
            return;
        };
        let Some(to) = self.playlist_move_destination(id, *from, direction) else {
            return;
        };
        let collection = self.library.collection(id).unwrap();
        if collection
            .tracks
            .get(*from)
            .is_none_or(|track| track.id != target.id())
        {
            return;
        }
        let id = id.clone();
        let update = LibraryUpdate::MovePlaylistTrack {
            playlist: id.clone(),
            from: *from,
            to,
            visible_tracks: collection
                .tracks
                .iter()
                .map(|track| track.id.clone())
                .collect(),
        };
        self.request_library_update(cx, update, move |app, result, cx| {
            app.refresh_edited_playlist(id, cx);
            if let Err(error) = result {
                app.playback_error = Some(error.to_string());
            }
        });
    }
}

pub(super) fn render(app: &CortlandApp, cx: &mut Context<CortlandApp>) -> Option<AnyElement> {
    let dialog = app.playlist_editor.dialog.as_ref()?;
    let theme = app.theme;
    let (title, submit, destructive, valid, loading, fields) = match &dialog.mode {
        DialogMode::Tracks(editor) => (
            "Edit Tracks",
            if dialog.error.is_some() {
                "Reload"
            } else {
                "Save"
            },
            false,
            dialog.error.is_some() || editor.changed(),
            editor.loading() && dialog.error.is_none(),
            editor.render(theme, cx),
        ),
        DialogMode::Details {
            id,
            name,
            description,
            public,
            tracks,
            source,
            ..
        } => {
            let title = if id.is_some() {
                "Edit Playlist"
            } else {
                "New Playlist"
            };
            let submit = if id.is_some() { "Save" } else { "Create" };
            let valid = !name.read(cx).value().trim().is_empty()
                && (source.is_none() || !tracks.is_empty());
            let fields = div()
                .flex()
                .flex_col()
                .gap_3()
                .child(field("Name", Input::new(name), theme))
                .child(field("Description", Textarea::new(description), theme))
                .children(source.as_ref().map(|source| {
                    div()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .child(if tracks.is_empty() {
                            source.clone()
                        } else {
                            format!(
                                "{source} · {}",
                                crate::metadata::METADATA
                                    .count(crate::metadata::Unit::Item, tracks.len() as u64)
                            )
                        })
                }))
                .children(public.map(|is_public| {
                    const LABEL: &str = "Show in My Profile and in Search";
                    let toggle = SettingsToggle::new("playlist-visibility", is_public, theme, {
                        let app = cx.weak_entity();
                        move |checked, _, cx| {
                            let _ = app.update(cx, |app, cx| {
                                if let Some(PlaylistDialog {
                                    mode:
                                        DialogMode::Details {
                                            public: Some(public),
                                            ..
                                        },
                                    ..
                                }) = &mut app.playlist_editor.dialog
                                {
                                    *public = checked;
                                    cx.notify();
                                }
                            });
                        }
                    })
                    .disabled(dialog.busy)
                    .aria_label(LABEL);
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_2()
                        .text_sm()
                        .child(LABEL)
                        .child(toggle)
                }))
                .into_any_element();
            let loading = source.is_some() && tracks.is_empty() && dialog.error.is_none();
            (title, submit, false, valid, loading, fields)
        }
        DialogMode::LinkedMedia { station, media } => (
            if *station {
                "Play Station?"
            } else {
                "Play Music Video?"
            },
            crate::labels::PLAY.text(),
            false,
            media.is_some(),
            media.is_none() && dialog.error.is_none(),
            div()
                .text_sm()
                .text_color(theme.text_secondary)
                .child(media.as_ref().map_or_else(
                    || {
                        if dialog.error.is_some() {
                            "Couldn’t open this link.".to_owned()
                        } else {
                            "Looking up Apple Music…".to_owned()
                        }
                    },
                    |item| {
                        item.subtitle.as_ref().map_or_else(
                            || item.title.clone(),
                            |subtitle| format!("{} · {subtitle}", item.title),
                        )
                    },
                ))
                .into_any_element(),
        ),
        DialogMode::ClearSection {
            section,
            generation,
        } => {
            let (title, body) = match section {
                QueueSection::History => (
                    "Clear History?",
                    "Remove listening history from this profile. Upcoming songs will stay in the queue.",
                ),
                QueueSection::Manual => (
                    "Clear Queue?",
                    "Remove your upcoming manual picks. The playback source will stay in the queue.",
                ),
                QueueSection::Source => (
                    "Clear Playback Source?",
                    "Remove the remaining songs from the playback source. Your manual picks will stay in the queue.",
                ),
                QueueSection::AfterSource => (
                    "Clear Queued After?",
                    "Remove songs queued after the playback source.",
                ),
                QueueSection::Last => (
                    "Clear Queued Last?",
                    "Remove songs queued at the end of playback.",
                ),
                QueueSection::Autoplay => {
                    ("Clear Autoplay?", "Remove the upcoming recommendations.")
                }
            };
            let current = *generation == app.queue_generation();
            (
                title,
                "Clear",
                true,
                current && !app.playback_pending(),
                false,
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child(if current {
                        body
                    } else {
                        "The queue changed. Cancel and choose the section again."
                    })
                    .into_any_element(),
            )
        }
        DialogMode::Duplicates { name, count, .. } => (
            "Add Duplicate Items?",
            "Add Anyway",
            false,
            true,
            false,
            div()
                .text_sm()
                .text_color(theme.text_secondary)
                .child(if *count == 1 {
                    format!("Adding this selection to “{name}” will create one duplicate.")
                } else {
                    format!("Adding this selection to “{name}” will create {count} duplicates.")
                })
                .into_any_element(),
        ),
        DialogMode::Delete { name, .. } => (
            "Delete Playlist?",
            "Delete",
            true,
            true,
            false,
            div()
                .text_sm()
                .text_color(theme.text_secondary)
                .child(format!(
                    "Delete “{name}” from your Apple Music library? Its songs stay in your library."
                ))
                .into_any_element(),
        ),
    };
    let (sheet, _) = opaque_sheet(theme, app.active_backdrop().0.artwork_tones);
    let content = sheet
        .relative()
        .w(rems(27.))
        .p_5()
        .flex()
        .flex_col()
        .gap_4()
        .text_color(theme.text_primary)
        .child(
            div()
                .font(crate::theme::display_font())
                .text_lg()
                .child(title),
        )
        .child(fields)
        .children(dialog.error.as_ref().map(|error| {
            div()
                .text_sm()
                .text_color(theme.destructive_text)
                .child(error.clone())
        }))
        .child(
            div()
                .flex()
                .items_center()
                .justify_end()
                .gap_2()
                .children(
                    (dialog.busy || loading)
                        .then(|| loading_indicator(&theme, theme.text_secondary)),
                )
                .child(
                    SettingsActionButton::new(
                        "playlist-cancel",
                        "Cancel",
                        theme,
                        cx.listener(|app, _, window, cx| app.close_playlist_dialog(window, cx)),
                    )
                    .disabled(dialog.busy),
                )
                .child(
                    SettingsActionButton::new(
                        "playlist-commit",
                        submit,
                        theme,
                        cx.listener(|app, _, _, cx| app.submit_playlist_dialog(cx)),
                    )
                    .primary(!destructive)
                    .destructive(destructive)
                    .disabled(dialog.busy || !valid),
                ),
        );
    let content = if theme.reduce_motion {
        content.into_any_element()
    } else {
        content
            .with_animation(
                format!("playlist-dialog-{}", app.playlist_editor.serial),
                Animation::new(Duration::from_millis(180)).with_easing(|t| 1. - (1. - t).powi(3)),
                |card, progress| card.opacity(progress),
            )
            .into_any_element()
    };
    Some(
        Dialog::new(cx)
            .focus_handle(dialog.focus.clone())
            .accessibility_label(title)
            .layer(20, true)
            .close_on_backdrop_press(false)
            .backdrop(div().absolute().inset_0().bg(theme.sheet_scrim))
            .popup(content)
            .request_close({
                let app = cx.weak_entity();
                move |confirmed, window, cx| {
                    if !confirmed {
                        let _ = app.update(cx, |app, cx| app.close_playlist_dialog(window, cx));
                    }
                }
            })
            .into_any_element(),
    )
}

fn field(label: &'static str, input: impl IntoElement, theme: CortlandTheme) -> Div {
    div()
        .flex()
        .flex_col()
        .gap_1()
        .child(
            div()
                .text_sm()
                .text_color(theme.text_secondary)
                .child(label),
        )
        .child(
            div()
                .rounded(rems(0.5))
                .bg(theme.settings_control_bg)
                .px_2()
                .py_1()
                .child(input),
        )
}
