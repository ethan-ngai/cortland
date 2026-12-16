//! Combined metadata for an exact personal upload. Media range reads are
//! opt-in. Never open an output device or contact third-party lyrics services.
use super::{Services, error_code};
use cortland_core::{CoreResult, UploadMetadata};
use cortland_native::cloud::{Recording, ResolvedTags, TagSource};
use cortland_native::daap::{CloudCursor, CloudPage, CloudSong};
use serde::Deserialize;
use serde_json::{Value, json};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct SongPage {
    cursor: Option<CloudCursor>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(super) struct Details {
    id: String,
    #[serde(default)]
    include_stream_tags: bool,
    #[serde(default)]
    include_cloud_lyrics: bool,
    cloud_song_page: Option<SongPage>,
}

impl Services {
    pub(super) fn upload_details(&self, request: Details) -> CoreResult<Value> {
        let id = request.id.as_str();
        let library = self.uploads.library_upload(id)?;
        let local = self.music.as_deref().and_then(|path| {
            cortland_native::upload_metadata_for_album(
                path,
                &library.track,
                library.album_artist.as_deref(),
            )
        });
        // The probe resolves the signed asset and publishes its playback
        // metadata before reading media. Never repeat that POST on failure.
        let (recording, playback_error, stream_error) = if request.include_stream_tags {
            match self.uploads.probe_upload_metadata(id, Default::default()) {
                Ok(recording) => (Some(recording), None, None),
                Err(error) => {
                    let cached = self.cloud.cached(id);
                    let code = error_code(error);
                    let playback_error = cached.is_none().then_some(code);
                    (cached, playback_error, Some(code))
                }
            }
        } else {
            match self.cloud.recording(id) {
                Ok(recording) => (Some(recording), None, None),
                Err(error) => (None, Some(error_code(error)), None),
            }
        };
        let mut resolved =
            ResolvedTags::resolve(local.as_ref(), Some(&library.tags()), recording.as_ref());
        let song = cloud_song(
            &mut resolved,
            recording.as_ref(),
            request.cloud_song_page,
            |cursor| self.cloud.songs(None, cursor),
        );
        let attachment = attachment_status(
            &mut resolved,
            request.include_cloud_lyrics,
            recording.as_ref(),
            |cloud_id| self.cloud.attachment_lyrics(cloud_id),
        );
        let duration = recording
            .as_ref()
            .and_then(Recording::stream_duration)
            .filter(|duration| !duration.is_zero())
            .unwrap_or(library.track.duration);
        let lyrics = resolved
            .tags
            .lyrics
            .as_deref()
            .map(|text| cortland_apple::parse_upload_lyrics(text, duration));
        Ok(json!({
            "parsedLyrics": lyrics,
            "library": library,
            "localMatched": local.is_some(),
            "playback": recording,
            "playbackError": playback_error,
            "streamProbed": resolved.stream.is_some(),
            "streamError": stream_error,
            "attachmentStatus": attachment,
            "cloudSong": song,
            "resolved": resolved,
        }))
    }
}

// Bound each explicit lookup to one revision-checked Store page. Never
// expose unrelated library rows or match on the DAAP item ID or a title.
fn cloud_song(
    resolved: &mut ResolvedTags<'_>,
    recording: Option<&Recording>,
    page: Option<SongPage>,
    read: impl FnOnce(Option<CloudCursor>) -> CoreResult<CloudPage<CloudSong>>,
) -> Value {
    let Some(page) = page else { return Value::Null };
    let Some(id) = recording.and_then(|r| r.cloud_id).filter(|id| *id != 0) else {
        return json!({"status":"unavailable"});
    };
    let page = match read(page.cursor) {
        Ok(page) => page,
        Err(error) => return json!({"status":error_code(error)}),
    };
    let mut matches = page
        .items
        .into_iter()
        .filter(|song| song.cloud_id == Some(id));
    match (matches.next(), matches.next()) {
        (Some(song), None) => {
            resolved.include(TagSource::CloudSong, &song.tags());
            json!({"status":"present","item":song})
        }
        (None, _) if page.next.is_some() => json!({"status":"more","next":page.next}),
        (None, _) => json!({"status":"notFound"}),
        _ => json!({"status":"ambiguous"}),
    }
}

fn attachment_status(
    resolved: &mut ResolvedTags<'_>,
    requested: bool,
    recording: Option<&Recording>,
    read: impl FnOnce(u64) -> CoreResult<Option<String>>,
) -> &'static str {
    if !requested {
        return "notRequested";
    }
    if resolved.tags.lyrics.is_some() {
        return "notNeeded";
    }
    let Some(id) = recording.and_then(|r| r.cloud_id).filter(|id| *id != 0) else {
        return "unavailable";
    };
    match read(id) {
        Ok(Some(text)) if !text.trim().is_empty() => {
            resolved.include(
                TagSource::CloudAttachment,
                &UploadMetadata {
                    lyrics: Some(text),
                    ..Default::default()
                },
            );
            "present"
        }
        Ok(_) => "absent",
        Err(error) => error_code(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cortland_core::CoreError;

    #[test]
    fn media_blocks_and_cloud_attachments_require_separate_opt_ins() {
        let parse = |params| serde_json::from_value::<Details>(params);
        let defaults = parse(json!({"id":"i.test"})).unwrap();
        assert!(!defaults.include_stream_tags && !defaults.include_cloud_lyrics);
        let tags = parse(json!({"id":"i.test","includeStreamTags":true})).unwrap();
        assert!(tags.include_stream_tags && !tags.include_cloud_lyrics);
        let attachment = parse(json!({"id":"i.test","includeCloudLyrics":true})).unwrap();
        assert!(!attachment.include_stream_tags && attachment.include_cloud_lyrics);
        assert!(parse(json!({"id":"i.test","includeStreamTags":"true"})).is_err());
        assert!(parse(json!({"id":"i.test","url":"https://example.org"})).is_err());
    }

    fn recording() -> Recording {
        serde_json::from_value(json!({"cloud-id":u64::MAX, "itemId":-1})).unwrap()
    }

    #[test]
    fn only_an_exact_cloud_match_fills_missing_fields() {
        let recording = recording();
        let library = UploadMetadata {
            genre: Some("Library genre".into()),
            ..Default::default()
        };
        let mut resolved = ResolvedTags::resolve(None, Some(&library), Some(&recording));
        let first = || Some(SongPage { cursor: None });
        let other = || CloudSong {
            item_id: u32::MAX,
            cloud_id: Some(u64::from(u32::MAX)),
            comment: Some("unrelated".into()),
            ..Default::default()
        };
        let song = || CloudSong {
            item_id: 17,
            cloud_id: Some(u64::MAX),
            comment: Some("Notes".into()),
            genre: Some("Store genre".into()),
            rating: Some(0),
            play_count: Some(42),
            ..Default::default()
        };
        let page = |items| {
            Ok(CloudPage {
                items,
                next: None,
                total: None,
            })
        };
        for (items, status) in [
            (vec![other()], "notFound"),
            (vec![song(), song()], "ambiguous"),
        ] {
            let result = cloud_song(&mut resolved, Some(&recording), first(), |_| page(items));
            assert_eq!(result, json!({"status":status}));
            assert!(resolved.tags.comment.is_none());
        }
        let result = cloud_song(&mut resolved, Some(&recording), first(), |_| {
            page(vec![other(), song()])
        });
        assert_eq!(result["status"], "present");
        assert_eq!(result["item"]["playCount"], 42);
        assert!(!result.to_string().contains("unrelated"));
        assert_eq!(resolved.tags.genre.as_deref(), Some("Library genre"));
        assert_eq!(resolved.sources["genre"], TagSource::Library);
        assert_eq!(resolved.tags.comment.as_deref(), Some("Notes"));
        assert_eq!(resolved.sources["comment"], TagSource::CloudSong);
        assert_eq!(resolved.tags.rating.as_deref(), Some("0"));
        assert!(resolved.tags.lyrics.is_none());
    }

    #[test]
    fn store_pages_are_explicit_and_errors_do_not_imply_absence() {
        let recording = recording();
        let mut resolved = ResolvedTags::default();
        let first = || Some(SongPage { cursor: None });
        let never = |_| panic!("unexpected Store read");
        assert!(cloud_song(&mut resolved, Some(&recording), None, never).is_null());
        assert_eq!(
            cloud_song(&mut resolved, None, first(), never)["status"],
            "unavailable"
        );
        let next = json!({"source":"songs","offset":100,"revision":33});
        let result = cloud_song(&mut resolved, Some(&recording), first(), |cursor| {
            assert!(cursor.is_none());
            Ok(CloudPage {
                items: vec![],
                next: Some(serde_json::from_value(next.clone()).unwrap()),
                total: None,
            })
        });
        assert_eq!(result, json!({"status":"more","next":next}));
        for (error, code) in [
            (CoreError::LibraryChanged, "libraryChanged"),
            (CoreError::AuthRequired("private".into()), "authRequired"),
        ] {
            let page = serde_json::from_value(json!({"cursor":result["next"]})).unwrap();
            let failure = cloud_song(&mut resolved, Some(&recording), Some(page), |cursor| {
                assert_eq!(json!(cursor), next);
                Err(error)
            });
            assert_eq!(failure, json!({"status":code}));
        }
        assert!(resolved.sources.is_empty());
    }

    #[test]
    fn attachment_requires_opt_in_cloud_identity_and_missing_text() {
        let recording = recording();
        let mut resolved = ResolvedTags::default();
        let never = |_| panic!("unexpected attachment request");
        assert_eq!(
            attachment_status(&mut resolved, false, Some(&recording), never),
            "notRequested"
        );
        assert_eq!(
            attachment_status(&mut resolved, true, None, never),
            "unavailable"
        );
        let result = attachment_status(&mut resolved, true, Some(&recording), |id| {
            assert_eq!(id, u64::MAX);
            Ok(Some("[00:00.12]First".into()))
        });
        assert_eq!(result, "present");
        assert_eq!(resolved.tags.lyrics.as_deref(), Some("[00:00.12]First"));
        assert_eq!(resolved.sources["lyrics"], TagSource::CloudAttachment);
        assert_eq!(
            attachment_status(&mut resolved, true, Some(&recording), never),
            "notNeeded"
        );
    }

    #[test]
    fn permission_and_transient_failures_do_not_claim_absence() {
        let recording = recording();
        for (result, status) in [
            (
                Err(CoreError::AuthRequired("private".into())),
                "authRequired",
            ),
            (Err(CoreError::Network("private".into())), "network"),
            (Ok(None), "absent"),
            (Ok(Some("  ".into())), "absent"),
        ] {
            let mut resolved = ResolvedTags::default();
            assert_eq!(
                attachment_status(&mut resolved, true, Some(&recording), |_| result),
                status
            );
            assert!(resolved.tags.lyrics.is_none());
            assert!(resolved.sources.is_empty());
        }
    }
}
