mod lyrics;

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
    upload_metadata_for_album(music, track, None)
}

fn folder_name(name: &str) -> bool {
    !name.contains(['/', '\\'])
        && matches!(
            Path::new(name).components().next(),
            Some(Component::Normal(_))
        )
}

/// Folder names are hints only. Require one matching original across all
/// managed layouts, even if two artists have the same song on a compilation.
pub fn upload_metadata_for_album(
    music: &Path,
    track: &Track,
    album_artist: Option<&str>,
) -> Option<UploadMetadata> {
    if !track.cloud_upload
        || track.duration.is_zero()
        || track.title.is_empty()
        || track.artist.is_empty()
        || !folder_name(&track.album)
    {
        return None;
    }
    let music = music.canonicalize().ok()?;
    let mut visited = std::collections::HashSet::new();
    let mut found = None;
    for folder in [
        "Music/Media.localized/Music",
        "Music/Media/Music",
        "Apple Music/Media/Music",
        "iTunes/iTunes Media/Music",
        "",
    ] {
        let Ok(root) = music.join(folder).canonicalize() else {
            continue;
        };
        if !root.starts_with(&music) {
            continue;
        }
        for name in [
            Some(track.artist.as_str()),
            album_artist,
            Some("Compilations"),
        ]
        .into_iter()
        .flatten()
        .filter(|s| folder_name(s))
        {
            let Ok(album) = root.join(name).join(&track.album).canonicalize() else {
                continue;
            };
            if !album.starts_with(&root) || !visited.insert(album.clone()) {
                continue;
            }
            for tags in album_tags(&album, track) {
                if found.replace(tags).is_some() {
                    return None;
                }
            }
        }
    }
    found
}

fn album_tags<'a>(album: &Path, track: &'a Track) -> impl Iterator<Item = UploadMetadata> + 'a {
    fs::read_dir(album)
        .into_iter()
        .flatten()
        .filter_map(move |entry| {
            let entry = entry.ok()?;
            let path = entry.path();
            if !entry.file_type().ok()?.is_file()
                || !path.file_stem()?.to_str()?.ends_with(&track.title)
                || !matches!(
                    path.extension()?.to_str()?.to_ascii_lowercase().as_str(),
                    "m4a" | "mp3" | "flac" | "wav" | "mp4"
                )
            {
                return None;
            }
            read_tags(&path, track)
        })
}

fn read_tags(path: &Path, track: &Track) -> Option<UploadMetadata> {
    let source = MediaSourceStream::new(Box::new(fs::File::open(path).ok()?), Default::default());
    let (mut media, lyrics) = probe(source).ok()?;
    if probe_duration(&media)?.abs_diff(track.duration) > Duration::from_secs(1) {
        return None;
    }
    let tags = embedded(&mut media, Some(track), lyrics)?;
    if let (Some(expected), Some(actual)) = (&track.isrc, &tags.isrc)
        && !expected.trim().is_empty()
        && !expected.trim().eq_ignore_ascii_case(actual.trim())
    {
        return None;
    }
    Some(tags)
}

pub(crate) fn probe(
    mut source: MediaSourceStream,
) -> symphonia::core::errors::Result<(symphonia::core::probe::ProbeResult, Option<String>)> {
    let tag = leading_tag(&mut source);
    source.seek_buffered(0);
    let media = symphonia::default::get_probe().format(
        &Hint::new(),
        source,
        &Default::default(),
        &Default::default(),
    )?;
    let lyrics = tag.and_then(|tag| lyrics::read(&tag, probe_duration(&media)));
    Ok((media, lyrics))
}

// Symphonia 0.5 strips line breaks in Latin-1 USLT frames. Decode only a
// bounded leading tag and keep its bytes buffered for the audio demuxer.
fn leading_tag(source: &mut MediaSourceStream) -> Option<id3::Tag> {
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
    if header[3] != 2 && !data.windows(4).any(|key| matches!(key, b"USLT" | b"SYLT")) {
        return None;
    }
    id3::partial_tag_ok(id3::Tag::read_from2(Cursor::new(data))).ok()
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
        self.metadata_for_album(track, None)
    }

    fn metadata_for_album(
        &self,
        track: &Track,
        album_artist: Option<&str>,
    ) -> Option<UploadMetadata> {
        let cached = self
            .cloud
            .as_ref()
            .and_then(|library| library.cached(&track.id));
        let local = self.music.as_deref().and_then(|path| {
            let artist = album_artist.or_else(|| {
                let recording = cached.as_ref()?;
                recording
                    .library_tags()
                    .and_then(|tags| tags.album_artist.as_deref())
                    .or_else(|| recording.stream_tags()?.album_artist.as_deref())
                    .or(recording.playlist_artist_name.as_deref())
            });
            upload_metadata_for_album(path, track, artist)
        });
        match cached {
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

    fn original() -> (Track, Vec<u8>) {
        use id3::TagLike;
        let mut track = cortland_core::sample_library().default_collection().tracks[0].clone();
        track.cloud_upload = true;
        track.id = "i.test".into();
        track.title = "Song".into();
        track.artist = "Guest".into();
        track.album = "Collection".into();
        track.duration = Duration::from_secs(2);
        track.isrc = Some("USAAA1234567".into());
        let mut tag = id3::Tag::new();
        tag.set_artist(&track.artist);
        tag.set_title(&track.title);
        tag.set_album(&track.album);
        tag.set_album_artist("Ensemble");
        tag.set_text("TSRC", "USAAA1234567");
        tag.add_frame(id3::frame::Lyrics {
            lang: "eng".into(),
            description: String::new(),
            text: "[00:00.50]One\n[00:01.00]Two".into(),
        });
        let mut data = Vec::new();
        tag.write_to(&mut data, id3::Version::Id3v23).unwrap();
        let len = 32000_u32;
        data.extend_from_slice(b"RIFF");
        data.extend_from_slice(&(36 + len).to_le_bytes());
        data.extend_from_slice(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
        data.extend_from_slice(b"\x40\x1f\0\0\x80\x3e\0\0\x02\0\x10\0data");
        data.extend_from_slice(&len.to_le_bytes());
        data.resize(data.len() + len as usize, 0);
        (track, data)
    }

    #[test]
    fn compilation_originals_require_unique_matching_tags_and_no_cloud_read() {
        let dir = tempfile::tempdir().unwrap();
        let (mut track, data) = original();
        let root = dir.path().join("Music/Media/Music");
        let album = root.join("Ensemble/Collection");
        fs::create_dir_all(&album).unwrap();
        fs::write(album.join("01 Song.wav"), &data).unwrap();
        let reader = upload_reader(Some(dir.path().to_owned()), None);
        assert!(reader.metadata(&track).is_none());
        let tags = reader.metadata_for_album(&track, Some("Ensemble")).unwrap();
        assert_eq!(tags.lyrics.as_deref(), Some("[00:00.50]One\n[00:01.00]Two"));
        assert_eq!(tags.album_artist.as_deref(), Some("Ensemble"));
        assert!(
            reader
                .metadata_for_album(&track, Some("../Ensemble"))
                .is_none()
        );
        let compilation = root.join("Compilations/Collection");
        fs::create_dir_all(&compilation).unwrap();
        fs::write(compilation.join("01 Song.wav"), data).unwrap();
        assert!(
            reader
                .metadata_for_album(&track, Some("Ensemble"))
                .is_none()
        );
        assert!(reader.metadata(&track).is_some());
        track.isrc = Some("USAAA9999999".into());
        assert!(reader.metadata(&track).is_none());
        track.isrc = None;
        track.artist = "Someone Else".into();
        assert!(reader.metadata(&track).is_none());
    }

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
