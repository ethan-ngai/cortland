use super::*;
use crate::artwork::{bake_remote_backdrops, bake_remote_cover, playlist_cover_preset};
use cortland_core::CoreError;
use std::path::Path;

impl CortlandApp {
    pub fn set_playlist_covers_path(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if !self.is_live() {
            return;
        }
        cx.spawn(async move |this, cx| {
            let store = path.clone();
            let covers = cx
                .background_executor()
                .spawn(async move {
                    let Ok(entries) = std::fs::read_dir(&store) else {
                        return HashMap::new();
                    };
                    entries
                        .flatten()
                        .filter_map(|entry| {
                            let path = entry.path();
                            let id = path.file_stem()?.to_str()?.to_owned();
                            if path.extension()? != "png" || !valid_cover_id(&id) {
                                return None;
                            }
                            let bytes = read_cover(&path).ok()?;
                            Some((id, bake_local_cover(&bytes)?))
                        })
                        .collect()
                })
                .await;
            let _ = this.update(cx, |app, cx| {
                app.playlist_editor.cover_path = Some(path);
                app.playlist_editor.covers = covers;
                app.playlist_editor
                    .covers
                    .retain(|id, _| !app.playlist_editor.deleted.contains(id));
                cx.notify();
            });
        })
        .detach();
    }

    fn change_playlist_cover(&mut self, id: String, choice: CoverChoice, cx: &mut Context<Self>) {
        let Some(store) = self
            .playlist_editor
            .cover_path
            .clone()
            .filter(|_| valid_cover_id(&id))
        else {
            return;
        };
        let Some(dialog) = self
            .playlist_editor
            .dialog
            .as_mut()
            .filter(|dialog| !dialog.busy)
        else {
            return;
        };
        dialog.busy = true;
        dialog.error = None;
        let selection = matches!(choice, CoverChoice::Import).then(|| {
            cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("Choose Playlist Cover".into()),
            })
        });
        cx.spawn(async move |this, cx| {
            let result = async {
                let selected = if let Some(selection) = selection {
                    match selection.await {
                        Ok(Ok(Some(paths))) => paths.into_iter().next(),
                        Ok(Ok(None)) => return Ok(None),
                        _ => {
                            return Err(CoreError::Network(
                                "The file picker could not open".into(),
                            ));
                        }
                    }
                } else {
                    None
                };
                let file = store.join(format!("{id}.png"));
                cx.background_executor()
                    .spawn(async move { save_playlist_cover(&file, choice, selected).map(Some) })
                    .await
            }
            .await;
            let _ = this.update(cx, |app, cx| {
                match result {
                    Ok(change) => {
                        if let Some(cover) = change {
                            if let Some(cover) = cover {
                                app.playlist_editor.covers.insert(id, cover);
                            } else {
                                app.playlist_editor.covers.remove(&id);
                            }
                        }
                        if let Some(dialog) = &mut app.playlist_editor.dialog {
                            dialog.busy = false;
                        }
                    }
                    Err(error) => app.playlist_dialog_error(error, cx),
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }
}

#[derive(Clone, Copy)]
enum CoverChoice {
    Import,
    Default,
    Preset(u8),
}

pub(super) fn valid_cover_id(id: &str) -> bool {
    id.starts_with("p.")
        && id.len() <= 120
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))
}

fn read_cover(path: &Path) -> std::io::Result<Vec<u8>> {
    use std::io::Read as _;
    const MAX_BYTES: u64 = 20 * 1024 * 1024;
    let mut bytes = Vec::new();
    std::fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err(std::io::Error::other("Choose an image smaller than 20 MB"));
    }
    Ok(bytes)
}

fn bake_local_cover(bytes: &[u8]) -> Option<LocalCover> {
    Some(LocalCover {
        art: bake_remote_cover(bytes, 480)?,
        backdrops: bake_remote_backdrops(bytes)?,
    })
}

fn save_playlist_cover(
    file: &Path,
    choice: CoverChoice,
    selected: Option<PathBuf>,
) -> CoreResult<Option<LocalCover>> {
    let io_error = |error: std::io::Error| CoreError::Network(format!("Playlist cover: {error}"));
    let image = match choice {
        CoverChoice::Default => {
            match std::fs::remove_file(file) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(error) => return Err(io_error(error)),
            }
            return Ok(None);
        }
        CoverChoice::Import => {
            let selected = selected.ok_or(CoreError::Unavailable("A selected picture"))?;
            let bytes = read_cover(&selected).map_err(io_error)?;
            crate::artwork::decode_remote_image(&bytes)
                .ok_or(CoreError::Unavailable("This image format or size"))?
                .resize_to_fill(480, 480, image::imageops::FilterType::Triangle)
        }
        CoverChoice::Preset(index) => playlist_cover_preset(index, 480),
    };
    let mut buffer = std::io::Cursor::new(Vec::new());
    image
        .write_to(&mut buffer, image::ImageFormat::Png)
        .map_err(|error| CoreError::Network(error.to_string()))?;
    let bytes = buffer.into_inner();
    let cover = bake_local_cover(&bytes).ok_or(CoreError::Unavailable("This playlist cover"))?;
    let temporary = file.with_extension(format!("{}.tmp", rand::random::<u64>()));
    std::fs::create_dir_all(file.parent().unwrap()).map_err(io_error)?;
    std::fs::write(&temporary, bytes)
        .and_then(|()| std::fs::rename(&temporary, file))
        .inspect_err(|_| {
            let _ = std::fs::remove_file(temporary);
        })
        .map_err(io_error)?;
    Ok(Some(cover))
}

pub(super) fn cover_controls(
    app: &CortlandApp,
    id: &str,
    busy: bool,
    cx: &mut Context<CortlandApp>,
) -> Div {
    let theme = app.theme();
    static PREVIEWS: OnceLock<[CoverImage; 3]> = OnceLock::new();
    let previews = PREVIEWS.get_or_init(|| {
        std::array::from_fn(|index| {
            CoverImage::from_rgba(playlist_cover_preset(index as u8, 48).into_rgba8())
        })
    });
    let button = |key, label, choice, cx: &mut Context<CortlandApp>| {
        let id = id.to_owned();
        let button = SettingsActionButton::new(
            key,
            label,
            theme,
            cx.listener(move |app, _, _, cx| app.change_playlist_cover(id.clone(), choice, cx)),
        )
        .disabled(busy);
        if let CoverChoice::Preset(index) = choice {
            button.leading(
                img(previews[usize::from(index)].clone())
                    .size(rems(0.9))
                    .rounded(rems(0.2)),
            )
        } else {
            button
        }
    };
    div()
        .flex()
        .items_center()
        .gap_3()
        .child(img(app.cover_for(id)).size(rems(4.5)))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_sm()
                        .text_color(theme.text_secondary)
                        .child("Cover on this device · applies immediately"),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .children(app.playlist_editor.cover(id).is_some().then(|| {
                            button("playlist-cover-default", "Reset", CoverChoice::Default, cx)
                        }))
                        .child(button(
                            "playlist-cover-import",
                            "Choose Image…",
                            CoverChoice::Import,
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex()
                        .gap_1()
                        .child(button(
                            "playlist-cover-ember",
                            "Ember",
                            CoverChoice::Preset(0),
                            cx,
                        ))
                        .child(button(
                            "playlist-cover-tide",
                            "Tide",
                            CoverChoice::Preset(1),
                            cx,
                        ))
                        .child(button(
                            "playlist-cover-dusk",
                            "Dusk",
                            CoverChoice::Preset(2),
                            cx,
                        )),
                ),
        )
}

#[cfg(test)]
mod tests {
    use super::{CoverChoice, bake_local_cover, read_cover, save_playlist_cover};

    #[test]
    fn cover_persists_across_reload_and_reset_restores_the_apple_source() {
        let folder =
            std::env::temp_dir().join(format!("cortland-cover-test-{}", rand::random::<u64>()));
        let file = folder.join("p.fixture.png");
        let saved = save_playlist_cover(&file, CoverChoice::Preset(1), None);
        let reloaded = read_cover(&file)
            .ok()
            .and_then(|bytes| bake_local_cover(&bytes));
        let reset = save_playlist_cover(&file, CoverChoice::Default, None);
        let _ = std::fs::remove_dir(folder);
        let saved = saved.unwrap().unwrap();
        let reloaded = reloaded.unwrap();
        assert_eq!(saved.backdrops[0].id, reloaded.backdrops[0].id);
        assert!(reset.unwrap().is_none());
        assert!(!file.exists());
    }
}
