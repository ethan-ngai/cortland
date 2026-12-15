//! Optional word timing for the playing track. Apple remains authoritative.
use cortland_core::{LyricLine, LyricSpan, Track};
use serde::Deserialize;
use std::{
    collections::VecDeque,
    sync::Mutex,
    time::{Duration, Instant},
};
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
    has_word_sync: bool,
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

pub(super) fn supplement(
    agent: &ureq::Agent,
    track: &Track,
    apple: &[LyricLine],
) -> Option<Vec<LyricLine>> {
    if apple.iter().any(|line| !line.spans.is_empty())
        || track.duration.is_zero()
        || [&track.title, &track.artist, &track.album]
            .iter()
            .any(|s| s.trim().is_empty())
    {
        return None;
    }
    match lookup(agent, track).and_then(|record| record.upgrade(track, apple)) {
        Ok(lines) => Some(lines),
        Err(reason) => {
            eprintln!("LRCLIB: {reason}, keeping Apple Music lyrics");
            None
        }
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

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

impl Record {
    fn upgrade(&self, track: &Track, apple: &[LyricLine]) -> Result<Vec<LyricLine>, String> {
        if !self.has_word_sync {
            return Err("no word timing".into());
        }
        if self.track_name.to_lowercase() != track.title.to_lowercase()
            || self.artist_name.to_lowercase() != track.artist.to_lowercase()
            || self.album_name.to_lowercase() != track.album.to_lowercase()
            || (self.duration - track.duration.as_secs_f64()).abs() > 2.0
        {
            return Err("recording mismatch".into());
        }
        let file: LyricsFile =
            serde_saphyr::from_str(&self.lyricsfile).map_err(|_| "invalid Lyricsfile")?;
        let mut result = apple.to_vec();
        let mut cursor = 0;
        let keys: Vec<_> = apple.iter().map(|line| normalized(&line.text)).collect();
        let mut source = file.lines.as_slice();
        let mut rejected = 0;
        while let Some((line, rest)) = source.split_first() {
            let available = source;
            source = rest;
            let start = Duration::from_millis(line.start_ms);
            if apple.is_empty() {
                let mut target = LyricLine {
                    text: line.text.clone(),
                    start,
                    end: None,
                    untimed: false,
                    spans: vec![],
                    vocalist: Default::default(),
                    background: vec![],
                    romanization: None,
                    translation: None,
                };
                if line.words.is_empty()
                    && line.start_ms < line.end_ms
                    && Duration::from_millis(line.end_ms) <= track.duration
                {
                    target.end = Some(Duration::from_millis(line.end_ms));
                } else {
                    apply_timing(std::slice::from_ref(line), &mut target, track.duration)
                        .ok_or("invalid LRCLIB timing")?;
                }
                result.push(target);
                continue;
            }

            // A repeated phrase can occur twice inside the tolerance window.
            // Match the closest occurrence, without consuming any failed match.
            if cursor == apple.len() {
                break;
            }
            let Some((offset, count)) = match_phrases(available, &apple[cursor..], &keys[cursor..])
            else {
                continue;
            };
            let index = cursor + offset;
            let phrases = &available[..count];
            if (index > 0 && result[index - 1].start > start)
                || result
                    .get(index + 1)
                    .is_some_and(|next| !next.untimed && next.start < start)
                || apply_timing(phrases, &mut result[index], track.duration).is_none()
            {
                rejected += 1;
                continue;
            }
            cursor = index + 1;
            source = &available[count..];
        }
        if rejected > 0 {
            eprintln!("LRCLIB: kept Apple timing for {rejected} invalid matches");
        }
        if result.is_empty()
            || result.iter().any(|l| l.untimed)
            || result.windows(2).any(|pair| pair[0].start > pair[1].start)
            || result.iter().filter(|l| !l.spans.is_empty()).count() * 2 <= result.len()
        {
            return Err("insufficient matching lines".into());
        }
        Ok(result)
    }
}

fn match_phrases(
    available: &[Line],
    apple: &[LyricLine],
    keys: &[String],
) -> Option<(usize, usize)> {
    let line = &available[0];
    let start = Duration::from_millis(line.start_ms);
    let key = normalized(&line.text);
    if key.is_empty() || line.words.is_empty() {
        return None;
    }
    let tolerance = Duration::from_secs(2);
    let mut best = None;
    let lower = start.saturating_sub(tolerance);
    let from = apple.partition_point(|line| !line.untimed && line.start < lower);
    for index in from..apple.len() {
        let other = &apple[index];
        let distance = if other.untimed {
            Duration::ZERO
        } else {
            if other.start > start + tolerance {
                break;
            }
            other.start.abs_diff(start)
        };

        let Some(mut suffix) = keys[index].strip_prefix(&key) else {
            continue;
        };
        // Match grouped phrases only when the first is a proper prefix.
        // No concatenation or lookahead for ordinary single-line matches.
        let mut count = 1;
        while !suffix.is_empty() && count < available.len() {
            let next = &available[count];
            if available[count - 1].end_ms > next.start_ms || next.words.is_empty() {
                break;
            }
            let part = normalized(&next.text);
            let Some(rest) = suffix.strip_prefix(&part) else {
                break;
            };
            if part.is_empty() {
                break;
            }
            suffix = rest;
            count += 1;
        }
        if suffix.is_empty() {
            let candidate = (distance, index, count);
            if best.is_none_or(|old| candidate < old) {
                best = Some(candidate);
            }
            if distance.is_zero() {
                break;
            }
        }
    }

    best.map(|(_, index, count)| (index, count))
}

/// Validate each phrase against its own time bounds before changing the Apple line.
fn apply_timing(phrases: &[Line], target: &mut LyricLine, duration: Duration) -> Option<()> {
    let first = phrases.first()?;
    let last = phrases.last()?;
    let mut chars = target
        .text
        .char_indices()
        .filter(|(_, c)| c.is_alphanumeric())
        .peekable();
    let mut spans = Vec::with_capacity(phrases.iter().map(|line| line.words.len()).sum());
    for line in phrases {
        if line.start_ms >= line.end_ms
            || Duration::from_millis(line.end_ms) > duration
            || line.words.is_empty()
        {
            return None;
        }
        for (i, word) in line.words.iter().enumerate() {
            let next = line.words.get(i + 1).map_or(line.end_ms, |w| w.start_ms);
            let end = word.end_ms.unwrap_or(next);
            if word.start_ms < line.start_ms
                || word.start_ms >= end
                || end > next
                || end > line.end_ms
            {
                return None;
            }
            let start = chars.peek()?.0;
            let mut stop = start;
            for expected in word.text.chars().filter(|c| c.is_alphanumeric()) {
                let (offset, actual) = chars.next()?;
                if !actual.to_lowercase().eq(expected.to_lowercase()) {
                    return None;
                }
                stop = offset + actual.len_utf8();
            }
            if stop == start {
                return None;
            }
            spans.push(LyricSpan {
                range: start..stop,
                start: Duration::from_millis(word.start_ms),
                end: Duration::from_millis(end),
            });
        }
    }
    if chars.next().is_some() {
        return None;
    }
    let mut end = Duration::from_millis(last.end_ms);
    // An inferred tail may extend through the entire instrumental. If the
    // word starts after Apple's vocal cutoff the match is inconsistent.
    if last.words.last()?.end_ms.is_none()
        && let Some(cutoff) = target.end
        && !target.untimed
    {
        let tail = spans.last_mut()?;
        if tail.start >= cutoff {
            return None;
        }
        end = end.min(cutoff);
        tail.end = end;
    }
    target.start = Duration::from_millis(first.start_ms);
    target.end = Some(end);
    target.spans = spans;
    target.untimed = false;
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
    fn apple_vocal_end_bounds_inferred_words_before_instrumentals() {
        let track = track();
        let mut record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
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
    fn groups_three_phrases_and_preserves_line_only_interludes() {
        let track = track();
        let record = Record {
            track_name: track.title.clone(),
            artist_name: track.artist.clone(),
            album_name: track.album.clone(),
            duration: 242.,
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
        assert_eq!(lines.len(), 24);
        assert_eq!(
            lines.iter().map(|line| line.spans.len()).sum::<usize>(),
            146
        );
    }
}
