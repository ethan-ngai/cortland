use cortland_core::{AppSettings, CoreError, CoreResult};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, BufWriter, Write},
    path::{Path, PathBuf},
};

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

pub(crate) fn load_with<T>(
    path: &Path,
    decode: impl FnOnce(&[u8]) -> serde_json::Result<T>,
) -> CoreResult<Option<T>> {
    match fs::read(path) {
        Ok(content) => decode(&content)
            .map(Some)
            .map_err(|error| io_error("read", path, error)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(io_error("read", path, error)),
    }
}

pub(crate) fn save(path: &Path, value: &impl Serialize) -> CoreResult<()> {
    let directory = path.parent().expect("settings file has a parent directory");
    fs::create_dir_all(directory).map_err(|error| io_error("save", path, error))?;
    let mut file = tempfile::NamedTempFile::new_in(directory)
        .map_err(|error| io_error("save", path, error))?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        serde_json::to_writer_pretty(&mut writer, value)
            .map_err(|error| io_error("save", path, error))?;
        writer
            .flush()
            .map_err(|error| io_error("save", path, error))?;
    }
    file.as_file()
        .sync_all()
        .map_err(|error| io_error("save", path, error))?;
    file.persist(path)
        .map_err(|error| io_error("save", path, error))?;
    Ok(())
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
