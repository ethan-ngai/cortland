pub(crate) mod embedded;

use crate::catalog::{AppleCatalog, WEB_API_HOST, map_http_error};
use cortland_core::{
    CoreError, CoreResult, LyricBackground, LyricLine, LyricSpan, LyricSubLine, LyricVocalist,
};
use roxmltree::{Document, Node};
use serde::Deserialize;
use std::{
    collections::{HashMap, HashSet},
    io::ErrorKind,
    sync::Mutex,
    thread,
    time::Duration,
};
use ureq::http::{HeaderMap, Response, header::RETRY_AFTER};

#[derive(Default, Deserialize)]
#[serde(default)]
struct LyricsResponse {
    data: Vec<LyricsResource>,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct LyricsResource {
    attributes: LyricsAttributes,
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct LyricsAttributes {
    ttml: Option<String>,
    ttml_localizations: Option<String>,
}

const MAX_CACHED_LYRICS: usize = 256;
const LYRICS_ATTEMPT_TIMEOUT: Duration = Duration::from_secs(4);
const LYRICS_RETRY_DELAYS: [Duration; 2] = [Duration::from_millis(250), Duration::from_millis(500)];

impl AppleCatalog {
    pub(crate) fn synced_lyrics(
        &self,
        track_id: &str,
        publish: &mut (dyn FnMut(&[LyricLine]) + Send),
    ) -> CoreResult<Vec<LyricLine>> {
        self.tokens.check_session()?;
        if let Some(cached) = self.lyrics_cache.lock().unwrap().get(track_id) {
            return Ok(cached.clone());
        }
        let user = self.tokens.media_user_token()?.ok_or_else(|| {
            CoreError::AuthRequired("Apple Music subscriber sign-in required for lyrics".into())
        })?;
        let mut fetch = |track_id: &str| -> CoreResult<Vec<LyricLine>> {
            let mut base = self.catalog_url(&["songs", track_id])?;
            base.set_host(Some(WEB_API_HOST)).unwrap();
            base.query_pairs_mut()
                // Apple omits pronunciations unless a target script is requested.
                .append_pair("extend", "ttmlLocalizations")
                .append_pair("l[lyrics]", &self.lyrics_locale)
                .append_pair("l[script]", "en-Latn");

            let fetch_relationship = |relationship: &str| {
                let mut url = base.clone();
                url.path_segments_mut().unwrap().push(relationship);
                let document = fetch_lyrics_document(
                    self.tokens.as_ref(),
                    |developer| {
                        self.agent
                            .get(url.as_str())
                            .header("Authorization", format!("Bearer {developer}"))
                            .header("Origin", "https://music.apple.com")
                            .header("Referer", "https://music.apple.com/")
                            .header("Media-User-Token", &user)
                            .header("Cookie", format!("media-user-token={user}"))
                            .config()
                            .http_status_as_error(false)
                            .timeout_global(Some(LYRICS_ATTEMPT_TIMEOUT))
                            .build()
                            .call()
                    },
                    thread::sleep,
                )?;
                read_lyrics(document)
            };

            self.tokens.session_read(|| {
                fetch_lyric_variants(fetch_relationship, &mut |lines| {
                    if self.tokens.check_session().is_ok() {
                        publish(lines);
                    }
                })
            })
        };
        // A restored queue can still reference a retired release. Keep the
        // queue identity, but use Apple's current equivalent for both variants.
        let result = lyrics_for_recording(track_id, &mut fetch, |id| {
            let mut url = self.catalog_url(&["songs"])?;
            crate::catalog::request_song_equivalent(&mut url, id);
            let page: crate::wire::Page = self.request(&url, None)?;
            Ok(match page.data.as_slice() {
                [song] if song.kind == "songs" && !song.id.is_empty() => Some(song.id.clone()),
                _ => None,
            })
        });
        if let Ok(lines) = &result {
            self.cache_lyrics(track_id, lines);
        }
        result
    }

    fn cache_lyrics(&self, track_id: &str, lines: &[LyricLine]) {
        let mut cache = self.lyrics_cache.lock().unwrap();
        if cache.len() >= MAX_CACHED_LYRICS && !cache.contains_key(track_id) {
            cache.clear();
        }
        cache.insert(track_id.to_owned(), lines.to_vec());
    }
}

fn lyrics_for_recording(
    id: &str,
    mut fetch: impl FnMut(&str) -> CoreResult<Vec<LyricLine>>,
    equivalent: impl FnOnce(&str) -> CoreResult<Option<String>>,
) -> CoreResult<Vec<LyricLine>> {
    let original = fetch(id);
    match &original {
        Ok(lines) if lines.is_empty() => {}
        Err(CoreError::RegionUnavailable | CoreError::NotFound(_)) => {}
        _ => return original,
    }
    match equivalent(id) {
        Ok(Some(current)) if current != id => fetch(&current),
        Err(CoreError::NotFound(_)) | Ok(_) => original,
        Err(error) => Err(error),
    }
}

// The two relationships can carry different localizations. Require the same
// vocal and timestamp so repeated choruses and simultaneous singers stay distinct.
fn merge_supporting_lines(lines: &mut [LyricLine], extra: &[LyricLine]) -> bool {
    if extra.is_empty() || lines.is_empty() {
        return false;
    }
    let mut changed = false;
    if !lines[0].untimed
        && lines[0].spatial_offset_ms.is_none()
        && extra[0].spatial_offset_ms.is_some()
    {
        lines[0].spatial_offset_ms = extra[0].spatial_offset_ms;
        changed = true;
    }
    for line in lines {
        let index = extra.partition_point(|other| other.start < line.start);
        let mut matches = extra[index..]
            .iter()
            .take_while(|other| other.start == line.start)
            .filter(|other| {
                other.untimed == line.untimed
                    && other.text == line.text
                    && other.vocalist == line.vocalist
                    && other
                        .background
                        .iter()
                        .map(|b| &b.vocal.text)
                        .eq(line.background.iter().map(|b| &b.vocal.text))
            });
        let Some(other) = matches.next() else {
            continue;
        };
        if matches.next().is_some() {
            continue;
        }
        changed |= merge_support(
            &mut line.translation,
            &mut line.romanization,
            &other.translation,
            &other.romanization,
        );
        for (bg, source) in line.background.iter_mut().zip(&other.background) {
            changed |= merge_support(
                &mut bg.translation,
                &mut bg.romanization,
                &source.translation,
                &source.romanization,
            );
        }
    }
    changed
}

fn merge_support(
    translation: &mut Option<String>,
    reading: &mut Option<LyricSubLine>,
    other_translation: &Option<String>,
    other_reading: &Option<LyricSubLine>,
) -> bool {
    let mut changed = false;
    if translation.is_none() && other_translation.is_some() {
        translation.clone_from(other_translation);
        changed = true;
    }
    if let Some(other) = other_reading
        && reading.as_ref().is_none_or(|current| {
            current.spans.is_empty() && !other.spans.is_empty() && current.text == other.text
        })
    {
        *reading = Some(other.clone());
        changed = true;
    }
    changed
}

fn fetch_lyric_variants(
    fetch: impl Fn(&str) -> CoreResult<Vec<LyricLine>> + Sync,
    publish: &mut (dyn FnMut(&[LyricLine]) + Send),
) -> CoreResult<Vec<LyricLine>> {
    // Either Apple relationship can carry timed spans. Use the same winner
    // for progressive publication and the final result, regardless of arrival order.
    let best = Mutex::new((publish, (false, false, false), Vec::<LyricLine>::new()));
    let load = |relationship| {
        let mut lines = fetch(relationship)?;
        if let Some(first) = lines.first() {
            let rank = (
                !first.untimed,
                lines.iter().any(|line| !line.spans.is_empty()),
                relationship == "syllable-lyrics",
            );
            let mut state = best.lock().unwrap();
            let (publish, current, winner) = &mut *state;
            if winner.is_empty() || rank > *current {
                merge_supporting_lines(&mut lines, winner);
                if lines != *winner {
                    publish(&lines);
                    *winner = lines;
                }
                *current = rank;
            } else if merge_supporting_lines(winner, &lines) {
                publish(winner);
            }
        }
        Ok(())
    };
    let (syllable, line) = thread::scope(|scope| {
        let fallback = scope.spawn(|| load("lyrics"));
        let syllable = load("syllable-lyrics");
        let line = fallback
            .join()
            .unwrap_or_else(|_| Err(CoreError::Network("Lyrics worker failed".into())));
        (syllable, line)
    });
    let (_, _, lines) = best.into_inner().unwrap();
    if lines.is_empty() {
        for result in [line, syllable] {
            if let Err(error) = result
                && !matches!(error, CoreError::NotFound(_))
            {
                return Err(error);
            }
        }
    }
    Ok(lines)
}

fn fetch_lyrics_document(
    tokens: &dyn cortland_core::TokenProvider,
    mut send: impl FnMut(&str) -> Result<Response<ureq::Body>, ureq::Error>,
    mut wait: impl FnMut(Duration),
) -> CoreResult<LyricsResponse> {
    let mut developer = zeroize::Zeroizing::new(tokens.developer_or_web_token()?);
    let mut renewed = false;
    let mut backoffs = LYRICS_RETRY_DELAYS.into_iter();
    loop {
        tokens.check_session()?;
        let mut retry_after = None;
        let response = match send(&developer) {
            Ok(reply)
                if reply.status().is_client_error()
                    && !matches!(reply.status().as_u16(), 408 | 429) =>
            {
                if let Some(next) =
                    crate::session::replacement_for_read(tokens, &developer, &reply, &|| !renewed)?
                {
                    developer = next;
                    renewed = true;
                    continue;
                }
                return Err(crate::catalog::response_error(reply));
            }
            other => other,
        };
        let result = response.and_then(|response| match response.status().as_u16() {
            204 => Ok(None),
            200 => response
                .into_body()
                .into_with_config()
                .limit(4 * 1024 * 1024)
                .read_to_vec()
                .map(Some),
            status => {
                if matches!(status, 408 | 429 | 500 | 502 | 503 | 504) {
                    retry_after = lyrics_retry_after(response.headers());
                }
                Err(ureq::Error::StatusCode(status))
            }
        });
        tokens.check_session()?;
        let error = match result {
            Ok(None) => return Ok(LyricsResponse::default()),
            Ok(Some(bytes)) => {
                return serde_json::from_slice(&bytes)
                    .map_err(|_| CoreError::Network("Invalid Apple Music lyrics response".into()));
            }
            Err(error) => error,
        };
        let retry_after =
            retry_after.or_else(|| transient_lyrics_transport(&error).then_some(Duration::ZERO));
        let (Some(backoff), Some(retry_after)) = (backoffs.next(), retry_after) else {
            return Err(map_http_error(error));
        };
        wait(backoff.max(retry_after));
    }
}

fn lyrics_retry_after(headers: &HeaderMap) -> Option<Duration> {
    let Some(value) = headers.get(RETRY_AFTER) else {
        return Some(Duration::ZERO);
    };
    // Leave long or unrecognized server delays to an explicit later request.
    let delay = Duration::from_secs(value.to_str().ok()?.parse().ok()?);
    (delay <= Duration::from_secs(1)).then_some(delay)
}

fn transient_lyrics_transport(error: &ureq::Error) -> bool {
    match error {
        ureq::Error::Timeout(_) | ureq::Error::ConnectionFailed => true,
        ureq::Error::Io(error) => matches!(
            error.kind(),
            ErrorKind::ConnectionAborted
                | ErrorKind::ConnectionRefused
                | ErrorKind::ConnectionReset
                | ErrorKind::BrokenPipe
                | ErrorKind::TimedOut
                | ErrorKind::UnexpectedEof
        ),
        _ => false,
    }
}

fn read_lyrics(response: LyricsResponse) -> CoreResult<Vec<LyricLine>> {
    let mut failure = None;
    for resource in response.data {
        let attributes = resource.attributes;
        let primary = attributes
            .ttml
            .as_deref()
            .filter(|ttml| !ttml.trim().is_empty());
        let localizations = attributes
            .ttml_localizations
            .as_deref()
            .filter(|ttml| !ttml.trim().is_empty());
        match (primary, localizations) {
            (Some(main_ttml), extra) => match parse_ttml_with_localizations(main_ttml, extra) {
                Ok(lines) if !lines.is_empty() => return Ok(lines),
                Ok(_) => {}
                Err(error) => failure = Some(error),
            },
            (None, Some(loc_ttml)) => match parse_ttml(loc_ttml) {
                Ok(lines) if !lines.is_empty() => return Ok(lines),
                Ok(_) => {}
                Err(error) => failure = Some(error),
            },
            (None, None) => {}
        }
    }
    failure.map_or_else(|| Ok(Vec::new()), Err)
}

#[derive(Default)]
struct SupportingMetadata {
    spatial_offset_ms: Option<i32>,
    translations: HashMap<String, VocalParts>,
    transliterations: HashMap<String, VocalParts>,
}

fn parse_ttml(ttml: &str) -> CoreResult<Vec<LyricLine>> {
    parse_ttml_with_localizations(ttml, None)
}

fn parse_ttml_with_localizations(
    ttml: &str,
    localizations: Option<&str>,
) -> CoreResult<Vec<LyricLine>> {
    let document = Document::parse(ttml)
        .map_err(|_| CoreError::Network("Invalid Apple Music lyric timing".into()))?;
    let mut lines = document_lines(&document, localizations);
    // A timed document may also contain untimed metadata paragraphs.
    if lines.iter().any(|line| !line.untimed) {
        lines.retain(|line| !line.untimed);
    }
    lines.sort_by_key(|line| line.start);
    Ok(lines)
}

fn document_lines(document: &Document<'_>, localizations: Option<&str>) -> Vec<LyricLine> {
    let mut metadata = parse_supporting_metadata(document);
    if let Some(loc_ttml) = localizations
        && let Ok(loc_doc) = Document::parse(loc_ttml)
    {
        let extra = parse_supporting_metadata(&loc_doc);
        metadata.spatial_offset_ms = metadata.spatial_offset_ms.or(extra.spatial_offset_ms);
        for (key, value) in extra.translations {
            metadata.translations.entry(key).or_insert(value);
        }
        for (key, value) in extra.transliterations {
            metadata.transliterations.entry(key).or_insert(value);
        }
    }

    let (mut primary_agent, group_agents) = parse_agents(document);
    let mut lines: Vec<_> = document
        .root_element()
        .children()
        .filter(|node| node.tag_name().name() == "body")
        .flat_map(|body| body.descendants())
        .filter(|node| node.tag_name().name() == "p")
        .filter_map(|node| parse_line(node, &mut primary_agent, &group_agents, &metadata))
        .collect();
    if let Some(first) = lines
        .iter_mut()
        .filter(|line| !line.untimed)
        .min_by_key(|line| line.start)
    {
        first.spatial_offset_ms = metadata.spatial_offset_ms;
    }
    lines
}

fn attr_local<'a>(node: Node<'a, '_>, name: &str) -> Option<&'a str> {
    node.attributes()
        .find(|attr| attr.name() == name)
        .map(|attr| attr.value())
}

fn parse_agents(document: &Document<'_>) -> (Option<String>, HashSet<String>) {
    let mut primary = None;
    let mut groups = HashSet::new();
    for node in document
        .root_element()
        .children()
        .filter(|node| node.tag_name().name() == "head")
        .flat_map(|head| head.descendants())
        .filter(|node| node.tag_name().name() == "agent")
    {
        let Some(id) = attr_local(node, "id") else {
            continue;
        };
        match node.attribute("type") {
            Some("other" | "group") => {
                groups.insert(id.to_owned());
            }
            _ => {
                if primary.is_none() {
                    primary = Some(id.to_owned());
                }
            }
        }
    }
    (primary, groups)
}

fn parse_supporting_metadata(document: &Document<'_>) -> SupportingMetadata {
    let mut metadata = SupportingMetadata::default();
    let head_nodes = document
        .root_element()
        .children()
        .filter(|node| node.tag_name().name() == "head")
        .flat_map(|head| head.descendants());

    for node in head_nodes {
        match node.tag_name().name() {
            "audio" if attr_local(node, "role") == Some("spatial") => {
                if let Some(raw) = attr_local(node, "lyricOffset")
                    && let Ok(seconds) = raw.trim().parse::<f64>()
                    && let Ok(duration) = Duration::try_from_secs_f64(seconds.abs())
                    && let Ok(ms) = i32::try_from(duration.as_millis())
                {
                    metadata
                        .spatial_offset_ms
                        .get_or_insert(if seconds < 0. { -ms } else { ms });
                }
            }
            kind @ ("translation" | "transliteration") => {
                let entries = if kind == "translation" {
                    &mut metadata.translations
                } else {
                    &mut metadata.transliterations
                };
                if !entries.is_empty() {
                    continue;
                }
                for entry in node
                    .children()
                    .filter(|child| child.tag_name().name() == "text")
                {
                    if let Some(key) = entry.attribute("for") {
                        let parts = parse_parts(entry);
                        if parts.lead.is_some() || !parts.background.is_empty() {
                            entries.insert(key.to_owned(), parts);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    metadata
}

#[derive(Clone, Default)]
struct VocalParts {
    lead: Option<LyricSubLine>,
    background: Vec<LyricSubLine>,
}

// Apple mirrors the vocal structure in each keyed localization. Keep x-bg
// separate even when the singers overlap or a voice has no lead text.
fn parse_parts(node: Node<'_, '_>) -> VocalParts {
    let mut text = String::new();
    let mut spans = Vec::new();
    let mut background = Vec::new();
    for child in node.children() {
        if child.has_tag_name("span") && attr_local(child, "role") == Some("x-bg") {
            let mut bg_text = String::new();
            let mut bg_spans = Vec::new();
            append_text(child, &mut bg_text, &mut bg_spans);
            if let Some(sub) = finish_subline(child, bg_text, bg_spans) {
                let mut sub = sub;
                strip_outer_parens(&mut sub);
                if !sub.text.is_empty() {
                    background.push(sub);
                }
            }
        } else if !matches!(attr_local(child, "role"), Some("x-roman" | "x-translation")) {
            append_text(child, &mut text, &mut spans);
        }
    }
    VocalParts {
        lead: finish_subline(node, text, spans),
        background,
    }
}

fn finish_subline(
    node: Node<'_, '_>,
    mut text: String,
    spans: Vec<LyricSpan>,
) -> Option<LyricSubLine> {
    if text.ends_with(' ') {
        text.pop();
    }
    if text.is_empty() {
        return None;
    }
    let start = time(node.attribute("begin")).or_else(|| spans.iter().map(|span| span.start).min());
    let end = time(node.attribute("end"))
        .or_else(|| {
            start.and_then(|begin| {
                time(node.attribute("dur")).and_then(|duration| begin.checked_add(duration))
            })
        })
        .or_else(|| spans.iter().map(|span| span.end).max())
        .filter(|end| start.is_none_or(|begin| *end > begin));
    Some(LyricSubLine {
        text,
        start,
        end,
        spans,
    })
}

fn parse_line(
    node: Node<'_, '_>,
    primary_agent: &mut Option<String>,
    group_agents: &HashSet<String>,
    metadata: &SupportingMetadata,
) -> Option<LyricLine> {
    let VocalParts { lead, background } = parse_parts(node);
    if lead.is_none() && background.is_empty() {
        return None;
    }
    let (text, spans) = lead.map(|part| (part.text, part.spans)).unwrap_or_default();
    let start = time(node.attribute("begin"))
        .or_else(|| spans.iter().map(|span| span.start).min())
        .or_else(|| background.iter().filter_map(|bg| bg.start).min());
    let untimed = start.is_none();
    let start = start.unwrap_or_default();
    let end = time(node.attribute("end"))
        .or_else(|| time(node.attribute("dur")).and_then(|duration| start.checked_add(duration)))
        .or_else(|| {
            spans
                .iter()
                .map(|span| span.end)
                .chain(background.iter().filter_map(|bg| bg.end))
                .max()
        })
        .filter(|end| *end > start);

    // TTML permits a singer on the enclosing verse or body. A line's own
    // assignment takes precedence, including explicit group vocals.
    let vocalist = match node
        .ancestors()
        .find_map(|parent| attr_local(parent, "agent"))
    {
        Some(agent) => {
            if group_agents.contains(agent) {
                LyricVocalist::Primary
            } else {
                let primary = primary_agent.get_or_insert_with(|| agent.to_owned());
                if primary == agent {
                    LyricVocalist::Primary
                } else {
                    LyricVocalist::Secondary
                }
            }
        }
        None => LyricVocalist::Primary,
    };

    let key = attr_local(node, "key").or_else(|| attr_local(node, "id"));
    let supporting = |role, entries: &HashMap<String, VocalParts>| {
        node.children()
            .find(|child| attr_local(*child, "role") == Some(role))
            .map(parse_parts)
            .or_else(|| key.and_then(|k| entries.get(k).cloned()))
            .unwrap_or_default()
    };
    let readings = supporting("x-roman", &metadata.transliterations);
    let translations = supporting("x-translation", &metadata.translations);
    let (romanization, translation) = distinct_support(&text, readings.lead, translations.lead);
    let count = background.len();
    let background = background
        .into_iter()
        .enumerate()
        .map(|(index, vocal)| {
            let reading = matching_part(&readings.background, &vocal, index, count);
            let translated = matching_part(&translations.background, &vocal, index, count);
            let (romanization, translation) = distinct_support(&vocal.text, reading, translated);
            LyricBackground {
                vocal,
                romanization,
                translation,
            }
        })
        .collect();

    Some(LyricLine {
        untimed,
        spatial_offset_ms: None,
        start,
        end,
        text,
        spans,
        vocalist,
        background,
        romanization,
        translation,
    })
}

fn matching_part(
    parts: &[LyricSubLine],
    vocal: &LyricSubLine,
    index: usize,
    count: usize,
) -> Option<LyricSubLine> {
    // Prefer exact timing when the metadata reorders voices. Untimed translations
    // follow the explicit x-bg order only when every voice is represented.
    if vocal.start.is_some() {
        let mut timed = parts
            .iter()
            .filter(|p| p.start == vocal.start && p.end == vocal.end);
        if let Some(part) = timed.next()
            && timed.next().is_none()
        {
            return Some(part.clone());
        }
    }
    (parts.len() == count).then(|| parts[index].clone())
}

fn distinct_support(
    text: &str,
    reading: Option<LyricSubLine>,
    translation: Option<LyricSubLine>,
) -> (Option<LyricSubLine>, Option<String>) {
    let repeats = |value: &str| value.split_whitespace().eq(text.split_whitespace());
    let reading = reading.filter(|r| !repeats(&r.text));
    let translation = translation
        .map(|t| t.text)
        .filter(|tr| !repeats(tr) && !reading.as_ref().is_some_and(|r| r.text == *tr));
    (reading, translation)
}

fn append_text(node: Node<'_, '_>, text: &mut String, spans: &mut Vec<LyricSpan>) {
    if node.is_text() {
        for character in node.text().unwrap_or_default().chars() {
            if matches!(character, ' ' | '\t' | '\n' | '\r') {
                if !text.is_empty() && !text.ends_with(' ') {
                    text.push(' ');
                }
            } else {
                text.push(character);
            }
        }
        return;
    }
    if node.has_tag_name("br") {
        if !text.is_empty() && !text.ends_with(' ') {
            text.push(' ');
        }
        return;
    }
    let start_byte = text.len();
    let nested_start = spans.len();
    for child in node.children() {
        append_text(child, text, spans);
    }
    // Prefer timed descendants over a timed wrapper covering the same text.
    if node.has_tag_name("span")
        && spans.len() == nested_start
        && let Some(start) = time(node.attribute("begin"))
        && let Some(end) = time(node.attribute("end")).or_else(|| {
            time(node.attribute("dur")).and_then(|duration| start.checked_add(duration))
        })
        && end > start
    {
        let fragment = &text[start_byte..];
        let start_byte = start_byte + fragment.len() - fragment.trim_start().len();
        let end_byte = text.trim_end().len();
        if start_byte < end_byte {
            spans.push(LyricSpan {
                range: start_byte..end_byte,
                start,
                end,
            });
        }
    }
}

fn strip_outer_parens(sub: &mut LyricSubLine) {
    loop {
        let trimmed = sub.text.trim();
        let Some((open, close)) = [('(', ')'), ('（', '）')]
            .into_iter()
            .find(|&(o, c)| trimmed.starts_with(o) && trimmed.ends_with(c))
        else {
            break;
        };
        // Only strip when the leading opener matches the trailing closer across the whole string.
        let mut depth = 0usize;
        let mut wraps_all = true;
        let last_idx = trimmed.len() - close.len_utf8();
        for (byte_idx, ch) in trimmed.char_indices() {
            if ch == open {
                depth += 1;
            } else if ch == close {
                depth = depth.saturating_sub(1);
                if depth == 0 && byte_idx < last_idx {
                    wraps_all = false;
                    break;
                }
            }
        }
        if !wraps_all || depth != 0 {
            break;
        }
        let leading_ws = sub.text.len() - sub.text.trim_start().len();
        let inner_start = leading_ws + open.len_utf8();
        let inner_end = sub.text.trim_end().len() - close.len_utf8();
        if inner_start >= inner_end {
            sub.text.clear();
            sub.spans.clear();
            break;
        }
        let inner = &sub.text[inner_start..inner_end];
        let inner_lead_ws = inner.len() - inner.trim_start().len();
        let slice_start = inner_start + inner_lead_ws;
        let slice_end = inner_start + inner.trim_end().len();
        let new_text = sub.text[slice_start..slice_end].to_owned();
        let new_len = new_text.len();
        sub.spans.retain_mut(|span| {
            let s = span.range.start.saturating_sub(slice_start).min(new_len);
            let e = span.range.end.saturating_sub(slice_start).min(new_len);
            span.range = s..e;
            s < e
        });
        sub.text = new_text;
    }
}

// TTML media offsets and clock times. Apple also uses m:ss and bare seconds.
fn time(value: Option<&str>) -> Option<Duration> {
    fn digits(s: &str) -> bool {
        !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
    }
    fn decimal(s: &str) -> Option<f64> {
        let valid = s
            .split_once('.')
            .map_or_else(|| digits(s), |(a, b)| digits(a) && digits(b));
        valid.then(|| s.parse().ok()).flatten()
    }
    let value = value?.trim();
    let seconds = if let Some((prefix, last)) = value.rsplit_once(':') {
        let (hours, minutes) = match prefix.split_once(':') {
            Some((h, m)) if digits(h) && m.len() == 2 && m.parse::<u8>().ok()? < 60 => {
                (h.parse::<u64>().ok()?, m)
            }
            Some(_) => return None,
            None => (0, prefix),
        };
        let seconds = decimal(last)?;
        if !digits(minutes) || last.split('.').next()?.len() != 2 || seconds >= 60.0 {
            return None;
        }
        hours as f64 * 3600.0 + minutes.parse::<u64>().ok()? as f64 * 60.0 + seconds
    } else if let Some(ms) = value.strip_suffix("ms") {
        decimal(ms)? / 1000.0
    } else if let Some(m) = value.strip_suffix('m') {
        decimal(m)? * 60.0
    } else if let Some(h) = value.strip_suffix('h') {
        decimal(h)? * 3600.0
    } else {
        decimal(value.strip_suffix('s').unwrap_or(value))?
    };
    Duration::try_from_secs_f64(seconds).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mixed_language_lyrics_skip_echoes_and_keep_distinct_readings() {
        let lyrics = parse_ttml(r#"<tt><body>
          <p begin="1s">Hello<span role="x-roman">Hello</span><span role="x-translation">Hello</span></p>
          <p begin="2s">声<span role="x-roman">koe</span><span role="x-translation">voice</span></p>
        </body></tt>"#).unwrap();
        assert!(lyrics[0].romanization.is_none() && lyrics[0].translation.is_none());
        assert_eq!(lyrics[1].romanization.as_ref().unwrap().text, "koe");
        assert_eq!(lyrics[1].translation.as_deref(), Some("voice"));
    }

    #[test]
    fn timing_winner_keeps_other_variants_matching_translation_in_either_order() {
        for delayed in ["lyrics", "syllable-lyrics"] {
            let (release, gate) = std::sync::mpsc::sync_channel(1);
            let gate = Mutex::new(gate);
            let mut previews = vec![];
            let result = fetch_lyric_variants(|variant| {
                if variant == delayed {
                    gate.lock().unwrap().recv_timeout(Duration::from_secs(2)).unwrap();
                }
                if variant == "lyrics" {
                    parse_ttml("<tt><body><p begin='1s'>声<span role='x-translation'>voice</span></p></body></tt>")
                } else {
                    parse_ttml("<tt><body><p begin='1s'><span begin='1s' end='2s'>声</span></p><p begin='3s'>声</p></body></tt>")
                }
            }, &mut |lines| {
                if previews.is_empty() { release.send(()).unwrap(); }
                previews.push(lines.to_vec());
            }).unwrap();
            assert_eq!(previews.last(), Some(&result));
            assert_eq!(result[0].spans.len(), 1);
            assert_eq!(result[0].translation.as_deref(), Some("voice"));
            assert!(result[1].translation.is_none());
        }
    }

    #[test]
    fn spatial_calibration_survives_localizations_and_timing_selection() {
        let body = "<tt><body><p begin='3s'>Two</p><p begin='1s'>One</p></body></tt>";
        let metadata = "<tt><head><metadata><iTunesMetadata leadingSilence='1.5'>
            <audio role='stereo' lyricOffset='0.9'/><audio role='spatial' lyricOffset='NaN'/>
            <audio role='spatial' lyricOffset='-0.088'/></iTunesMetadata></metadata></head></tt>";
        let localized = parse_ttml_with_localizations(body, Some(metadata)).unwrap();
        assert_eq!(localized[0].spatial_offset_ms, Some(-88));
        assert_eq!(localized[1].spatial_offset_ms, None);
        let mut plain = parse_ttml(body).unwrap();
        assert!(merge_supporting_lines(&mut plain, &localized));
        assert_eq!(plain, localized);
        let plus = metadata.replace("-0.088", "+0.058");
        let mut winner = parse_ttml_with_localizations(body, Some(&plus)).unwrap();
        assert!(!merge_supporting_lines(&mut winner, &localized));
        assert_eq!(winner[0].spatial_offset_ms, Some(58));
        let invalid = metadata.replace("-0.088", "1e100");
        assert_eq!(
            parse_ttml_with_localizations(body, Some(&invalid)).unwrap()[0].spatial_offset_ms,
            None
        );
    }

    #[test]
    fn supporting_text_follows_the_singer_and_backing_voice_even_when_they_overlap() {
        let lyrics = parse_ttml(r#"<tt><head><metadata>
            <agent type="person" id="v1"/><agent type="person" id="v2"/><agent type="group" id="both"/>
            <transliterations><transliteration>
            <text for="A"><span begin="1" end="3">sam</span>
                <span role="x-bg"><span begin="2" end="4">ming</span></span>
                <span role="x-bg"><span begin="1" end="2">oi</span></span></text>
            <text for="B">tin<span role="x-bg">Oh</span></text>
            </transliteration></transliterations>
            <translations><translation><text for="A">heart<span role="x-bg">love</span><span role="x-bg">bright</span></text></translation></translations>
            </metadata></head><body><div agent="v2">
            <p key="A" begin="1"><span begin="1" end="3">心</span>
                <span role="x-bg"><span begin="1" end="2">愛</span></span>
                <span role="x-bg"><span begin="2" end="4">明</span></span></p>
            <p key="B" agent="v1" begin="1">天<span role="x-bg">Oh</span></p>
            <p agent="both" begin="4">Together</p>
            </div></body></tt>"#).unwrap();
        let [a, b, group] = lyrics.as_slice() else {
            panic!()
        };
        assert_eq!(a.vocalist, LyricVocalist::Secondary);
        assert_eq!(a.romanization.as_ref().unwrap().text, "sam");
        assert_eq!(a.translation.as_deref(), Some("heart"));
        assert_eq!(a.vocal_end(), Some(Duration::from_secs(4)));
        for (bg, reading, translation) in [
            (&a.background[0], "oi", "love"),
            (&a.background[1], "ming", "bright"),
        ] {
            let rom = bg.romanization.as_ref().unwrap();
            assert_eq!(&rom.text[rom.spans[0].range.clone()], reading);
            assert_eq!(rom.spans[0].start, bg.vocal.spans[0].start);
            assert_eq!(bg.translation.as_deref(), Some(translation));
        }
        assert_eq!(b.vocalist, LyricVocalist::Primary);
        assert_eq!(b.romanization.as_ref().unwrap().text, "tin");
        assert!(b.background[0].romanization.is_none());
        assert_eq!(group.vocalist, LyricVocalist::Primary);
    }

    #[test]
    fn localized_syllable_document_preserves_jyutping_timing() {
        let response = serde_json::from_value(serde_json::json!({"data":[{"attributes":{
            "ttmlLocalizations": r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:itunes="urn:itunes">
                <head><metadata><iTunesMetadata><transliterations>
                    <transliteration xml:lang="zh-Latn-jyutping"><text for="L1"><span begin="1" end="2">gam</span> <span begin="2" end="3">tin</span></text></transliteration>
                </transliterations></iTunesMetadata></metadata></head>
                <body><p itunes:key="L1" begin="1" end="3"><span begin="1" end="2">今</span><span begin="2" end="3">天</span></p></body>
            </tt>"#
        }}]})).unwrap();
        let lines = read_lyrics(response).unwrap();
        let rom = lines[0].romanization.as_ref().unwrap();
        assert_eq!(rom.text, "gam tin");
        assert_eq!(rom.spans.len(), 2);
        assert_eq!(rom.spans[1].range, 4..7);
        assert_eq!(rom.spans[1].start, lines[0].spans[1].start);
    }

    #[test]
    fn retired_song_recovers_unsynced_lines_without_replacing_valid_lyrics() {
        let plain = parse_ttml(r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p>One</p><p>Two</p></div></body></tt>"#).unwrap();
        let mut published = Vec::new();
        let result = lyrics_for_recording(
            "1",
            |id| {
                fetch_lyric_variants(
                    |kind| {
                        if id == "2" && kind == "lyrics" {
                            Ok(plain.clone())
                        } else {
                            Ok(vec![])
                        }
                    },
                    &mut |lines| published.extend_from_slice(lines),
                )
            },
            |_| Ok(Some("2".into())),
        )
        .unwrap();
        assert_eq!(result, plain);
        assert_eq!(published, plain);
        assert!(result.iter().all(|line| line.untimed));
        assert_eq!(
            lyrics_for_recording("2", |_| Ok(plain.clone()), |_| panic!()).unwrap(),
            plain
        );
        assert!(
            lyrics_for_recording(
                "2",
                |_| Err(CoreError::Network("offline".into())),
                |_| panic!()
            )
            .is_err()
        );
        assert!(
            lyrics_for_recording("2", |_| Ok(vec![]), |_| Ok(Some("2".into())))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn untimed_lyrics_keep_order_and_never_replace_real_timing() {
        let plain = parse_ttml("<tt><body><div><p>冬</p><p>春</p></div></body></tt>").unwrap();
        assert_eq!(
            plain.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["冬", "春"]
        );
        assert!(plain.iter().all(|line| line.untimed));
        let timed =
            parse_ttml(r#"<tt><body><p>Header</p><p begin="0:00.000">First</p></body></tt>"#)
                .unwrap();
        assert_eq!(timed.len(), 1);
        assert!(!timed[0].untimed);
        let actual = fetch_lyric_variants(
            |kind| {
                Ok(if kind == "lyrics" {
                    timed.clone()
                } else {
                    plain.clone()
                })
            },
            &mut |_| {},
        )
        .unwrap();
        assert_eq!(actual, timed);
        assert!(parse_ttml("<tt><body/></tt>").unwrap().is_empty());
    }

    fn fixed_tokens() -> crate::StaticTokenProvider {
        crate::StaticTokenProvider::new("fixed".into(), None)
    }

    #[test]
    fn disconnect_during_lyrics_backoff_prevents_resending_credentials() {
        use std::sync::atomic::{AtomicBool, Ordering};
        struct Grant(AtomicBool);
        impl cortland_core::TokenProvider for Grant {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                Ok("dev".into())
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                Ok(None)
            }
            fn check_session(&self) -> CoreResult<()> {
                self.0
                    .load(Ordering::Relaxed)
                    .then_some(())
                    .ok_or_else(|| CoreError::AuthRequired("closed".into()))
            }
        }
        let grant = Grant(AtomicBool::new(true));
        let mut attempts = 0;
        let result = fetch_lyrics_document(
            &grant,
            |_| {
                attempts += 1;
                Ok(lyrics_http_response(503, None))
            },
            |_| grant.0.store(false, Ordering::Relaxed),
        );
        assert!(matches!(result, Err(CoreError::AuthRequired(_))));
        assert_eq!(attempts, 1);
    }

    #[test]
    fn lyrics_renew_once_without_resetting_transport_backoff_or_subscriber_consent() {
        struct Rotating;
        impl cortland_core::TokenProvider for Rotating {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                Ok("first".into())
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                panic!("renewal must not reload the subscriber grant")
            }
            fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
                assert_eq!(rejected, "first");
                Ok(Some("second".into()))
            }
        }

        for final_status in [204, 401, 503] {
            let mut replies = [503, 401, 503, final_status].into_iter();
            let mut sent = Vec::new();
            let mut waits = Vec::new();
            let result = fetch_lyrics_document(
                &Rotating,
                |token| {
                    sent.push(token.to_owned());
                    Ok(lyrics_http_response(replies.next().unwrap(), None))
                },
                |delay| waits.push(delay),
            );
            assert_eq!(result.is_ok(), final_status == 204);
            assert_eq!(sent, ["first", "first", "second", "second"]);
            assert_eq!(waits, LYRICS_RETRY_DELAYS);
        }

        let result = fetch_lyrics_document(
            &Rotating,
            |token| {
                assert_eq!(token, "first");
                Ok(lyrics_http_response(401, Some("1")))
            },
            |_| panic!("unexpected retry"),
        );
        assert!(result.is_err());
    }

    #[test]
    fn retries_transient_lyrics_failures_with_bounded_exponential_backoff() {
        let mut failures = [
            Err(ureq::Error::Timeout(ureq::Timeout::Global)),
            Ok(lyrics_http_response(503, None)),
            Ok(lyrics_http_response(503, None)),
        ]
        .into_iter();
        let mut waits = Vec::new();
        assert!(matches!(
            fetch_lyrics_document(
                &fixed_tokens(),
                |_| failures.next().unwrap(),
                |delay| waits.push(delay)
            ),
            Err(CoreError::Network(_))
        ));
        assert_eq!(
            waits,
            [Duration::from_millis(250), Duration::from_millis(500)]
        );
    }

    #[test]
    fn retries_a_short_rate_limit_but_stops_for_long_delays_or_terminal_responses() {
        let mut responses = [
            lyrics_http_response(429, Some("1")),
            lyrics_http_response(204, None),
        ]
        .into_iter();
        let mut waits = Vec::new();
        assert!(
            fetch_lyrics_document(
                &fixed_tokens(),
                |_| Ok(responses.next().unwrap()),
                |delay| waits.push(delay)
            )
            .is_ok()
        );
        assert_eq!(waits, [Duration::from_secs(1)]);

        for (status, retry_after) in [(429, Some("60")), (401, None), (404, None), (200, None)] {
            assert!(
                fetch_lyrics_document(
                    &fixed_tokens(),
                    |_| Ok(lyrics_http_response(status, retry_after)),
                    |_| panic!("unexpected retry")
                )
                .is_err()
            );
        }
    }

    fn lyrics_http_response(status: u16, retry_after: Option<&str>) -> Response<ureq::Body> {
        let mut builder = Response::builder().status(status);
        if let Some(retry_after) = retry_after {
            builder = builder.header(RETRY_AFTER, retry_after);
        }
        builder
            .body(ureq::Body::builder().data(Vec::new()))
            .unwrap()
    }

    #[test]
    fn richer_timing_wins_even_when_the_syllable_endpoint_returns_only_lines() {
        let mut published = Vec::new();
        let result = fetch_lyric_variants(
            |variant| {
                if variant == "lyrics" {
                    parse_ttml("<tt><body><p begin='1s'><span begin='1s' end='2s'>One</span></p></body></tt>")
                } else {
                    parse_ttml("<tt><body><p begin='1s'>One</p></body></tt>")
                }
            },
            &mut |lines| published.push(lines[0].spans.len()),
        ).unwrap();
        assert_eq!(result[0].spans.len(), 1);
        assert_eq!(published.last(), Some(&1));

        let mut count = 0;
        fetch_lyric_variants(
            |_| parse_ttml("<tt><body><p begin='1s'>One</p></body></tt>"),
            &mut |_| count += 1,
        )
        .unwrap();
        assert_eq!(count, 1);
    }

    #[test]
    fn publishes_available_lyrics_before_waiting_for_the_other_variant() {
        for delayed in ["lyrics", "syllable-lyrics"] {
            let (release, gate) = std::sync::mpsc::sync_channel(1);
            let gate = Mutex::new(gate);
            let mut published = Vec::new();
            let result = fetch_lyric_variants(
                |variant| {
                    if variant == delayed {
                        gate.lock()
                            .unwrap()
                            .recv_timeout(Duration::from_secs(2))
                            .expect("the ready variant must publish before the delayed one");
                    }
                    parse_ttml(&format!(
                        "<tt><body><div><p begin='1s'>{variant}</p></div></body></tt>"
                    ))
                },
                &mut |lines| {
                    if published.is_empty() {
                        release.send(()).unwrap();
                    }
                    published.push(lines[0].text.clone());
                },
            )
            .unwrap();
            assert_eq!(result[0].text, "syllable-lyrics");
            let expected = if delayed == "lyrics" {
                vec!["syllable-lyrics"]
            } else {
                vec!["lyrics", "syllable-lyrics"]
            };
            assert_eq!(published, expected);
        }
    }

    #[test]
    fn parses_apple_spans_background_voices_agents_and_supporting_languages() {
        let lyrics = parse_ttml(r#"
            <tt xmlns="http://www.w3.org/ns/ttml"
                xmlns:ttm="http://www.w3.org/ns/ttml#metadata"
                xmlns:itunes="http://music.apple.com/lyric-ttml-internal">
                <head>
                    <metadata>
                        <ttm:agent type="person" xml:id="v1"/>
                        <ttm:agent type="person" xml:id="v2"/>
                        <ttm:agent type="other" xml:id="v1000"/>
                        <iTunesMetadata xmlns="http://music.apple.com/lyric-ttml-internal">
                            <translations>
                                <translation type="subtitle" xml:lang="en-US">
                                    <text for="L1">A and coffee</text>
                                </translation>
                            </translations>
                            <transliterations>
                                <transliteration xml:lang="en-Latn">
                                    <text for="L1"><span begin="1:04.700" end="1:05.400">ka-fe</span></text>
                                </transliteration>
                            </transliterations>
                        </iTunesMetadata>
                        <p begin="0">Ignored</p>
                    </metadata>
                </head>
                <body><div>
                    <p begin="00:01:04.100" end="1:06.250" ttm:agent="v1" itunes:key="L1"> A &amp;
                        <span begin="1:04.700" end="1:05.100">caf</span><span begin="1:05.100" dur="300ms">é</span>
                        <span ttm:role="x-bg"><span begin="65.3s" end="66.250">(声)</span></span>
                    </p>
                    <p begin="1:08.125" end="1:10.000" ttm:agent="v2">
                        <span begin="1:08.125" end="1:09.000">Answer</span>
                        <span ttm:role="x-roman">an-ser</span>
                        <span ttm:role="x-translation">Reply</span>
                    </p>
                    <p begin="1:11.000" ttm:agent="v1000">Together</p>
                </div></body>
            </tt>
        "#).unwrap();

        assert_eq!(lyrics.len(), 3);
        assert_eq!(lyrics[0].text, "A & café");
        assert_eq!(lyrics[0].vocalist, LyricVocalist::Primary);
        assert_eq!(lyrics[0].start, Duration::from_millis(64_100));
        assert_eq!(lyrics[0].end, Some(Duration::from_millis(66_250)));
        assert_eq!(lyrics[0].spans.len(), 2);
        assert_eq!(&lyrics[0].text[lyrics[0].spans[0].range.clone()], "caf");
        assert_eq!(&lyrics[0].text[lyrics[0].spans[1].range.clone()], "é");
        assert_eq!(lyrics[0].spans[1].end, Duration::from_millis(65_400));
        assert_eq!(lyrics[0].background.len(), 1);
        assert_eq!(lyrics[0].background[0].vocal.text, "声");
        assert_eq!(lyrics[0].background[0].vocal.spans.len(), 1);
        assert_eq!(
            &lyrics[0].background[0].vocal.text
                [lyrics[0].background[0].vocal.spans[0].range.clone()],
            "声"
        );
        assert_eq!(
            lyrics[0].background[0].vocal.start,
            Some(Duration::from_millis(65_300))
        );
        assert_eq!(
            lyrics[0].romanization.as_ref().map(|r| r.text.as_str()),
            Some("ka-fe")
        );
        assert_eq!(
            lyrics[0].romanization.as_ref().map(|r| r.spans.len()),
            Some(1)
        );
        assert_eq!(lyrics[0].translation.as_deref(), Some("A and coffee"));

        assert_eq!(lyrics[1].text, "Answer");
        assert_eq!(lyrics[1].vocalist, LyricVocalist::Secondary);
        assert_eq!(
            lyrics[1].romanization.as_ref().map(|r| r.text.as_str()),
            Some("an-ser")
        );
        assert_eq!(lyrics[1].translation.as_deref(), Some("Reply"));

        assert_eq!(lyrics[2].text, "Together");
        assert_eq!(lyrics[2].vocalist, LyricVocalist::Primary);
        assert!(lyrics[2].spans.is_empty());
    }

    #[test]
    fn strips_outer_parentheses_from_background_vocals_without_mangling_pairs() {
        let mut wrapped = LyricSubLine {
            text: "(Ooh, yeah)".to_owned(),
            start: Some(Duration::from_millis(100)),
            end: Some(Duration::from_millis(900)),
            spans: vec![
                LyricSpan {
                    range: 1..4,
                    start: Duration::from_millis(100),
                    end: Duration::from_millis(400),
                },
                LyricSpan {
                    range: 6..10,
                    start: Duration::from_millis(500),
                    end: Duration::from_millis(900),
                },
            ],
        };
        strip_outer_parens(&mut wrapped);
        assert_eq!(wrapped.text, "Ooh, yeah");
        assert_eq!(&wrapped.text[wrapped.spans[0].range.clone()], "Ooh");
        assert_eq!(&wrapped.text[wrapped.spans[1].range.clone()], "yeah");

        let mut fullwidth = LyricSubLine {
            text: "（はぁ）".to_owned(),
            start: None,
            end: None,
            spans: Vec::new(),
        };
        strip_outer_parens(&mut fullwidth);
        assert_eq!(fullwidth.text, "はぁ");

        let mut separate_pairs = LyricSubLine {
            text: "(yeah) (uh)".to_owned(),
            start: None,
            end: None,
            spans: Vec::new(),
        };
        strip_outer_parens(&mut separate_pairs);
        assert_eq!(separate_pairs.text, "(yeah) (uh)");
    }
}
