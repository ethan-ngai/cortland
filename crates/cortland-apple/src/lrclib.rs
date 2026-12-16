//! Optional word timing for the playing track. Apple remains authoritative.
use cortland_core::{LyricLine, LyricSpan, Track};
use icu_normalizer::ComposingNormalizer;
use serde::Deserialize;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
use unicode_segmentation::UnicodeSegmentation;
use ureq::http::header::RETRY_AFTER;

const WINDOW: Duration = Duration::from_secs(60);
static LIMIT: Mutex<Limit> = Mutex::new(Limit {
    requests: VecDeque::new(),
    cooldown: None,
});

#[derive(Default)]
struct Limit {
    requests: VecDeque<Instant>,
    cooldown: Option<(Instant, Duration)>,
}

impl Limit {
    fn admit(&mut self, now: Instant) -> Result<(), &'static str> {
        if let Some((since, wait)) = self.cooldown
            && now.duration_since(since) < wait
        {
            return Err("server cooldown");
        }
        while self
            .requests
            .front()
            .is_some_and(|t| now.duration_since(*t) >= WINDOW)
        {
            self.requests.pop_front();
        }
        if self.requests.len() >= 90 {
            return Err("local rate limit");
        }
        self.requests.push_back(now);
        Ok(())
    }

    fn defer(&mut self, now: Instant, delay: Duration) {
        let remaining = self.cooldown.map_or(Duration::ZERO, |(since, wait)| {
            wait.saturating_sub(now.duration_since(since))
        });
        self.cooldown = Some((now, delay.max(remaining)));
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Record {
    track_name: String,
    artist_name: String,
    album_name: String,
    duration: f64,
    synced_lyrics: Option<String>,
    plain_lyrics: Option<String>,
    #[serde(default)]
    has_word_sync: bool,
    #[serde(default, deserialize_with = "optional_text")]
    lyricsfile: String,
}

#[derive(Deserialize)]
struct LyricsFile {
    lines: Vec<Line>,
}

#[derive(Deserialize)]
struct Line {
    text: String,
    start_ms: u64,
    end_ms: u64,
    #[serde(default)]
    words: Vec<Word>,
}

#[derive(Deserialize)]
struct Word {
    text: String,
    start_ms: u64,
    end_ms: Option<u64>,
}

fn needs_word_timing(lines: &[LyricLine]) -> bool {
    lines.is_empty()
        || lines
            .iter()
            .any(|line| line.spans.is_empty() && line.text.chars().any(char::is_alphanumeric))
}

pub(super) fn supplement(agent: &ureq::Agent, track: &Track, apple: &mut Vec<LyricLine>) {
    if !needs_word_timing(apple)
        || track.duration.is_zero()
        || [&track.title, &track.artist, &track.album]
            .iter()
            .any(|s| s.trim().is_empty())
    {
        return;
    }
    if let Err(reason) = lookup(agent, track).and_then(|record| record.merge(track, apple)) {
        eprintln!("LRCLIB: {reason}, keeping Apple Music lyrics");
    }
}

fn lookup(agent: &ureq::Agent, track: &Track) -> Result<Record, String> {
    LIMIT
        .lock()
        .map_err(|_| "limiter unavailable")?
        .admit(Instant::now())?;
    let mut response = agent
        .get("https://lrclib.net/api/get")
        .header(
            "User-Agent",
            concat!(
                "Cortland/",
                env!("CARGO_PKG_VERSION"),
                " (",
                env!("CARGO_PKG_REPOSITORY"),
                ")"
            ),
        )
        .query("track_name", &track.title)
        .query("artist_name", &track.artist)
        .query("album_name", &track.album)
        .query("duration", track.duration.as_secs().to_string())
        .config()
        .http_status_as_error(false)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(4)))
        .build()
        .call()
        .map_err(|error| match error {
            ureq::Error::Timeout(_) => "request timed out",
            ureq::Error::HostNotFound => "DNS lookup failed",
            _ => "request failed",
        })?;
    let status = response.status().as_u16();
    if matches!(status, 429 | 503) {
        let seconds = response
            .headers()
            .get(RETRY_AFTER)
            .and_then(|v| v.to_str().ok()?.parse().ok())
            .unwrap_or(60);
        LIMIT
            .lock()
            .map_err(|_| "limiter unavailable")?
            .defer(Instant::now(), Duration::from_secs(seconds));
    }
    if status != 200 {
        return Err(format!("HTTP {status}"));
    }
    if response.body().mime_type() != Some("application/json") {
        return Err("unexpected content type".into());
    }
    response
        .body_mut()
        .with_config()
        .limit(1024 * 1024)
        .read_json()
        .map_err(|_| "invalid response".into())
}

pub(super) fn embedded_lyricsfile(text: &str, duration: Duration) -> Option<Vec<LyricLine>> {
    if !text.lines().any(|l| l.starts_with("lines:")) || !text.contains("start_ms:") {
        return None;
    }
    let file: LyricsFile = serde_saphyr::from_str(text).ok()?;
    file.standalone(duration, false)
        .ok()
        .filter(|lines| !lines.is_empty())
}

fn optional_text<'de, D: serde::Deserializer<'de>>(d: D) -> Result<String, D::Error> {
    Ok(Option::<String>::deserialize(d)?.unwrap_or_default())
}

fn normalized(text: &str) -> String {
    if text.is_ascii() {
        let mut key = String::with_capacity(text.len());
        key.extend(
            text.bytes()
                .filter(u8::is_ascii_alphanumeric)
                .map(|b| char::from(b.to_ascii_lowercase())),
        );
        return key;
    }
    ComposingNormalizer::new_nfc()
        .normalize(text)
        .chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn same_text(a: &str, b: &str) -> bool {
    if a.eq_ignore_ascii_case(b) {
        return true;
    }
    let nfc = ComposingNormalizer::new_nfc();
    nfc.normalize(a)
        .chars()
        .flat_map(char::to_lowercase)
        .eq(nfc.normalize(b).chars().flat_map(char::to_lowercase))
}

impl Record {
    #[cfg(test)]
    fn upgrade(&self, track: &Track, apple: &[LyricLine]) -> Result<Vec<LyricLine>, String> {
        let mut result = apple.to_vec();
        self.merge(track, &mut result)?;
        Ok(result)
    }

    fn upload_fallback(&self, duration: Duration) -> Option<Vec<LyricLine>> {
        let parse = |text: &str| crate::lyrics::embedded::parse(text, duration);
        let synced = self.synced_lyrics.as_deref().map(parse).unwrap_or_default();
        if synced.iter().any(|line| !line.untimed) {
            return Some(synced);
        }
        // The embedded parser deliberately preserves malformed markup as
        // untimed text. Prefer a readable copy when the service supplies one.
        self.plain_lyrics
            .as_deref()
            .map(parse)
            .filter(|lines| !lines.is_empty())
            .or_else(|| (!synced.is_empty()).then_some(synced))
    }

    fn merge(&self, track: &Track, apple: &mut Vec<LyricLine>) -> Result<(), String> {
        if !same_text(&self.track_name, &track.title)
            || !same_text(&self.artist_name, &track.artist)
            || !same_text(&self.album_name, &track.album)
            || (self.duration - track.duration.as_secs_f64()).abs() > 2.0
        {
            return Err("recording mismatch".into());
        }
        // A personal upload may lack any original lyrics. A catalog song
        // still requires word timing, as does any upgrade to existing text.
        let missing_upload = track.cloud_upload && apple.is_empty();
        let file = if self.has_word_sync || (missing_upload && !self.lyricsfile.trim().is_empty()) {
            serde_saphyr::from_str::<LyricsFile>(&self.lyricsfile)
                .map_err(|_| "invalid Lyricsfile".to_owned())
        } else {
            Err("no word timing".to_owned())
        };
        if apple.is_empty() {
            // The YAML owns both text and timing. Matching against separately
            // rounded LRC can discard words.
            *apple = match file.and_then(|file| file.standalone(track.duration, !missing_upload)) {
                Ok(lines) => lines,
                Err(error) if missing_upload => {
                    let lines = self
                        .upload_fallback(track.duration)
                        .ok_or_else(|| error.clone())?;
                    if self.has_word_sync || !self.lyricsfile.trim().is_empty() {
                        eprintln!("LRCLIB: {error}, using upload fallback");
                    }
                    lines
                }
                Err(error) => return Err(error),
            };
            return Ok(());
        }
        let file = file?;

        // Stage only timings. Don't copy translations or backing vocals.
        // Leave the original document intact if validation fails.
        let mut updates: Vec<Timing> = Vec::with_capacity(apple.len());
        let keys: Vec<_> = apple.iter().map(|line| normalized(&line.text)).collect();
        let mut source = file.lines.as_slice();
        let mut cursor = 0;
        let mut rejected = 0;
        while let Some((_, rest)) = source.split_first() {
            let available = source;
            source = rest;
            // A repeated phrase can occur twice inside the tolerance window.
            // Match the closest occurrence, without consuming any failed match.
            if cursor == apple.len() {
                break;
            }
            let Some(matched) = match_phrases(available, &apple[cursor..], &keys[cursor..]) else {
                continue;
            };
            let index = cursor + matched.offset;
            let after = index + matched.rows;
            let phrases = &available[..matched.phrases];
            // Consume an already-timed match so a repeated line cannot inherit
            // its timing. Never replace native words, including in split groups.
            if apple[index..after]
                .iter()
                .all(|line| !line.spans.is_empty())
            {
                cursor = after;
                source = &available[matched.phrases..];
                continue;
            }
            let before = updates.len();
            let previous = index.checked_sub(1).map(|i| {
                updates
                    .last()
                    .filter(|t| t.index == i)
                    .map_or(apple[i].start, |t| t.start)
            });
            let valid = collect_timing(phrases, apple, index..after, track.duration, &mut updates)
                .is_some()
                && previous
                    .into_iter()
                    .chain(updates[before..].iter().map(|t| t.start))
                    .chain(apple.get(after).filter(|l| !l.untimed).map(|l| l.start))
                    .is_sorted();
            if !valid {
                updates.truncate(before);
                rejected += 1;
                continue;
            }
            cursor = after;
            source = &available[matched.phrases..];
        }
        if rejected > 0 {
            eprintln!("LRCLIB: kept Apple timing for {rejected} invalid matches");
        }
        // Recording metadata, text and time were validated per line. A sparse
        // source can still fill one gap without changing the rest of the song.
        updates.retain(|update| !update.spans.is_empty());
        if updates.is_empty()
            || (updates.len() != apple.len() && apple.iter().any(|line| line.untimed))
        {
            return Err("insufficient matching lines".into());
        }
        for update in updates {
            update.apply(apple);
        }
        Ok(())
    }
}

struct Timing {
    index: usize,
    start: Duration,
    end: Duration,
    spans: Vec<LyricSpan>,
}

impl Timing {
    fn apply(self, lines: &mut [LyricLine]) {
        let line = &mut lines[self.index];
        line.start = self.start;
        line.end = Some(self.end);
        line.spans = self.spans;
        line.untimed = false;
    }
}

impl LyricsFile {
    fn standalone(self, duration: Duration, require_words: bool) -> Result<Vec<LyricLine>, String> {
        let mut lines = Vec::with_capacity(self.lines.len());
        let mut updates = Vec::with_capacity(self.lines.len());
        for (index, mut source) in self.lines.into_iter().enumerate() {
            let start = Duration::from_millis(source.start_ms);
            let end = Duration::from_millis(source.end_ms);
            if start >= end
                || end > duration
                || lines
                    .last()
                    .is_some_and(|prev: &LyricLine| prev.start > start)
            {
                return Err("invalid LRCLIB timing".into());
            }
            lines.push(LyricLine {
                text: std::mem::take(&mut source.text),
                start,
                end: Some(end),
                untimed: false,
                spatial_offset_ms: None,
                spans: vec![],
                vocalist: Default::default(),
                background: vec![],
                romanization: None,
                translation: None,
            });
            if !source.words.is_empty() {
                collect_timing(&[source], &lines, index..index + 1, duration, &mut updates)
                    .ok_or("invalid LRCLIB timing")?;
            }
        }
        if lines.iter().all(|line| line.text.trim().is_empty()) {
            return Err("empty Lyricsfile".into());
        }
        if require_words && updates.is_empty() {
            return Err("insufficient word timing".into());
        }
        for update in updates {
            update.apply(&mut lines);
        }
        Ok(lines)
    }
}

struct Match {
    offset: usize,
    rows: usize,
    phrases: usize,
}

const TOLERANCE: Duration = Duration::from_secs(2);

fn match_phrases(available: &[Line], apple: &[LyricLine], keys: &[String]) -> Option<Match> {
    let line = &available[0];
    let start = Duration::from_millis(line.start_ms);
    let key = normalized(&line.text);
    if key.is_empty() || line.words.is_empty() {
        return None;
    }
    let mut best = None;
    let lower = start.saturating_sub(TOLERANCE);
    let from = apple.partition_point(|line| !line.untimed && line.start < lower);
    for index in from..apple.len() {
        let other = &apple[index];
        let distance = if other.untimed {
            Duration::ZERO
        } else {
            if other.start > start + TOLERANCE {
                break;
            }
            other.start.abs_diff(start)
        };

        // Preserve Apple row boundaries whichever service grouped the phrases.
        let (rows, phrases) = if key == keys[index] {
            (1, 1)
        } else if let Some(mut suffix) = key.strip_prefix(&keys[index]) {
            if keys[index].is_empty() {
                continue;
            }
            let mut rows = 1;
            for next in &keys[index + 1..] {
                if suffix.is_empty() || next.is_empty() {
                    break;
                }
                let Some(rest) = suffix.strip_prefix(next) else {
                    break;
                };
                suffix = rest;
                rows += 1;
            }
            if !suffix.is_empty() {
                continue;
            }
            (rows, 1)
        } else if let Some(mut suffix) = keys[index].strip_prefix(&key) {
            let mut count = 1;
            while !suffix.is_empty() && count < available.len() {
                let next = &available[count];
                if available[count - 1].end_ms > next.start_ms || next.words.is_empty() {
                    break;
                }
                let part = normalized(&next.text);
                if part.is_empty() {
                    break;
                }
                let Some(rest) = suffix.strip_prefix(&part) else {
                    break;
                };
                suffix = rest;
                count += 1;
            }
            if !suffix.is_empty() {
                continue;
            }
            (1, count)
        } else {
            continue;
        };
        let candidate = (distance, index, rows, phrases);
        if best.is_none_or(|old| candidate < old) {
            best = Some(candidate);
        }
        if distance.is_zero() {
            break;
        }
    }

    best.map(|(_, offset, rows, phrases)| Match {
        offset,
        rows,
        phrases,
    })
}

// Keep the original UTF-8 boundaries even when the providers use different
// Unicode representations of the same letter.
fn letters(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let (ascii, unicode) = if text.is_ascii() {
        (text, "")
    } else {
        ("", text)
    };
    ascii
        .bytes()
        .enumerate()
        .filter(|(_, byte)| byte.is_ascii_alphanumeric())
        .map(|(offset, _)| (offset, &ascii[offset..offset + 1]))
        .chain(
            unicode
                .grapheme_indices(true)
                .filter(|(_, g)| g.chars().any(char::is_alphanumeric)),
        )
}

/// Validate the whole group before changing any Apple row. A word may never
/// straddle two rows, even if their concatenated text is an exact match.
fn collect_timing(
    phrases: &[Line],
    lines: &[LyricLine],
    rows: std::ops::Range<usize>,
    duration: Duration,
    updates: &mut Vec<Timing>,
) -> Option<()> {
    if phrases.iter().any(|line| {
        line.start_ms >= line.end_ms
            || Duration::from_millis(line.end_ms) > duration
            || line.words.is_empty()
    }) {
        return None;
    }
    let mut words = phrases.iter().flat_map(|line| {
        line.words.iter().enumerate().map(move |(i, word)| {
            let next = line
                .words
                .get(i + 1)
                .map_or(line.end_ms, |next| next.start_ms);
            (line, word, next)
        })
    });
    let capacity = phrases.iter().map(|line| line.words.len()).sum::<usize>() / rows.len();
    for (row, index) in rows.enumerate() {
        let target = &lines[index];
        let mut chars = letters(&target.text).peekable();
        let mut spans = Vec::with_capacity(capacity);
        let mut inferred = false;
        while let Some(&(start, _)) = chars.peek() {
            let (line, word, next) = words.next()?;
            let end = word.end_ms.unwrap_or(next);
            if word.start_ms < line.start_ms
                || word.start_ms >= end
                || end > next
                || end > line.end_ms
            {
                return None;
            }
            let mut stop = start;
            for (_, expected) in letters(&word.text) {
                let (offset, actual) = chars.next()?;
                if !same_text(actual, expected) {
                    return None;
                }
                stop = offset + actual.len();
            }
            if stop == start {
                return None;
            }
            inferred = word.end_ms.is_none();
            spans.push(LyricSpan {
                range: start..stop,
                start: Duration::from_millis(word.start_ms),
                end: Duration::from_millis(end),
            });
        }
        let start = if row == 0 {
            Duration::from_millis(phrases.first()?.start_ms)
        } else {
            spans.first()?.start
        };
        if !target.untimed && target.start.abs_diff(start) > TOLERANCE {
            return None;
        }
        if !target.spans.is_empty() {
            // Preserve this row's true start when checking mixed groups for order.
            updates.push(Timing {
                index,
                start: target.start,
                end: target.vocal_end()?,
                spans: Vec::new(),
            });
            continue;
        }
        let tail = spans.last_mut()?;
        // For start-only lyrics, keep inferred tails inside the same voice's
        // line. An overlapping singer must not shorten a sustained note.
        let cutoff = target.end.or_else(|| {
            lines
                .get(index + 1)
                .filter(|next| next.vocalist == target.vocalist && next.start > target.start)
                .map(|next| next.start)
        });
        if inferred
            && !target.untimed
            && let Some(cutoff) = cutoff
        {
            if tail.start >= cutoff {
                return None;
            }
            tail.end = tail.end.min(cutoff);
        }
        updates.push(Timing {
            index,
            start,
            end: tail.end,
            spans,
        });
    }
    if words.next().is_some() {
        return None;
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn track() -> Track {
        cortland_core::sample_library()
            .track("angel-4")
            .unwrap()
            .clone()
    }

    #[test]
    fn uploads_accept_exact_line_or_plain_matches_without_word_data() {
        let mut track = track();
        track.cloud_upload = true;
        let mut record: Record = serde_json::from_value(serde_json::json!({
            "trackName":track.title,"artistName":track.artist,"albumName":track.album,
            "duration":242,"lyricsfile":null,"syncedLyrics":"[00:02.50]Hello","plainLyrics":"Hi"
        }))
        .unwrap();
        let lines = record.upgrade(&track, &[]).unwrap();
        assert_eq!(lines[0].start, Duration::from_millis(2500));
        record.synced_lyrics = None;
        assert!(record.upgrade(&track, &[]).unwrap()[0].untimed);
        record.duration = 290.;
        assert!(record.upgrade(&track, &[]).is_err());
    }

    #[test]
    fn line_only_lyricsfile_is_for_missing_uploads_only() {
        let mut track = track();
        let record: Record = serde_json::from_value(serde_json::json!({
            "trackName":track.title,"artistName":track.artist,"albumName":track.album,
            "duration":242,"lyricsfile":"lines: [{text: Hello, start_ms: 100, end_ms: 500}]",
            "plainLyrics":"Other"
        }))
        .unwrap();
        assert!(record.upgrade(&track, &[]).is_err());
        track.cloud_upload = true;
        let lines = record.upgrade(&track, &[]).unwrap();
        assert_eq!(lines[0].text, "Hello");
        assert_eq!(lines[0].start, Duration::from_millis(100));
        assert_eq!(lines[0].end, Some(Duration::from_millis(500)));
        assert!(lines[0].spans.is_empty());
        assert!(record.upgrade(&track, &lines).is_err());
    }

    #[test]
    fn invalid_upload_timing_prefers_readable_text_without_losing_the_only_copy() {
        let mut track = track();
        track.cloud_upload = true;
        let mut record: Record = serde_json::from_value(serde_json::json!({
            "trackName":track.title,"artistName":track.artist,"albumName":track.album,
            "duration":242,"lyricsfile":"lines: []","plainLyrics":"Hello"
        }))
        .unwrap();
        for raw in [
            "[10:00.00]Hello",
            "[00:02.00]Hello\nuntimed",
            "[00:99.00]Hello",
        ] {
            record.synced_lyrics = Some(raw.into());
            let lines = record.upgrade(&track, &[]).unwrap();
            assert_eq!(lines[0].text, "Hello");
            assert!(lines[0].untimed);
        }
        record.plain_lyrics = None;
        let lines = record.upgrade(&track, &[]).unwrap();
        assert_eq!(lines[0].text, "[00:99.00]Hello");
        assert!(lines[0].untimed);
        record.synced_lyrics = Some("  ".into());
        assert!(record.upgrade(&track, &[]).is_err());
    }

    #[test]
    fn cloud_upload_prefers_word_document_over_mismatched_lrc_and_falls_back_on_error() {
        let mut track = track();
        track.cloud_upload = true;
        let mut record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: Some("[00:01.00]Old text".into()),
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: "lines:\n- {text: New, start_ms: 1010, end_ms: 2010, words: [{text: New, start_ms: 1010}]}".into(),
        };
        let lines = record.upgrade(&track, &[]).unwrap();
        assert_eq!(lines[0].spans.len(), 1);
        assert_eq!(lines[0].start, Duration::from_millis(1010));
        record.lyricsfile.clear();
        let fallback = record.upgrade(&track, &[]).unwrap();
        assert_eq!(fallback[0].text, "Old text");
        assert!(fallback[0].spans.is_empty());
    }

    #[test]
    fn rolling_budget_allows_bursts_and_honors_longest_cooldown() {
        let mut limit = Limit::default();
        let now = Instant::now();
        for _ in 0..90 {
            limit.admit(now).unwrap();
        }
        assert!(
            limit
                .admit(now + WINDOW - Duration::from_millis(1))
                .is_err()
        );
        limit.admit(now + WINDOW).unwrap();
        limit.defer(now + WINDOW, WINDOW);
        limit.defer(now + WINDOW, Duration::from_secs(1));
        assert!(limit.admit(now + WINDOW + Duration::from_secs(2)).is_err());
        limit.admit(now + WINDOW * 2).unwrap();
    }

    #[test]
    fn preserves_apple_text_and_metadata_and_rejects_bad_matches() {
        let track = track();
        let mut record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: None,
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: r#"lines:
- text: Café noir
  start_ms: 100
  end_ms: 1300
  words:
  - { text: 'Café ', start_ms: 100 }
  - { text: noir, start_ms: 500 }
"#
            .into(),
        };
        let mut apple = record.upgrade(&track, &[]).unwrap();
        apple[0].text = "CAFÉ, noir!".into();
        apple[0].translation = Some("Black coffee".into());
        apple[0].spans.clear();
        let lines = record.upgrade(&track, &apple).unwrap();
        let line = &lines[0];
        assert_eq!(line.translation, apple[0].translation);
        assert_eq!(&line.text[line.spans[0].range.clone()], "CAFÉ");
        assert_eq!(line.spans[0].end, Duration::from_millis(500));
        assert_eq!(line.spans[1].end, Duration::from_millis(1300));
        let single = record.lyricsfile.clone();
        record.lyricsfile.push_str("- text: ici\n  start_ms: 1600\n  end_ms: 2000\n  words: [{ text: ici, start_ms: 1600 }]\n");
        apple[0].text.push_str(" Ici.");
        apple[0].end = Some(Duration::from_millis(2000));
        let joined = record.upgrade(&track, &apple).unwrap();
        assert_eq!(joined[0].spans.len(), 3);
        assert_eq!(joined[0].spans[1].end, Duration::from_millis(1300));
        assert_eq!(joined[0].end, Some(Duration::from_millis(2000)));
        // A word from the second phrase cannot start inside the first.
        record.lyricsfile = record.lyricsfile.replace("1600 }", "1500 }");
        assert!(record.upgrade(&track, &apple).is_err());
        record.lyricsfile = single;
        apple[0].text = "CAFÉ, noir!".into();
        record.duration = 230.;
        assert!(record.upgrade(&track, &apple).is_err());
        record.duration = 242.;
        apple[0].text = "Different".into();
        assert!(record.upgrade(&track, &apple).is_err());
        record.lyricsfile = record.lyricsfile.replace("500", "50");
        assert!(record.upgrade(&track, &[]).is_err());
        record.lyricsfile = "[".into();
        assert!(record.upgrade(&track, &[]).is_err());
    }

    #[test]
    fn splits_one_phrase_across_apple_rows_without_splitting_graphemes_or_words() {
        let track = track();
        let mut record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: None,
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: r#"lines:
- text: One café noir
  start_ms: 100
  end_ms: 5000
  words:
  - {text: One, start_ms: 100}
  - {text: café, start_ms: 350}
  - {text: noir, start_ms: 3000}
"#
            .into(),
        };
        let mut apple = record.upgrade(&track, &[]).unwrap();
        apple[0].spans.clear();
        apple[0].text = "One CAFE\u{301}!".into();
        apple[0].end = Some(Duration::from_millis(900));
        let mut second = apple[0].clone();
        second.start = Duration::from_millis(2900);
        second.end = Some(Duration::from_millis(4200));
        second.text = "Noir.".into();
        second.translation = Some("Black".into());
        apple.push(second);
        let merged = record.upgrade(&track, &apple).unwrap();
        assert_eq!(merged[0].spans.len(), 2);
        assert_eq!(
            &merged[0].text[merged[0].spans[1].range.clone()],
            "CAFE\u{301}"
        );
        assert_eq!(merged[0].vocal_end(), apple[0].end);
        assert_eq!(merged[1].start, Duration::from_millis(3000));
        assert_eq!(merged[1].vocal_end(), apple[1].end);
        assert_eq!(merged[1].translation, apple[1].translation);

        // The second row fails after the first was staged. Neither may change.
        let original = apple.clone();
        record.lyricsfile = record.lyricsfile.replace("3000}", "4800}");
        assert!(record.merge(&track, &mut apple).is_err());
        assert_eq!(apple, original);
        record.lyricsfile = record.lyricsfile.replace("4800}", "3000}");
        apple[0].text = "One ca".into();
        apple[1].text = "fé noir".into();
        assert!(record.merge(&track, &mut apple).is_err());
        assert!(apple.iter().all(|line| line.spans.is_empty()));
    }

    #[test]
    fn apple_vocal_end_bounds_inferred_words_before_instrumentals() {
        let track = track();
        let mut record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: None,
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: r#"lines:
- text: Last word
  start_ms: 17390
  end_ms: 48330
  words:
  - { text: Last, start_ms: 17390 }
  - { text: word, start_ms: 22703 }
"#
            .into(),
        };
        let mut apple = record.upgrade(&track, &[]).unwrap();
        apple[0].spans.clear();
        let cutoff = Duration::from_millis(27051);
        apple[0].end = Some(cutoff);
        let result = record.upgrade(&track, &apple).unwrap();
        assert_eq!(result[0].end, Some(cutoff));
        assert_eq!(result[0].spans[1].end, cutoff);
        assert_eq!(result[0].spans[0].end, Duration::from_millis(22703));

        record.lyricsfile = record
            .lyricsfile
            .replace("22703 }", "22703, end_ms: 27100 }");
        let explicit = record.upgrade(&track, &apple).unwrap();
        assert_eq!(explicit[0].spans[1].end, Duration::from_millis(27100));
    }

    #[test]
    fn fills_sparse_gaps_without_replacing_native_words_or_inventing_missing_ones() {
        let track = track();
        let record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: None,
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: r#"lines:
- {text: First, start_ms: 100, end_ms: 500, words: [{text: First, start_ms: 120}]}
- {text: Second line, start_ms: 1000, end_ms: 2000, words: [{text: Second, start_ms: 1000}, {text: line, start_ms: 1600}]}
- {text: Third, start_ms: 2500, end_ms: 3000}
- {text: Fourth, start_ms: 3500, end_ms: 4000}
"#.into(),
        };
        let mut apple = record.upgrade(&track, &[]).unwrap();
        apple[0].spans[0].start = Duration::from_millis(180);
        apple[1].spans.clear();
        assert!(!needs_word_timing(&apple[..1]));
        assert!(needs_word_timing(&apple));
        let result = record.upgrade(&track, &apple).unwrap();
        assert_eq!(result[0], apple[0]);
        assert_eq!(result[1].spans.len(), 2);
        assert_eq!(result[2..], apple[2..]);
        assert!(!needs_word_timing(&result[..2]));
    }

    #[test]
    fn groups_three_phrases_and_preserves_line_only_interludes() {
        let track = track();
        let record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: None,
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: r#"lines:
- { text: One, start_ms: 0, end_ms: 400, words: [{text: One, start_ms: 0}] }
- { text: Two, start_ms: 500, end_ms: 900, words: [{text: Two, start_ms: 500}] }
- { text: Three, start_ms: 1000, end_ms: 1500, words: [{text: Three, start_ms: 1000}] }
- { text: Pause, start_ms: 2000, end_ms: 2500 }
"#
            .into(),
        };
        let source = record.upgrade(&track, &[]).unwrap();
        assert_eq!(source.len(), 4);
        assert!(source[3].spans.is_empty());
        let mut apple = source[0].clone();
        apple.text = "One, two, three!".into();
        apple.spans.clear();
        apple.end = Some(Duration::from_millis(1400));
        let merged = record.upgrade(&track, &[apple]).unwrap();
        assert_eq!(merged[0].spans.len(), 3);
        assert_eq!(merged[0].spans[0].end, Duration::from_millis(400));
        assert_eq!(merged[0].spans[2].end, Duration::from_millis(1400));
    }

    #[test]
    fn invalid_phrases_do_not_erase_neighbors_or_steal_repeated_lines() {
        let track = track();
        let mut record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
            synced_lyrics: None,
            plain_lyrics: None,
            has_word_sync: true,
            lyricsfile: String::from("lines:\n"),
        };
        for (start, text) in [
            (1100, "Again"),
            (2100, "Here"),
            (3100, "Now"),
            (4100, "End"),
        ] {
            record.lyricsfile.push_str(&format!(
                "- text: '{text}'\n  start_ms: {start}\n  end_ms: {}\n  words: [{{ text: '{text}', start_ms: {start} }}]\n",
                start + 900
            ));
        }
        let mut apple = record.upgrade(&track, &[]).unwrap();
        for line in &mut apple {
            line.spans.clear();
        }
        // The first row has no Apple end. Its inferred LRCLIB tail must
        // stop before the following, malformed phrase.
        apple[0].end = None;
        record.lyricsfile = record.lyricsfile.replace("end_ms: 2000", "end_ms: 4500");
        let mut earlier = apple[0].clone();
        earlier.start = Duration::from_millis(100);
        earlier.end = Some(Duration::from_millis(1000));
        apple.insert(0, earlier);
        record.lyricsfile = record
            .lyricsfile
            .replace("start_ms: 2100 }", "start_ms: 3100 }");
        let lines = record.upgrade(&track, &apple).unwrap();
        assert_eq!(lines[0], apple[0]);
        assert_eq!(lines[2], apple[2]);
        assert_eq!(lines[1].vocal_end(), Some(apple[2].start));
        for i in [1, 3, 4] {
            assert_eq!(lines[i].spans[0].start, apple[i].start);
        }
    }

    #[test]
    #[ignore = "live LRCLIB request"]
    fn lizzy_mcalpine_word_timing() {
        let track = track();
        let record = lookup(&ureq::Agent::new_with_defaults(), &track).unwrap();
        let lines = record.upgrade(&track, &[]).unwrap();
        let mut apple = lines.clone();
        for line in &mut apple {
            line.spans.clear();
        }
        assert_eq!(record.upgrade(&track, &apple).unwrap(), lines);
        let mut upload = track;
        upload.cloud_upload = true;
        assert_eq!(record.upgrade(&upload, &[]).unwrap(), lines);
        assert_eq!(lines.len(), 24);
        assert_eq!(
            lines.iter().map(|line| line.spans.len()).sum::<usize>(),
            146
        );
    }
}
