use cortland_core::{Track, UploadMetadata};
use std::{
    fs,
    io::{Cursor, Read},
    path::{Component, Path},
    time::Duration,
};
use symphonia::core::{
    io::{MediaSourceStream, SeekBuffered},
    meta::StandardTagKey as Key,
    probe::Hint,
};

/// Look only in the named album of a managed Music library. Never treat
/// remote tags as paths or accept a filename alone as recording identity.
pub fn upload_metadata(music: &Path, track: &Track) -> Option<UploadMetadata> {
    if !track.cloud_upload || track.duration.is_zero() || track.title.is_empty() {
        return None;
    }
    for name in [&track.artist, &track.album] {
        if !matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        ) || name.contains(['/', '\\'])
        {
            return None;
        }
    }
    for folder in [
        "Music/Media.localized/Music",
        "Music/Media/Music",
        "Apple Music/Media/Music",
        "iTunes/iTunes Media/Music",
        "",
    ] {
        let root = music.join(folder);
        let album = root.join(&track.artist).join(&track.album);
        let Ok(album) = album.canonicalize() else {
            continue;
        };
        if !album.starts_with(root.canonicalize().ok()?) {
            continue;
        }
        let Ok(entries) = fs::read_dir(&album) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if !entry.file_type().is_ok_and(|t| t.is_file())
                || !path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| s.ends_with(&track.title))
                || !path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                    matches!(
                        s.to_ascii_lowercase().as_str(),
                        "m4a" | "mp3" | "flac" | "wav" | "mp4"
                    )
                })
            {
                continue;
            }
            if let Some(tags) = read_tags(&path, track) {
                return Some(tags);
            }
        }
    }
    None
}

fn read_tags(path: &Path, track: &Track) -> Option<UploadMetadata> {
    let source = MediaSourceStream::new(Box::new(fs::File::open(path).ok()?), Default::default());
    let (mut media, lyrics) = probe(source).ok()?;
    if probe_duration(&media)?.abs_diff(track.duration) > Duration::from_secs(1) {
        return None;
    }
    embedded(&mut media, Some(track), lyrics)
}

pub(crate) fn probe(
    mut source: MediaSourceStream,
) -> symphonia::core::errors::Result<(symphonia::core::probe::ProbeResult, Option<String>)> {
    let lyrics = id3_lyrics(&mut source);
    source.seek_buffered(0);
    let media = symphonia::default::get_probe().format(
        &Hint::new(),
        source,
        &Default::default(),
        &Default::default(),
    )?;
    Ok((media, lyrics))
}

// Symphonia 0.5 strips line breaks in Latin-1 USLT frames. Decode only a
// bounded leading tag and keep its bytes buffered for the audio demuxer.
fn id3_lyrics(source: &mut MediaSourceStream) -> Option<String> {
    let mut header = [0; 10];
    source.read_exact(&mut header).ok()?;
    if !header.starts_with(b"ID3") || header[6..].iter().any(|byte| *byte >= 128) {
        return None;
    }
    let size = header[6..]
        .iter()
        .fold(0_usize, |n, byte| (n << 7) | usize::from(*byte));
    if size > 4 * 1024 * 1024 {
        return None;
    }
    source.seek_buffered(0);
    source.ensure_seekback_buffer(size + header.len());
    let mut data = vec![0; size + header.len()];
    source.read_exact(&mut data).ok()?;
    if header[3] != 2 && !data.windows(4).any(|key| key == b"USLT") {
        return None;
    }
    let tag = id3::Tag::read_from2(Cursor::new(data)).ok()?;
    tag.lyrics()
        .map(|entry| entry.text.trim_end_matches('\0'))
        .find(|text| text.len() <= 256 * 1024 && !text.trim().is_empty())
        .map(str::to_owned)
}

pub(crate) fn probe_duration(media: &symphonia::core::probe::ProbeResult) -> Option<Duration> {
    let params = &media.format.default_track()?.codec_params;
    let time = params.time_base?.calc_time(params.n_frames?);
    Some(Duration::new(time.seconds, (time.frac * 1e9) as u32))
}

/// Local originals require an exact identity match. The streaming caller
/// already has the authenticated asset for this library ID.
pub(crate) fn embedded(
    media: &mut symphonia::core::probe::ProbeResult,
    local: Option<&Track>,
    lyrics: Option<String>,
) -> Option<UploadMetadata> {
    let container = media.format.metadata();
    let external = media.metadata.get();
    let revisions = [
        container.current(),
        external.as_ref().and_then(|m| m.current()),
    ];
    let tags = || revisions.into_iter().flatten().flat_map(|r| r.tags());
    let value = |key| {
        tags()
            .filter(|tag| tag.std_key == Some(key))
            .find_map(|tag| {
                use symphonia::core::meta::Value;
                match &tag.value {
                    Value::String(s) if s.len() <= 256 * 1024 && !s.trim().is_empty() => {
                        Some(s.clone())
                    }
                    Value::SignedInt(_) | Value::UnsignedInt(_) => Some(tag.value.to_string()),
                    _ => None,
                }
            })
    };
    if let Some(track) = local
        && (value(Key::TrackTitle).as_ref() != Some(&track.title)
            || value(Key::Artist).as_ref() != Some(&track.artist)
            || value(Key::Album).as_ref() != Some(&track.album))
    {
        return None;
    }
    Some(UploadMetadata {
        lyrics: lyrics.or_else(|| value(Key::Lyrics)),
        composer: value(Key::Composer),
        release_date: value(Key::ReleaseDate).or_else(|| value(Key::Date)),
        copyright: value(Key::Copyright),
        album_artist: value(Key::AlbumArtist),
        genre: value(Key::Genre),
        grouping: value(Key::ContentGroup),
        comment: value(Key::Comment),
        lyricist: value(Key::Lyricist).or_else(|| value(Key::Writer)),
        isrc: value(Key::IdentIsrc),
        track_number: value(Key::TrackNumber),
        disc_number: value(Key::DiscNumber),
        bpm: value(Key::Bpm),
        rating: value(Key::Rating),
    })
}

/// A matching original can supply embedded lyrics and a full release date.
/// Browsing a library must never start a playback request for every row.
pub fn upload_reader(
    music: Option<std::path::PathBuf>,
    cloud: Option<std::sync::Arc<crate::cloud::CloudLibrary>>,
) -> impl cortland_core::UploadSource {
    Reader { music, cloud }
}

struct Reader {
    music: Option<std::path::PathBuf>,
    cloud: Option<std::sync::Arc<crate::cloud::CloudLibrary>>,
}

impl cortland_core::UploadSource for Reader {
    fn revision(&self, id: &str) -> Option<cortland_core::UploadRevision> {
        self.cloud.as_ref()?.revision(id)
    }

    fn metadata(&self, track: &Track) -> Option<UploadMetadata> {
        let local = self
            .music
            .as_deref()
            .and_then(|path| upload_metadata(path, track));
        match self
            .cloud
            .as_ref()
            .and_then(|library| library.cached(&track.id))
        {
            Some(recording) => Some(recording.supplement(local.unwrap_or_default())),
            None => local,
        }
    }

    fn cloud_lyrics(&self, track: &Track) -> cortland_core::CoreResult<Option<String>> {
        match &self.cloud {
            Some(library) if track.cloud_upload => library.require_cloud_lyrics(&track.id),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::{CoreError, CoreResult, TokenProvider, UploadSource};
    use std::sync::Arc;

    struct NoRequests;

    impl TokenProvider for NoRequests {
        fn developer_or_web_token(&self) -> CoreResult<String> {
            panic!("missing Store authorization should not resolve playback")
        }

        fn media_user_token(&self) -> CoreResult<Option<String>> {
            panic!("missing Store authorization should not resolve playback")
        }
    }

    #[test]
    fn missing_attachment_access_is_not_an_empty_lyrics_response() {
        let cloud = Arc::new(crate::cloud::CloudLibrary::new(Arc::new(NoRequests)));
        let reader = upload_reader(None, Some(cloud));
        let mut track = cortland_core::sample_library().default_collection().tracks[0].clone();
        assert!(reader.cloud_lyrics(&track).unwrap().is_none());
        track.cloud_upload = true;
        track.id = "i.example".into();
        assert!(matches!(
            reader.cloud_lyrics(&track),
            Err(CoreError::AuthRequired(_))
        ));
    }
}
