use super::MediaSource;
use cortland_core::{CoreError, CoreResult, PlaybackPreference};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Local media paths indexed by catalog track ID and playback preference.
#[derive(Debug)]
pub struct MediaLibrary {
    directory: PathBuf,
    tracks: BTreeMap<String, Renditions>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Renditions {
    stereo: Option<PathBuf>,
    lossless: Option<PathBuf>,
    hi_res_lossless: Option<PathBuf>,
    dolby_atmos: Option<PathBuf>,
}

impl Renditions {
    fn path(&self, preference: PlaybackPreference) -> Option<&Path> {
        match preference {
            PlaybackPreference::Automatic => self
                .lossless
                .as_deref()
                .or(self.hi_res_lossless.as_deref())
                .or(self.stereo.as_deref())
                .or(self.dolby_atmos.as_deref()),
            PlaybackPreference::Stereo => self.stereo.as_deref(),
            PlaybackPreference::Lossless => self.lossless.as_deref(),
            PlaybackPreference::HiResLossless => self.hi_res_lossless.as_deref(),
            PlaybackPreference::DolbyAtmos => self.dolby_atmos.as_deref(),
        }
    }
}

impl MediaLibrary {
    /// Load a JSON object keyed by catalog track ID, with one or more of
    /// `stereo`, `lossless`, `hi_res_lossless`, or `dolby_atmos` per track.
    /// Relative media paths resolve beside the manifest. Automatic playback
    /// prefers lossless, then hi-res lossless, stereo, and Atmos.
    pub fn from_manifest(path: impl AsRef<Path>) -> CoreResult<Self> {
        let path = path.as_ref();
        let invalid = |reason: &dyn std::fmt::Display| {
            CoreError::Playback(format!("Media library {}: {reason}", path.display()))
        };
        let absolute = std::path::absolute(path).map_err(|error| invalid(&error))?;
        if !fs::metadata(&absolute)
            .map_err(|error| invalid(&error))?
            .is_file()
        {
            return Err(invalid(&"expected a manifest file path"));
        }
        let contents = fs::read(&absolute).map_err(|error| invalid(&error))?;
        let tracks: BTreeMap<String, Renditions> =
            serde_json::from_slice(&contents).map_err(|error| invalid(&error))?;
        if tracks.is_empty() {
            return Err(invalid(&"expected at least one track"));
        }
        for (id, renditions) in &tracks {
            if id.trim().is_empty() || id.trim() != id {
                return Err(invalid(&format!("invalid catalog track ID {id:?}")));
            }
            if renditions.path(PlaybackPreference::Automatic).is_none() {
                return Err(invalid(&format!("track {id:?} has no media paths")));
            }
            for media in [
                &renditions.stereo,
                &renditions.lossless,
                &renditions.hi_res_lossless,
                &renditions.dolby_atmos,
            ]
            .into_iter()
            .flatten()
            {
                let value = media.to_string_lossy();
                if value.trim().is_empty()
                    || value.contains("://")
                    || value.starts_with("//")
                    || value.starts_with("\\\\")
                {
                    return Err(invalid(&format!(
                        "track {id:?} needs a local file path, got {value:?}"
                    )));
                }
            }
        }

        let directory = absolute
            .parent()
            .ok_or_else(|| invalid(&"expected a manifest file path"))?
            .to_owned();
        Ok(Self { directory, tracks })
    }
}

impl MediaSource for MediaLibrary {
    fn resolve(&self, track_id: &str, preference: PlaybackPreference) -> CoreResult<PathBuf> {
        let path = self
            .tracks
            .get(track_id)
            .ok_or_else(|| {
                CoreError::Playback(format!(
                    "Track {track_id:?} is missing from the media library"
                ))
            })?
            .path(preference)
            .ok_or_else(|| {
                CoreError::Playback(format!(
                    "Track {track_id:?} has no {preference:?} media in the library"
                ))
            })?;
        let path = self.directory.join(path);
        let metadata = fs::metadata(&path).map_err(|error| {
            CoreError::Playback(format!(
                "Couldn't access media for track {track_id:?} at {}: {error}",
                path.display()
            ))
        })?;
        if !metadata.is_file() {
            return Err(CoreError::Playback(format!(
                "Media for track {track_id:?} must be a file: {}",
                path.display()
            )));
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn automatic_prioritizes_lossless_and_explicit_preferences_require_a_match() {
        let renditions: Renditions = serde_json::from_str(
            r#"{"lossless":"standard.flac","hi_res_lossless":"high.flac","stereo":"stereo.m4a"}"#,
        )
        .unwrap();

        assert_eq!(
            renditions.path(PlaybackPreference::Automatic),
            Some(Path::new("standard.flac"))
        );
        assert_eq!(
            renditions.path(PlaybackPreference::HiResLossless),
            Some(Path::new("high.flac"))
        );
        assert_eq!(renditions.path(PlaybackPreference::DolbyAtmos), None);
    }
}
