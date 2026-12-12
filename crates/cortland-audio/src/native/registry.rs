use super::MediaSource;
use cortland_core::{CoreError, CoreResult, PlaybackPreference};
use serde::Deserialize;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

/// Local media paths indexed by catalog track ID and playback preference.
pub struct MediaLibrary {
    directory: PathBuf,
    tracks: BTreeMap<String, Renditions>,
}

impl std::fmt::Debug for MediaLibrary {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MediaLibrary")
            .field("track_count", &self.tracks.len())
            .finish_non_exhaustive()
    }
}

#[derive(Deserialize)]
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
        let read_error = |error: std::io::Error| {
            CoreError::Playback(format!("Could not read media manifest ({})", error.kind()))
        };
        let absolute = std::path::absolute(path).map_err(read_error)?;
        if !fs::metadata(&absolute).map_err(read_error)?.is_file() {
            return Err(CoreError::Playback("Expected a media manifest file".into()));
        }
        let contents = fs::read(&absolute).map_err(read_error)?;
        let directory = absolute
            .parent()
            .ok_or_else(|| CoreError::Playback("Expected a media manifest file".into()))?;
        Self::parse(directory, &contents)
    }

    fn parse(directory: &Path, contents: &[u8]) -> CoreResult<Self> {
        // Serde details may quote unknown fields, signed media URLs or tokens.
        let tracks: BTreeMap<String, Renditions> =
            serde_json::from_slice(contents).map_err(|error| {
                CoreError::Playback(format!(
                    "Invalid media manifest at line {}, column {}",
                    error.line(),
                    error.column()
                ))
            })?;
        if tracks.is_empty() {
            return Err(CoreError::Playback(
                "Media manifest needs at least one track".into(),
            ));
        }
        for (id, renditions) in &tracks {
            if id.trim().is_empty() || id.trim() != id {
                return Err(CoreError::Playback(
                    "Invalid catalog track ID in media manifest".into(),
                ));
            }
            if renditions.path(PlaybackPreference::Automatic).is_none() {
                return Err(CoreError::Playback(
                    "A media manifest track has no media paths".into(),
                ));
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
                    return Err(CoreError::Playback(
                        "Media manifest entries require local file paths".into(),
                    ));
                }
            }
        }

        Ok(Self {
            directory: directory.to_owned(),
            tracks,
        })
    }
}

impl MediaSource for MediaLibrary {
    fn resolve(&self, track_id: &str, preference: PlaybackPreference) -> CoreResult<PathBuf> {
        let path = self
            .tracks
            .get(track_id)
            .ok_or_else(|| CoreError::Playback("Track is missing from the media library".into()))?
            .path(preference)
            .ok_or_else(|| {
                CoreError::Playback(format!("Track has no {preference:?} media in the library"))
            })?;
        let path = self.directory.join(path);
        let metadata = fs::metadata(&path).map_err(|error| {
            CoreError::Playback(format!("Could not access local media ({})", error.kind()))
        })?;
        if !metadata.is_file() {
            return Err(CoreError::Playback("Expected a local media file".into()));
        }
        Ok(path)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manifest_diagnostics_never_quote_paths_ids_or_values() {
        let root = Path::new("private-marker");
        for input in [
            r#"{"42":{"stereo":"https://example.invalid/song?sig=private-marker"}}"#,
            r#"{"42":{"private-marker":true}}"#,
            r#"{"private-marker ":{"lossless":"song.m4a"}}"#,
            r#"{"private-marker":{}}"#,
        ] {
            let error = MediaLibrary::parse(root, input.as_bytes()).unwrap_err();
            assert!(!error.to_string().contains("private-marker"));
        }
        let library = MediaLibrary::parse(
            root,
            br#"{"private-marker":{"stereo":"private-marker.m4a"}}"#,
        )
        .unwrap();
        assert!(!format!("{library:?}").contains("private-marker"));
        for (id, quality) in [
            ("private-marker", PlaybackPreference::Stereo),
            ("private-marker", PlaybackPreference::Lossless),
            ("private-marker-unknown", PlaybackPreference::Automatic),
        ] {
            let error = library.resolve(id, quality).unwrap_err();
            assert!(!error.to_string().contains("private-marker"));
        }
    }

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
