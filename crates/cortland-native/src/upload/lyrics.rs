//! Normalize a synchronized ID3 lyrics frame to enhanced LRC so local and
//! streamed uploads share the same parser, seek bounds and word highlighting.
use id3::frame::{SynchronisedLyrics, SynchronisedLyricsType, TimestampFormat};
use std::{fmt::Write, time::Duration};

const MAX_BYTES: usize = 256 * 1024;

pub(super) fn read(tag: &id3::Tag, duration: Option<Duration>) -> Option<String> {
    let original = tag
        .lyrics()
        .map(|entry| entry.text.trim_end_matches('\0'))
        .find(|text| text.len() <= MAX_BYTES && !text.trim().is_empty());
    let mut fallback = None;
    for frame in tag
        .synchronised_lyrics()
        .filter(|f| f.content_type == SynchronisedLyricsType::Lyrics)
    {
        // SYLT segments are syllables. Spaces and line breaks belong to the
        // text itself, usually at the beginning of the following syllable.
        if frame.content.iter().map(|(_, s)| s.len()).sum::<usize>() > MAX_BYTES {
            continue;
        }
        let text: String = frame.content.iter().map(|(_, s)| s.as_str()).collect();
        if text.trim().is_empty()
            || original.is_some_and(|s| !s.split_whitespace().eq(text.split_whitespace()))
        {
            continue;
        }
        if let Some(timed) = duration.and_then(|length| enhanced(frame, length)) {
            return Some(timed);
        }
        fallback.get_or_insert(text);
    }
    original.map(str::to_owned).or(fallback)
}

fn enhanced(frame: &SynchronisedLyrics, duration: Duration) -> Option<String> {
    if frame.timestamp_format != TimestampFormat::Ms {
        return None;
    }
    let mut output = String::new();
    let mut last = None;
    let mut newline = true;
    for (ms, segment) in &frame.content {
        let ms = *ms;
        let start = segment.trim_start_matches(['\r', '\n']);
        let text = start.trim_end_matches(['\r', '\n']);
        newline |= start.len() != segment.len();
        let time = Duration::from_millis(ms.into());
        if last.is_some_and(|previous| ms < previous)
            || ms / 60_000 > 9999
            || time > duration
            || (time == duration && !text.trim().is_empty())
            || text.contains(['\r', '\n', '<'])
        {
            return None;
        }
        if newline && !output.is_empty() {
            output.push('\n');
        }
        if newline || last != Some(ms) {
            let stamp = format!("{:02}:{:02}.{:03}", ms / 60_000, ms / 1000 % 60, ms % 1000);
            if newline {
                write!(output, "[{stamp}]").ok()?;
            }
            // Protect a literal leading bracket from LRC's repeated timestamps.
            if !newline || text.trim_start().starts_with('[') {
                write!(output, "<{stamp}>").ok()?;
            }
        }
        output.push_str(text);
        if output.len() > MAX_BYTES {
            return None;
        }
        newline = text.len() != start.len() || text.is_empty();
        last = Some(ms);
    }
    (!output.is_empty()).then_some(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use id3::{Tag, TagLike, frame::Lyrics};

    const LENGTH: Option<Duration> = Some(Duration::from_secs(2));

    fn frame() -> SynchronisedLyrics {
        SynchronisedLyrics {
            lang: "eng".into(),
            timestamp_format: TimestampFormat::Ms,
            content_type: SynchronisedLyricsType::Lyrics,
            description: String::new(),
            content: vec![
                (50, "霧".into()),
                (100, " 雨".into()),
                (1000, "\nSun".into()),
            ],
        }
    }

    fn extract(
        frame: SynchronisedLyrics,
        plain: Option<&str>,
        length: Option<Duration>,
    ) -> Option<String> {
        let mut tag = Tag::new();
        tag.add_frame(frame);
        if let Some(text) = plain {
            tag.add_frame(Lyrics {
                lang: "eng".into(),
                description: String::new(),
                text: text.into(),
            });
        }
        read(&tag, length)
    }

    #[test]
    fn synchronized_text_only_enriches_the_same_lyrics() {
        assert_eq!(
            extract(frame(), Some("霧 雨\r\nSun"), LENGTH).as_deref(),
            Some("[00:00.050]霧<00:00.100> 雨\n[00:01.000]Sun")
        );
        for other in ["Different words", "[00:01.20]Edited"] {
            assert_eq!(
                extract(frame(), Some(other), LENGTH).as_deref(),
                Some(other)
            );
        }
    }

    #[test]
    fn unsupported_or_invalid_clocks_leave_text_untimed() {
        let mut mpeg = frame();
        mpeg.timestamp_format = TimestampFormat::Mpeg;
        let mut backwards = frame();
        backwards.content[1].0 = 49;
        let mut beyond = frame();
        beyond.content[2].0 = 2000;
        for (value, duration) in [
            (mpeg, LENGTH),
            (backwards, LENGTH),
            (beyond, LENGTH),
            (frame(), None),
        ] {
            assert_eq!(
                extract(value, None, duration).as_deref(),
                Some("霧 雨\nSun")
            );
        }
    }

    #[test]
    fn ignore_other_content_and_bound_expanded_tags() {
        let mut other = frame();
        other.content_type = SynchronisedLyricsType::Event;
        assert!(extract(other, None, LENGTH).is_none());
        let mut large = frame();
        large.content = vec![(0, "x".repeat(MAX_BYTES + 1))];
        assert!(extract(large, None, LENGTH).is_none());
        let mut expanded = frame();
        expanded.content = vec![(0, "x".repeat(MAX_BYTES))];
        assert_eq!(extract(expanded, None, LENGTH).unwrap().len(), MAX_BYTES);
    }
}
