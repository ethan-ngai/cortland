use cortland_core::{AppSettings, CoreError, CoreResult};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, BufWriter, Read, Write},
    path::{Path, PathBuf},
    time::SystemTime,
};

#[cfg(legacy_account)]
pub(crate) fn connection_path() -> CoreResult<PathBuf> {
    Ok(config_dir()?.join("apple-music.json"))
}

pub(crate) fn app_settings_path() -> CoreResult<PathBuf> {
    Ok(config_dir()?.join("settings.json"))
}

fn config_dir() -> CoreResult<PathBuf> {
    dirs::config_dir()
        .map(|dir| dir.join("Cortland"))
        .ok_or_else(|| {
            CoreError::Settings("Could not find the user configuration directory".into())
        })
}

pub(crate) fn load_app_settings(
    path: &Path,
    legacy_playback_path: Option<&Path>,
) -> CoreResult<AppSettings> {
    if let Some(settings) = load(path)? {
        return Ok(settings);
    }
    let mut settings = AppSettings::default();
    if let Some(legacy) = legacy_playback_path
        && let Some(playback) = load(legacy)?
    {
        settings.playback = playback;
        save_app_settings(path, &settings)?;
    }
    Ok(settings)
}

pub(crate) fn save_app_settings(path: &Path, settings: &AppSettings) -> CoreResult<()> {
    save(path, settings)
}

pub(crate) fn load<T: DeserializeOwned>(path: &Path) -> CoreResult<Option<T>> {
    load_with(path, |bytes| serde_json::from_slice(bytes))
}

pub(crate) fn open_local_file(path: &Path, write: bool) -> io::Result<fs::File> {
    if fs::symlink_metadata(path).is_ok_and(|meta| !meta.is_file()) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular file",
        ));
    }
    let mut options = fs::OpenOptions::new();
    options.read(true).write(write).create(write);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options
            .mode(0o600)
            .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "Expected a regular file",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if metadata.nlink() != 1 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Expected a private file",
            ));
        }
    }
    Ok(file)
}

const LOCAL_FILE_LIMIT: u64 = 128 * 1024 * 1024;

pub(crate) fn load_with<T>(
    path: &Path,
    decode: impl FnOnce(&[u8]) -> serde_json::Result<T>,
) -> CoreResult<Option<T>> {
    match open_local_file(path, false) {
        Ok(file) => {
            let mut bytes = Vec::new();
            file.take(LOCAL_FILE_LIMIT + 1)
                .read_to_end(&mut bytes)
                .map_err(|error| io_error("read", path, error))?;
            if bytes.len() as u64 > LOCAL_FILE_LIMIT {
                return Err(io_error("read", path, "file exceeds the local data limit"));
            }
            // Serde errors can quote user data, including signed artwork URLs.
            decode(&bytes).map(Some).map_err(|error| {
                io_error(
                    "read",
                    path,
                    format!(
                        "invalid data at line {}, column {}",
                        error.line(),
                        error.column()
                    ),
                )
            })
        }
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error("read", path, error)),
    }
}

pub(crate) fn save(path: &Path, value: &impl Serialize) -> CoreResult<()> {
    save_with_limit(path, value, LOCAL_FILE_LIMIT)
}

/// Large machine-written files skip the indentation.
pub(crate) fn save_compact(path: &Path, value: &impl Serialize) -> CoreResult<fs::Metadata> {
    replace_checkpoint(path, LOCAL_FILE_LIMIT, |file| {
        let mut writer = BufWriter::with_capacity(64 * 1024, file);
        serde_json::to_writer(&mut writer, value).map_err(io::Error::from)?;
        writer.flush()
    })
}

pub(crate) fn save_bytes(path: &Path, bytes: &[u8]) -> CoreResult<()> {
    replace_checkpoint(path, LOCAL_FILE_LIMIT, |file| file.write_all(bytes)).map(drop)
}

/// Tells whether another writer replaced a file since it was read or saved.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) struct FileStamp {
    len: u64,
    modified: Option<SystemTime>,
    #[cfg(unix)]
    inode: u64,
}

impl FileStamp {
    pub(crate) fn new(metadata: &fs::Metadata) -> Self {
        Self {
            len: metadata.len(),
            modified: metadata.modified().ok(),
            #[cfg(unix)]
            inode: std::os::unix::fs::MetadataExt::ino(metadata),
        }
    }

    pub(crate) fn read(path: &Path) -> Option<Self> {
        fs::symlink_metadata(path).ok().as_ref().map(Self::new)
    }

    pub(crate) fn len(&self) -> u64 {
        self.len
    }
}

fn save_with_limit(path: &Path, value: &impl Serialize, limit: u64) -> CoreResult<()> {
    replace_checkpoint(path, limit, |file| {
        let mut writer = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, value).map_err(io::Error::from)?;
        writer.flush()
    })
    .map(drop)
}

fn replace_checkpoint(
    path: &Path,
    limit: u64,
    write: impl FnOnce(&mut fs::File) -> io::Result<()>,
) -> CoreResult<fs::Metadata> {
    let directory = path.parent().expect("settings file has a parent directory");
    fs::create_dir_all(directory).map_err(|error| io_error("save", path, error))?;
    let mut file = tempfile::NamedTempFile::new_in(directory)
        .map_err(|error| io_error("save", path, error))?;
    write(file.as_file_mut()).map_err(|error| io_error("save", path, error))?;
    let metadata = file
        .as_file()
        .metadata()
        .map_err(|error| io_error("save", path, error))?;
    if metadata.len() > limit {
        return Err(io_error("save", path, "file exceeds the local data limit"));
    }
    file.as_file()
        .sync_all()
        .map_err(|error| io_error("save", path, error))?;
    file.persist(path)
        .map_err(|error| io_error("save", path, error))?;
    Ok(metadata)
}

pub(crate) fn io_error(action: &str, path: &Path, error: impl std::fmt::Display) -> CoreError {
    CoreError::Settings(format!(
        "Could not {action} {}: {error}",
        path.file_name().unwrap_or_default().to_string_lossy()
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::{AtmosMode, PlaybackSettings, StereoQuality, ThemePreference};

    #[test]
    fn interrupted_checkpoint_keeps_the_previous_session() {
        use std::io::BufRead;
        use std::process::{Command, Stdio};

        const CHILD: &str = "CORTLAND_TEST_CHECKPOINT_DIR";
        if let Some(root) = std::env::var_os(CHILD) {
            let path = Path::new(&root).join("session.json");
            // The parent kills this process after the partial write but before persist.
            let _ = replace_checkpoint(&path, LOCAL_FILE_LIMIT, |file| {
                file.write_all(b"{")?;
                println!("partial checkpoint ready");
                io::stdout().flush()?;
                let _ = io::stdin().read(&mut [0]);
                Err(io::ErrorKind::Interrupted.into())
            });
            return;
        }

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let queue = (0..10_000).collect::<Vec<u32>>();
        save(&path, &queue).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "preferences::tests::interrupted_checkpoint_keeps_the_previous_session",
                "--nocapture",
            ])
            .env(CHILD, dir.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let ready = io::BufReader::new(child.stdout.take().unwrap())
            .lines()
            .any(|line| line.unwrap().contains("partial checkpoint ready"));
        let _ = child.kill();
        let status = child.wait().unwrap();
        assert!(ready && !status.success());
        assert_eq!(load::<Vec<u32>>(&path).unwrap(), Some(queue));
        save(&path, &42).unwrap();
        assert_eq!(load::<u32>(&path).unwrap(), Some(42));
    }

    #[test]
    fn disk_full_after_partial_write_preserves_checkpoint_and_removes_temp_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        save(&path, &123).unwrap();
        let result = replace_checkpoint(&path, LOCAL_FILE_LIMIT, |file| {
            file.write_all(b"456")?;
            Err(io::ErrorKind::StorageFull.into())
        });
        assert!(result.is_err());
        assert_eq!(load::<u32>(&path).unwrap(), Some(123));
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
        save(&path, &789).unwrap();
        assert_eq!(load::<u32>(&path).unwrap(), Some(789));
    }

    #[test]
    fn oversized_save_keeps_the_previous_readable_file() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("session.json");
        save_with_limit(&file, &123, 3).unwrap();
        assert!(save_with_limit(&file, &1234, 3).is_err());
        assert_eq!(load::<u32>(&file).unwrap(), Some(123));
    }

    #[test]
    fn invalid_preferences_never_echo_field_contents() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("settings.json");
        fs::write(&file, r#""signed-private-value""#).unwrap();
        let error = load::<u64>(&file).unwrap_err().to_string();
        assert!(!error.contains("signed-private-value"));
        assert!(error.contains("line 1"));
    }

    #[cfg(unix)]
    #[test]
    fn local_state_rejects_links_and_creates_private_checkpoints() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("position");
        let link = dir.path().join("alias");
        open_local_file(&file, true).unwrap();
        assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o077, 0);
        symlink(&file, &link).unwrap();
        assert!(open_local_file(&link, true).is_err());
        assert!(open_local_file(&link, false).is_err());
        let alias = dir.path().join("other");
        fs::hard_link(&file, &alias).unwrap();
        assert!(open_local_file(&alias, true).is_err());
        assert!(open_local_file(&alias, false).is_err());
    }

    #[test]
    fn app_settings_fall_back_to_defaults_or_legacy_playback() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let legacy = directory
            .path()
            .join("profile")
            .join("cortland-playback.json");
        assert_eq!(
            load_app_settings(&path, None).unwrap(),
            AppSettings::default()
        );
        assert_eq!(
            load_app_settings(&path, Some(&legacy)).unwrap(),
            AppSettings::default()
        );

        let playback = PlaybackSettings {
            atmos: AtmosMode::AlwaysOn,
            quality: StereoQuality::HighQuality,
            sound_check: true,
            ..PlaybackSettings::default()
        };
        save(&legacy, &playback).unwrap();
        let mut settings = load_app_settings(&path, Some(&legacy)).unwrap();
        assert_eq!(
            settings,
            AppSettings {
                playback,
                ..AppSettings::default()
            }
        );

        assert_eq!(load_app_settings(&path, None).unwrap(), settings);

        settings.appearance.theme_mode = ThemePreference::Light;
        settings.playback = PlaybackSettings::default();
        save_app_settings(&path, &settings).unwrap();
        assert_eq!(load_app_settings(&path, Some(&legacy)).unwrap(), settings);
        assert_eq!(load::<PlaybackSettings>(&legacy).unwrap(), Some(playback));

        settings.appearance.ambient_backdrop = false;
        save_app_settings(&path, &settings).unwrap();
        assert_eq!(load_app_settings(&path, Some(&legacy)).unwrap(), settings);
    }

    #[test]
    fn private_session_ends_at_restart_without_resetting_history_preference() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let mut settings = AppSettings::default();
        settings.integrations.private_session = true;
        settings.integrations.use_listening_history = false;
        save_app_settings(&path, &settings).unwrap();
        let restored = load_app_settings(&path, None).unwrap();
        assert!(!restored.integrations.private_session);
        assert!(!restored.integrations.use_listening_history);
    }

    #[test]
    fn legacy_ambient_backdrop_values_round_trip_as_booleans() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");

        for (mode, expected) in [("off", false), ("dynamic", true), ("subtle", true)] {
            fs::write(
                &path,
                serde_json::to_vec(&serde_json::json!({
                    "appearance": {"ambient_backdrop": mode}
                }))
                .unwrap(),
            )
            .unwrap();
            let settings = load_app_settings(&path, None).unwrap();
            assert_eq!(settings.appearance.ambient_backdrop, expected);

            save_app_settings(&path, &settings).unwrap();
            let stored: serde_json::Value = load(&path).unwrap().unwrap();
            assert_eq!(stored["appearance"]["ambient_backdrop"], expected);
            assert_eq!(load_app_settings(&path, None).unwrap(), settings);
        }
    }

    #[test]
    fn customized_controls_round_trip_and_reset_independently() {
        use cortland_core::{SettingsSection, Shortcut, SidebarItem};
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("settings.json");
        let mut settings = AppSettings::default();
        settings
            .keybindings
            .bind(Shortcut::PlayPause, "shift-p")
            .unwrap();
        settings
            .appearance
            .move_item(SidebarItem::Home, SidebarItem::Radio);
        SidebarItem::New.set_visible(&mut settings.appearance.sidebar_entries, false);
        save_app_settings(&path, &settings).unwrap();
        let mut restored = load_app_settings(&path, None).unwrap();
        assert_eq!(restored, settings);
        restored.reset_section(SettingsSection::Appearance);
        assert_eq!(restored.appearance, AppSettings::default().appearance);
        assert_eq!(
            restored.keybindings.action("shift-p"),
            Some(Shortcut::PlayPause)
        );
        restored.reset_section(SettingsSection::Keybindings);
        assert_eq!(restored, AppSettings::default());
    }

    #[test]
    fn app_settings_load_partial_json_and_clamp_numeric_fields() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        fs::write(
            &path,
            r#"{
                "appearance": {"sidebar_entries": {"home": false}},
                "playback_behavior": {"crossfade_secs": -1},
                "output": {
                    "balance": 200, "eq_preamp_db": -200,
                    "eq_bands_db": [-200, -2, -1, 0, 1, 2, 12, 200, 0, 0]
                }
            }"#,
        )
        .unwrap();
        let mut expected = AppSettings::default();
        expected.appearance.sidebar_entries.home = false;
        expected.playback_behavior.crossfade_secs = 1;
        expected.output.balance = 100;
        expected.output.eq_preamp_db = -12;
        expected.output.eq_bands_db = [-12, -2, -1, 0, 1, 2, 12, 12, 0, 0];
        assert_eq!(load_app_settings(&path, None).unwrap(), expected);

        fs::write(
            &path,
            r#"{"playback_behavior":{"crossfade_secs":300},"output":{"balance":-200}}"#,
        )
        .unwrap();
        let settings = load_app_settings(&path, None).unwrap();
        assert_eq!(settings.playback_behavior.crossfade_secs, 12);
        assert_eq!(settings.output.balance, -100);
    }

    #[test]
    fn corrupt_app_settings_report_an_error_even_when_legacy_exists() {
        let directory = tempfile::tempdir().unwrap();
        let path = directory.path().join("settings.json");
        let legacy = directory.path().join("cortland-playback.json");
        fs::write(&path, "{").unwrap();
        save(&legacy, &PlaybackSettings::default()).unwrap();
        assert!(load_app_settings(&path, Some(&legacy)).is_err());
    }

    #[test]
    fn profile_settings_default_and_round_trip_after_replacement() {
        let profile = tempfile::tempdir().unwrap();
        let path = profile.path().join("cortland-playback.json");
        assert_eq!(load::<PlaybackSettings>(&path).unwrap(), None);
        fs::write(&path, r#"{"sound_check":true}"#).unwrap();
        let partial: PlaybackSettings = load(&path).unwrap().unwrap();
        assert!(partial.sound_check);
        assert_eq!(partial.atmos, AtmosMode::Automatic);

        let settings = PlaybackSettings {
            atmos: AtmosMode::AlwaysOn,
            quality: StereoQuality::HiResLossless,
            ..partial
        };
        save(&path, &settings).unwrap();
        assert_eq!(load(&path).unwrap(), Some(settings));
    }
}
