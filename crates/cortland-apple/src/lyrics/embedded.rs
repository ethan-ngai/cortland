use super::{Duration, LyricLine, LyricSpan};

/// Parse a personal lyrics field without consulting a network service.
/// A zero duration means that playback bounds have not been established.
pub fn parse(text: &str, duration: Duration) -> Vec<LyricLine> {
    let text = text.trim_start_matches('\u{feff}').trim();
    if text.starts_with('<')
        && let Ok(doc) = roxmltree::Document::parse(text)
        && doc.root_element().tag_name().name() == "tt"
        && matches!(
            doc.root_element().tag_name().namespace(),
            None | Some("http://www.w3.org/ns/ttml" | "http://www.w3.org/2006/10/ttaf1")
        )
        && let Some(lines) = ttml(&doc, duration)
    {
        return lines;
    }
    if let Some(lines) = crate::lrclib::embedded_lyricsfile(text, duration) {
        return lines;
    }
    let rows: Vec<_> = text
        .split(['\r', '\n'])
        .map(str::trim)
        .filter(|r| !r.is_empty())
        .collect();
    lrc(&rows, duration).unwrap_or_else(|| rows.iter().map(|row| line(row, None)).collect())
}

// Apple TTML uses absolute media times, including m:ss and bare seconds.
// Never guess positions for frame/tick clocks or a sequential container.
fn ttml(doc: &roxmltree::Document<'_>, duration: Duration) -> Option<Vec<LyricLine>> {
    let body = doc
        .root_element()
        .children()
        .find(|node| node.has_tag_name("body"))?;
    let valid = !duration.is_zero()
        && super::attr_local(doc.root_element(), "timeBase").is_none_or(|base| base == "media")
        && body
            .descendants()
            .filter(|node| node.is_element())
            .all(|node| {
                node.attribute("timeContainer")
                    .is_none_or(|mode| mode == "par")
                    && valid_interval(node, duration).is_some()
            });
    let mut lines = super::document_lines(doc, None);
    // A paragraph can inherit its start from the first word, so check
    // computed ends as well as the individual XML attributes.
    let bounded = lines.iter().all(|row| {
        let end = row.end.unwrap_or(duration);
        !row.untimed
            && end <= duration
            && row
                .spans
                .iter()
                .all(|span| span.start >= row.start && span.end <= end)
    });
    if valid && bounded {
        lines.sort_by_key(|row| row.start);
    } else {
        // Keep words and document order, including untimed paragraphs.
        for row in &mut lines {
            row.untimed = true;
            row.spatial_offset_ms = None;
            row.start = Duration::ZERO;
            row.end = None;
            row.spans.clear();
            for part in row
                .romanization
                .iter_mut()
                .chain(row.background.iter_mut().flat_map(|voice| {
                    std::iter::once(&mut voice.vocal).chain(voice.romanization.iter_mut())
                }))
            {
                part.start = None;
                part.end = None;
                part.spans.clear();
            }
        }
    }
    (!lines.is_empty()).then_some(lines)
}

fn valid_interval(node: roxmltree::Node<'_, '_>, duration: Duration) -> Option<()> {
    let read = |field| match node.attribute(field) {
        None => Some(None),
        raw => super::time(raw).map(Some),
    };
    let start = read("begin")?.unwrap_or_default();
    let end = read("end")?;
    let length = read("dur")?;
    (start < duration
        && end.is_none_or(|t| t > start && t <= duration)
        && length.is_none_or(|d| !d.is_zero() && d <= duration - start))
    .then_some(())
}

fn line(text: &str, start: Option<Duration>) -> LyricLine {
    LyricLine {
        untimed: start.is_none(),
        spatial_offset_ms: None,
        start: start.unwrap_or_default(),
        end: None,
        text: text.into(),
        spans: vec![],
        vocalist: Default::default(),
        background: vec![],
        romanization: None,
        translation: None,
    }
}

// Accept centiseconds and the widely used millisecond extension. A clock
// reference in prose, e.g. [12:30], is insufficient evidence for timed lyrics.
fn timestamp(tag: &str, offset: i32) -> Option<Duration> {
    let (minutes, rest) = tag.split_once(':')?;
    let (seconds, fraction) = rest.split_once('.')?;
    if !(2..=4).contains(&minutes.len())
        || seconds.len() != 2
        || !matches!(fraction.len(), 2 | 3)
        || ![minutes, seconds, fraction]
            .iter()
            .all(|s| s.bytes().all(|b| b.is_ascii_digit()))
    {
        return None;
    }
    let seconds = seconds.parse::<u64>().ok()?;
    if seconds >= 60 {
        return None;
    }
    let ms = (minutes.parse::<u64>().ok()? * 60 + seconds) * 1000
        + fraction.parse::<u64>().ok()? * if fraction.len() == 2 { 10 } else { 1 };
    Some(Duration::from_millis(
        ms.saturating_add_signed(-i64::from(offset)),
    ))
}

fn lrc(rows: &[&str], duration: Duration) -> Option<Vec<LyricLine>> {
    let mut offset = None;
    for row in rows {
        if let Some(value) = row.strip_prefix("[offset:") {
            let value = value.strip_suffix(']')?.trim().parse::<i32>().ok()?;
            if offset
                .replace(value)
                .is_some_and(|previous| previous != value)
            {
                return None;
            }
        }
    }
    let offset = offset.unwrap_or_default();
    let mut lines = Vec::new();
    for &row in rows {
        if let Some((key, _)) = row
            .strip_prefix('[')
            .and_then(|r| r.strip_suffix(']'))
            .and_then(|r| r.split_once(':'))
            && matches!(
                key,
                "ar" | "ti" | "al" | "au" | "by" | "length" | "offset" | "re" | "ve" | "la"
            )
        {
            continue;
        }
        let mut text = row;
        let mut starts = Vec::new();
        while let Some((tag, rest)) = text.strip_prefix('[').and_then(|s| s.split_once(']')) {
            let Some(start) = timestamp(tag, offset) else {
                break;
            };
            if starts.len() == 128 {
                return None;
            }
            starts.push(start);
            text = rest.trim_start();
        }
        if starts.is_empty() {
            return None;
        }
        for start in starts {
            if start >= duration && !text.is_empty() {
                return None;
            }
            lines.push(line(text, Some(start.min(duration))));
        }
    }
    lines.sort_by_key(|l| l.start);
    let mut end = duration;
    let mut next = duration;
    for line in lines.iter_mut().rev() {
        if line.start < next {
            end = next;
        }
        next = line.start;
        line.end = (end > line.start).then_some(end);
        if line.text.contains('<')
            && let Some((text, spans)) = enhanced(&line.text, line.start, end, offset)
        {
            line.text = text;
            line.spans = spans;
        }
    }
    // Empty timed rows mark instrumental breaks and bound the preceding line.
    lines.retain(|l| !l.text.is_empty());
    (!lines.is_empty()).then_some(lines)
}

fn enhanced(
    raw: &str,
    start: Duration,
    end: Duration,
    offset: i32,
) -> Option<(String, Vec<LyricSpan>)> {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut cursor = start;
    let mut rest = raw;
    loop {
        let (part, until, tail) = if let Some((part, tag)) = rest.split_once('<') {
            let (stamp, tail) = tag.split_once('>')?;
            (part, timestamp(stamp, offset)?, Some(tail))
        } else {
            (rest, end, None)
        };
        if until < cursor || until > end {
            return None;
        }
        if !part.trim().is_empty() {
            if until == cursor {
                return None;
            }
            let first = text.len() + part.len() - part.trim_start().len();
            let last = text.len() + part.trim_end().len();
            spans.push(LyricSpan {
                range: first..last,
                start: cursor,
                end: until,
            });
        }
        text.push_str(part);
        let Some(tail) = tail else { break };
        rest = tail;
        cursor = until;
    }
    (!spans.is_empty()).then_some((text, spans))
}

#[cfg(test)]
mod tests {
    use super::*;
    const LENGTH: Duration = Duration::from_secs(60);
    #[test]
    fn repeated_lrc_tags_offsets_and_instrumental_breaks() {
        let rows = parse(
            "[ar:Example]\r[offset:+100]\r[00:01.23][00:12.345]One\r[00:14.00]",
            LENGTH,
        );
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].start, Duration::from_millis(1130));
        assert_eq!(rows[1].start, Duration::from_millis(12245));
        assert_eq!(rows[1].end, Some(Duration::from_millis(13900)));
    }
    #[test]
    fn parses_enhanced_lrc_without_splitting_utf8() {
        let rows = parse("[00:01.00]<00:01.00>霧 <00:01.50>雨<00:02.00>", LENGTH);
        let row = &rows[0];
        assert_eq!(row.text, "霧 雨");
        assert_eq!(&row.text[row.spans[1].range.clone()], "雨");
        assert_eq!(row.spans[1].end, Duration::from_secs(2));
    }
    #[test]
    fn keeps_ambiguous_or_mixed_text_intact() {
        for text in [
            "[00:12] At noon",
            "[01:65.09] No",
            "[00:01.00] One\nTwo",
            "[Chorus]\nWords",
            "<body><p begin=\"2s\">Example</p></body>",
        ] {
            let rows = parse(text, LENGTH);
            assert!(rows.iter().all(|r| r.untimed));
            assert_eq!(rows[0].text, text.lines().next().unwrap());
        }
    }
    #[test]
    fn malformed_offsets_and_nonplayable_line_starts_are_not_seek_targets() {
        for text in [
            "[offset:bad]\n[00:01.20]First",
            "[offset:1]\n[offset:2]\n[00:01.20]First",
            "[offset:2147483648]\n[00:01.20]First",
            "[01:00.00]Past end",
        ] {
            let rows = parse(text, LENGTH);
            assert!(rows.iter().all(|row| row.untimed && row.spans.is_empty()));
            assert_eq!(rows[0].text, text.lines().next().unwrap());
        }
    }

    #[test]
    fn invalid_ttml_never_sorts_or_drops_words_based_on_untrusted_times() {
        for attrs in [
            r#"begin="5s" end="4s""#,
            r#"begin="5s" dur="59s""#,
            r#"begin="1e0s""#,
            r#"begin="00:60.0""#,
            r#"begin="2ss""#,
            r#"begin="60s""#,
        ] {
            let input =
                format!(r#"<tt><body><p {attrs}>First</p><p begin="1s">Second</p></body></tt>"#);
            let rows = parse(&input, LENGTH);
            assert!(rows.iter().all(|row| row.untimed && row.end.is_none()));
            assert_eq!(
                rows.iter().map(|row| row.text.as_str()).collect::<Vec<_>>(),
                ["First", "Second"]
            );
        }
    }

    #[test]
    fn ttml_checks_derived_times_and_preserves_mixed_text() {
        for body in [
            r#"<p begin="1s">One</p><p>Two</p>"#,
            r#"<p begin="2s"><span begin="1s" end="3s">One</span></p>"#,
            r#"<p dur="2s"><span begin="59s" end="60s">One</span></p>"#,
        ] {
            let rows = parse(&format!("<tt><body>{body}</body></tt>"), LENGTH);
            assert_eq!(rows[0].text, "One");
            assert_eq!(rows.len(), body.matches("<p").count());
            assert!(rows.iter().all(|row| row.untimed && row.spans.is_empty()));
        }
        let rows = parse(
            r#"<tt><body><p begin="00:00:01" end="2000ms">One</p><p begin="2s" end="1m">Two</p></body></tt>"#,
            LENGTH,
        );
        assert_eq!(rows[0].start, Duration::from_secs(1));
        assert_eq!(rows[0].end, Some(Duration::from_secs(2)));
        assert_eq!(rows[1].end, Some(LENGTH));
    }

    #[test]
    fn reads_ttml_and_lyricsfile() {
        let xml = r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><p begin="1s" end="3s">One</p></body></tt>"#;
        let yaml = "version: 1\nlines:\n- text: One\n  start_ms: 1000\n  end_ms: 3000\n  words: [{text: One, start_ms: 1000}]\n- {text: Two, start_ms: 3500, end_ms: 4000}";
        for text in [xml, yaml] {
            let rows = parse(text, LENGTH);
            assert_eq!(rows[0].text, "One");
            assert_eq!(rows[0].start, Duration::from_secs(1));
            assert_eq!(rows[0].end, Some(Duration::from_secs(3)));
        }
        assert_eq!(parse(yaml, LENGTH)[0].spans.len(), 1);
    }
}
