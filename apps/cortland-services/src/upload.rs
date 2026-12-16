//! Combined metadata for an exact personal upload. Never open an audio stream,
//! fetch artwork or send the song to a third-party lyrics service here.
use super::{Services, error_code};
use cortland_core::{CoreResult, UploadMetadata};
use cortland_native::cloud::{Recording, ResolvedTags, TagSource};
use serde_json::{Value, json};

impl Services {
    pub(super) fn upload_details(&self, id: &str, include_cloud_lyrics: bool) -> CoreResult<Value> {
        let library = self.catalog.library_upload(id)?;
        let local = self
            .music
            .as_deref()
            .and_then(|path| cortland_native::upload_metadata(path, &library.track));
        let (recording, playback_error) = match self.cloud.recording(id) {
            Ok(recording) => (Some(recording), None),
            Err(error) => (None, Some(error_code(error))),
        };
        let mut resolved =
            ResolvedTags::resolve(local.as_ref(), Some(&library.tags()), recording.as_ref());
        let attachment = attachment_status(
            &mut resolved,
            include_cloud_lyrics,
            recording.as_ref(),
            |cloud_id| self.cloud.attachment_lyrics(cloud_id),
        );
        let lyrics = resolved
            .tags
            .lyrics
            .as_deref()
            .map(|text| cortland_apple::parse_upload_lyrics(text, library.track.duration));
        Ok(json!({
            "parsedLyrics": lyrics,
            "library": library,
            "localMatched": local.is_some(),
            "playback": recording,
            "playbackError": playback_error,
            "streamProbed": resolved.stream.is_some(),
            "attachmentStatus": attachment,
            "resolved": resolved,
        }))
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

    fn recording() -> Recording {
        serde_json::from_value(json!({"cloud-id":u64::MAX, "itemId":-1})).unwrap()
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
