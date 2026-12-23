use super::*;
use cortland_core::{PlaylistChange, PlaylistDraft, PlaylistEntry, PlaylistRevision};

const ROWS: usize = 6;

pub(super) struct TrackEditor {
    id: String,
    draft: Option<PlaylistDraft>,
    page: usize,
    revision: u64,
}

#[derive(Clone, Copy)]
enum Edit {
    Toggle(usize),
    Change(PlaylistChange),
    Page(usize),
    Undo,
}

impl CortlandApp {
    pub(crate) fn can_edit_tracks(&self, id: &str) -> bool {
        if self.is_live() {
            self.can_manage_playlist(id)
        } else {
            self.library
                .collection(id)
                .is_some_and(|collection| self.playlist_can_edit(collection))
        }
    }
    pub(crate) fn edit_playlist_tracks(
        &mut self,
        id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.playlist_editor.is_open() || !self.can_edit_tracks(id) {
            return;
        }
        self.show_playlist_dialog(
            DialogMode::Tracks(Box::new(TrackEditor {
                id: id.to_owned(),
                draft: None,
                page: 0,
                revision: 0,
            })),
            window,
            cx,
        );
        self.load_playlist_draft(id.to_owned(), cx);
    }

    fn load_playlist_draft(&mut self, id: String, cx: &mut Context<Self>) {
        if !self.is_live() {
            if let Some(dialog) = &mut self.playlist_editor.dialog
                && let DialogMode::Tracks(editor) = &mut dialog.mode
                && let Some(collection) = self.library.collection(&id)
            {
                editor.draft = Some(PlaylistDraft::new(
                    collection.tracks.iter().map(PlaylistEntry::from).collect(),
                ));
            }
            return;
        }
        let serial = self.playlist_editor.serial;
        self.catalog_request(
            cx,
            move |provider| provider.editable_entries(&id),
            move |app, result, cx| {
                if app.playlist_editor.serial == serial
                    && let Some(dialog) = &mut app.playlist_editor.dialog
                    && let DialogMode::Tracks(editor) = &mut dialog.mode
                {
                    match result {
                        Ok(entries) => editor.draft = Some(PlaylistDraft::new(entries)),
                        Err(error) => dialog.error = Some(error.to_string()),
                    }
                    editor.revision += 1;
                    cx.notify();
                }
            },
        );
    }

    pub(super) fn save_playlist_draft(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.playlist_editor.dialog else {
            return;
        };
        let DialogMode::Tracks(editor) = &mut dialog.mode else {
            return;
        };
        let id = editor.id.clone();
        if dialog.error.take().is_some() {
            editor.draft = None;
            editor.page = 0;
            self.load_playlist_draft(id, cx);
            return;
        }
        if !editor.draft.as_ref().is_some_and(PlaylistDraft::changed) {
            return;
        }
        let draft = editor.draft.take().unwrap();
        if !self.is_live() {
            let current = self
                .library
                .collection(&id)
                .filter(|playlist| playlist.can_edit_playlist())
                .map(|playlist| {
                    playlist
                        .tracks
                        .iter()
                        .map(PlaylistEntry::from)
                        .collect::<Vec<_>>()
                });
            let order: Vec<_> = draft.rows().map(|(index, _)| index).collect();
            let notice = crate::labels::PLAYLIST_UPDATED.with(self.playlist_name(&id));
            if current.is_some_and(|entries| draft.validate(&entries).is_ok())
                && self.arrange_playlist(&id, &order, notice, cx)
            {
                self.finish_playlist_dialog(cx);
            } else {
                self.playlist_dialog_error(cortland_core::CoreError::PlaylistChanged, cx);
            }
            return;
        }
        self.playlist_editor.dialog.as_mut().unwrap().busy = true;
        let revision = PlaylistRevision {
            before: draft.original().to_vec(),
            after: draft.rows().map(|(_, entry)| entry.clone()).collect(),
        };
        let update = LibraryUpdate::ReviseTracks {
            playlist: id.clone(),
            draft: Box::new(draft),
        };
        if !self.request_library_update(cx, update, move |app, result, cx| {
            app.refresh_edited_playlist(id.clone(), cx);
            match result {
                Ok(()) => {
                    app.finish_playlist_dialog(cx);
                    let notice = crate::labels::PLAYLIST_UPDATED.with(app.playlist_name(&id));
                    app.finish_edit_step(&id, None, Some(revision), None, notice, cx);
                }
                Err(error) => app.playlist_dialog_error(error, cx),
            }
        }) {
            self.playlist_dialog_error(dialogs::BUSY.text(), cx);
        }
    }

    fn edit_draft(&mut self, edit: Edit, cx: &mut Context<Self>) {
        let Some(dialog) = &mut self.playlist_editor.dialog else {
            return;
        };
        let DialogMode::Tracks(editor) = &mut dialog.mode else {
            return;
        };
        let Some(draft) = &mut editor.draft else {
            return;
        };
        match edit {
            Edit::Toggle(index) => draft.toggle(index),
            Edit::Change(change) => draft.apply(change),
            Edit::Undo => draft.undo(),
            Edit::Page(page) => editor.page = page,
        }
        editor.page = editor
            .page
            .min(draft.rows().count().saturating_sub(1) / ROWS);
        if !matches!(edit, Edit::Toggle(_)) {
            editor.revision += 1;
        }
        cx.notify();
    }
}

impl TrackEditor {
    pub(super) fn changed(&self) -> bool {
        self.draft.as_ref().is_some_and(PlaylistDraft::changed)
    }
    pub(super) fn loading(&self) -> bool {
        self.draft.is_none()
    }
    pub(super) fn render(&self, theme: CortlandTheme, cx: &mut Context<CortlandApp>) -> AnyElement {
        let Some(draft) = &self.draft else {
            return div().into_any_element();
        };
        let total = draft.rows().count();
        let removed = draft.original().len() - total;
        let selected = draft.selection_count();
        let page = self.page;
        let action = |id: &'static str, label: &'static str, edit: Edit, disabled: bool| {
            SettingsActionButton::new(
                id,
                label,
                theme,
                cx.listener(move |app, _, _, cx| app.edit_draft(edit, cx)),
            )
            .disabled(disabled)
        };
        let mut content = div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .text_sm()
                    .text_color(theme.text_secondary)
                    .child(format!(
                        "{} · {} · {}",
                        crate::metadata::METADATA.count(crate::metadata::Unit::Item, total as u64),
                        dialogs::SELECTED.with(&selected.to_string()),
                        dialogs::REMOVED.with(&removed.to_string())
                    )),
            )
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .gap_1()
                    .child(action(
                        "draft-up",
                        dialogs::UP.text(),
                        Edit::Change(PlaylistChange::Up),
                        selected == 0,
                    ))
                    .child(action(
                        "draft-down",
                        dialogs::DOWN.text(),
                        Edit::Change(PlaylistChange::Down),
                        selected == 0,
                    ))
                    .child(
                        action(
                            "draft-remove",
                            dialogs::REMOVE.text(),
                            Edit::Change(PlaylistChange::Remove),
                            selected == 0,
                        )
                        .destructive(true),
                    )
                    .child(action(
                        "draft-undo",
                        crate::labels::UNDO.text(),
                        Edit::Undo,
                        !draft.can_undo(),
                    )),
            );
        for (position, (index, entry)) in draft.rows().enumerate().skip(page * ROWS).take(ROWS) {
            let title = if entry.title.is_empty() {
                dialogs::UNAVAILABLE.text()
            } else {
                &entry.title
            };
            let detail = if !entry.movable() {
                dialogs::KEPT.text().to_owned()
            } else if entry.is_video() {
                dialogs::MUSIC_VIDEO.with(&entry.artist)
            } else {
                entry.artist.clone()
            };
            let owner = cx.entity();
            let toggle = SettingsToggle::new(
                format!("draft-select-{index}"),
                draft.selected(index),
                theme,
                move |_, _, cx| owner.update(cx, |app, cx| app.edit_draft(Edit::Toggle(index), cx)),
            )
            .aria_label(dialogs::SELECT.with_pair(&(position + 1).to_string(), title))
            .disabled(!entry.movable());
            content = content.child(
                div()
                    .flex()
                    .gap_2()
                    .items_center()
                    .child(
                        div()
                            .w(rems(2.25))
                            .text_sm()
                            .text_color(theme.text_secondary)
                            .child((position + 1).to_string()),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .child(div().text_sm().truncate().child(title.to_owned()))
                            .child(
                                div()
                                    .text_xs()
                                    .text_color(theme.text_secondary)
                                    .truncate()
                                    .child(detail),
                            ),
                    )
                    .child(toggle),
            );
        }
        if total > ROWS {
            content = content.child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(action(
                        "draft-prev",
                        dialogs::PREVIOUS.text(),
                        Edit::Page(page.saturating_sub(1)),
                        page == 0,
                    ))
                    .child(div().text_sm().child(format!(
                        "{} / {}",
                        page + 1,
                        total.div_ceil(ROWS)
                    )))
                    .child(action(
                        "draft-next",
                        dialogs::NEXT.text(),
                        Edit::Page(page + 1),
                        (page + 1) * ROWS >= total,
                    )),
            );
        }
        if theme.reduce_motion {
            content.into_any_element()
        } else {
            content
                .with_animation(
                    format!("draft-edit-{}", self.revision),
                    Animation::new(Duration::from_millis(150)),
                    |el, t| el.opacity(0.65 + 0.35 * t),
                )
                .into_any_element()
        }
    }
}
