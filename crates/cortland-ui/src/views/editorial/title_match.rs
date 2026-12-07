use icu_casemap::CaseMapper;
use icu_normalizer::ComposingNormalizer;
use icu_properties::{
    CodePointMapData, CodePointSetData,
    props::{BidiMirroringGlyph, BidiPairedBracketType, TerminalPunctuation},
};

pub(super) type CatalogTitle<'a> = (&'a str, &'a str);

pub(super) fn unique_title<'a>(
    mention: &str,
    candidates: impl Iterator<Item = CatalogTitle<'a>> + Clone,
) -> Option<CatalogTitle<'a>> {
    resolve_title(mention, candidates).ok().flatten()
}

pub(super) fn resolve_title<'a>(
    mention: &str,
    candidates: impl Iterator<Item = CatalogTitle<'a>> + Clone,
) -> Result<Option<CatalogTitle<'a>>, ()> {
    let mut mention = mention.trim();
    if mention.is_empty() {
        return Ok(None);
    }
    if let Some(exact) = unambiguous(
        candidates
            .clone()
            .filter(|(_, title)| title.trim() == mention),
    )? {
        return Ok(Some(exact));
    }
    let candidates: Vec<_> = candidates
        .map(|candidate| {
            (
                candidate,
                canonical_key(candidate.1),
                typography_key(candidate.1),
            )
        })
        .collect();

    // Peel one editorial decoration at a time so a catalog title can retain its own punctuation.
    loop {
        let canonical = canonical_key(mention);
        let typography = typography_key(mention);
        for (position, key) in [mention, &canonical, &typography].into_iter().enumerate() {
            if key.is_empty() {
                continue;
            }
            let matching = candidates
                .iter()
                .filter_map(|(candidate, canonical, typography)| {
                    let keys = [candidate.1.trim(), canonical, typography];
                    (keys[position] == key).then_some(*candidate)
                });
            if let Some(found) = unambiguous(matching)? {
                return Ok(Some(found));
            }
        }
        let Some(peeled) = peel_decoration(mention) else {
            return Ok(None);
        };
        mention = peeled.trim();
    }
}

pub(super) fn abbreviated_track<'a>(
    mention: &str,
    candidates: impl Iterator<Item = CatalogTitle<'a>> + Clone,
) -> Option<CatalogTitle<'a>> {
    for variant in std::iter::successors(Some(mention.trim()), |title| {
        peel_decoration(title).map(str::trim)
    }) {
        let variant = typography_key(variant);
        if variant.is_empty() {
            continue;
        }
        let matches = candidates.clone().filter(|(_, title)| {
            let title = typography_key(title);
            parenthetical_parts(&title).is_some_and(|parts| matches_parts(&variant, &parts))
        });
        if let Some(found) = unambiguous(matches).ok()? {
            return Some(found);
        }
    }
    None
}

pub(super) fn parenthetical_parts(title: &str) -> Option<Vec<(&str, bool)>> {
    let mut parts = Vec::new();
    let mut closing = Vec::new();
    let mut fixed_start = 0;
    let mut group_start = 0;
    for (index, ch) in title.char_indices() {
        match ch {
            '(' | '[' | '（' | '［' => {
                if closing.is_empty() {
                    let fixed = title[fixed_start..index].trim_end();
                    parts.push((fixed, false));
                    group_start = fixed_start + fixed.len();
                }
                closing.push(match ch {
                    '(' => ')',
                    '[' => ']',
                    '（' => '）',
                    _ => '］',
                });
            }
            ')' | ']' | '）' | '］' => {
                if closing.pop() != Some(ch) {
                    return None;
                }
                if closing.is_empty() {
                    fixed_start = index + ch.len_utf8();
                    parts.push((&title[group_start..fixed_start], true));
                }
            }
            _ => {}
        }
    }
    if !closing.is_empty() || parts.is_empty() {
        return None;
    }
    parts.push((&title[fixed_start..], false));
    Some(parts)
}

fn matches_parts(mention: &str, parts: &[(&str, bool)]) -> bool {
    // Each offset is reachable by retaining or omitting complete parenthetical groups.
    let mut offsets = vec![0];
    for &(part, optional) in parts {
        let next = offsets.iter().filter_map(|&offset| {
            let remaining = &mention[offset..];
            let part = if offset == 0 { part.trim_start() } else { part };
            remaining
                .strip_prefix(part)
                .map(|tail| mention.len() - tail.len())
        });
        offsets = if optional {
            next.chain(offsets.iter().copied()).collect()
        } else {
            next.collect()
        };
        if offsets.is_empty() {
            return false;
        }
        offsets.sort_unstable();
        offsets.dedup();
    }
    offsets.contains(&mention.len())
}

fn unambiguous<'a>(
    mut matches: impl Iterator<Item = CatalogTitle<'a>>,
) -> Result<Option<CatalogTitle<'a>>, ()> {
    let Some(first) = matches.next() else {
        return Ok(None);
    };
    if matches.all(|(id, _)| id == first.0) {
        Ok(Some(first))
    } else {
        Err(())
    }
}

fn canonical_key(title: &str) -> String {
    let folded = CaseMapper::new().fold_string(title);
    let normalized = ComposingNormalizer::new_nfc().normalize(&folded);
    normalized.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn typography_key(title: &str) -> String {
    let normalized = ComposingNormalizer::new_nfkc().normalize(title);
    let punctuated: String = normalized
        .chars()
        .filter(|c| {
            !matches!(
                c,
                '\u{00ad}' | '\u{061c}' | '\u{200b}' | '\u{200e}' | '\u{200f}'
                | '\u{202a}'..='\u{202e}' | '\u{2060}' | '\u{2066}'..='\u{2069}'
                | '\u{fe0e}' | '\u{fe0f}' | '\u{feff}'
            )
        })
        .map(|c| match c {
            '‘' | '’' | '‚' | '‛' | 'ʼ' => '\'',
            '“' | '”' | '„' | '‟' | '«' | '»' => '"',
            '‐' | '‑' | '‒' | '–' | '—' | '―' | '−' => '-',
            '、' | '،' => ',',
            '。' => '.',
            '؛' => ';',
            '؟' => '?',
            _ => c,
        })
        .collect();
    // Apple substitutes an angle-shaped glyph in the heart in editorial text.
    let punctuated = punctuated.replace("ᐸ3", "<3");
    let folded = canonical_key(&punctuated);
    let mut chars = folded.chars().peekable();
    let mut key = String::with_capacity(folded.len());
    while let Some(ch) = chars.next() {
        if ch != ' '
            || !(key.ends_with(spaced_punctuation)
                || chars.peek().is_some_and(|&c| spaced_punctuation(c)))
        {
            key.push(ch);
        }
    }
    key
}

fn spaced_punctuation(ch: char) -> bool {
    matches!(
        ch,
        '-' | '/' | ',' | '.' | ':' | ';' | '!' | '?' | '&' | '+' | '='
    )
}

fn peel_decoration(title: &str) -> Option<&str> {
    if let Some(wrapped) = unwrapped(title) {
        return Some(wrapped);
    }
    // Emphasis can start or end on either side of an editorial quotation mark.
    if let Some(inner) = title.strip_prefix(['“', '„', '‟', '«', '‹', '¿', '¡']) {
        return Some(inner);
    }
    if let Some(inner) = title
        .strip_suffix("...")
        .or_else(|| title.strip_suffix(" -"))
    {
        return Some(inner);
    }
    let last = title.chars().next_back()?;
    // Ellipses and dashes can introduce an aside without being Unicode terminal punctuation.
    let terminal = CodePointSetData::new::<TerminalPunctuation>();
    (terminal.contains(last) || matches!(last, '…' | '–' | '—' | '―' | '”' | '»' | '›'))
        .then(|| &title[..title.len() - last.len_utf8()])
}

fn unwrapped(title: &str) -> Option<&str> {
    let open = title.chars().next()?;
    let rest = title.strip_prefix(open)?;
    // Quote orientation varies by locale. Brackets use Unicode's paired-bracket data.
    let quotes = match open {
        '"' | '＂' => "\"＂",
        '\'' | '＇' => "'＇",
        '<' | '＜' => ">＞",
        '“' | '‟' => "”",
        '‘' | '‛' => "’",
        '„' => "“”",
        '‚' => "‘’",
        '«' => "»",
        '»' => "«",
        '‹' => "›",
        '›' => "‹",
        _ => "",
    };
    if !quotes.is_empty() {
        return rest.strip_suffix(|ch| quotes.contains(ch));
    }
    let bracket = CodePointMapData::<BidiMirroringGlyph>::new().get(open);
    if bracket.paired_bracket_type != BidiPairedBracketType::Open {
        return None;
    }
    let close = bracket.mirroring_glyph?;
    let inner = rest.strip_suffix(close)?;
    let mut depth = 1;
    for ch in inner.chars() {
        if ch == open {
            depth += 1;
        } else if ch == close {
            depth -= 1;
            if depth == 0 {
                return None;
            }
        }
    }
    (depth == 1).then_some(inner)
}

#[cfg(test)]
mod tests {
    use super::unique_title;

    #[test]
    fn recognizes_editorial_punctuation_and_wrappers_across_locales() {
        let catalog = [("1", "Song")];
        for mention in [
            "Song,",
            "Song.",
            "Song:",
            "Song;",
            "Song!",
            "Song?",
            "Song…",
            "Song...",
            "Song —",
            "Song -",
            "Song،",
            "Song؛",
            "Song؟",
            "Song。",
            "Song、",
            "Song？！",
            "【「Song」】",
            "（Song）",
            "« Song » :",
            "‘Song;’",
            "„Song…“",
            "“Song! ”?",
            "“Song",
            "Song”",
            "¿Song?",
            "¡Song!",
        ] {
            assert_eq!(
                unique_title(mention, catalog.into_iter()),
                Some(catalog[0]),
                "{mention}"
            );
        }
    }

    #[test]
    fn compares_case_text_normalization_and_typography() {
        for (mention, title) in [
            ("CAFE\u{301}", "Café"),
            ("STRASSE", "Straße"),
            ("ΟΣ", "ος"),
            ("ＡＢＣ", "ABC"),
            ("Élan’s\u{202f}Song", "Élan's Song"),
            ("Rock\u{200b} & Roll", "Rock&Roll"),
            ("One — Two", "One-Two"),
            ("Part 1：The End", "Part 1: The End"),
            ("Wait…", "Wait..."),
            ("❤️", "❤"),
            ("u + me = ＜3", "u + me = <3"),
        ] {
            let candidate = ("1", title);
            assert_eq!(
                unique_title(mention, [candidate].into_iter()),
                Some(candidate),
                "{mention}"
            );
        }
    }

    #[test]
    fn preserves_title_punctuation_at_the_strongest_matching_tier() {
        let catalog = [
            ("1", "Song"),
            ("2", "Song!"),
            ("3", "song!"),
            ("4", "Song (Live)"),
        ];
        for (mention, expected) in [
            ("“Song!,”", Some(catalog[1])),
            ("¡Song!", Some(catalog[1])),
            ("Song (Live).", Some(catalog[3])),
            ("SONG!.", None),
            ("Song (Remastered)", None),
            ("A Song", None),
        ] {
            assert_eq!(
                unique_title(mention, catalog.into_iter()),
                expected,
                "{mention}"
            );
        }

        let punctuation_titles = [("1", "!!!"), ("2", "S.O.S."), ("3", "S.O.S")];
        assert_eq!(
            unique_title("!!!", punctuation_titles.into_iter()),
            Some(punctuation_titles[0])
        );
        assert_eq!(
            unique_title("S.O.S....", punctuation_titles.into_iter()),
            Some(punctuation_titles[1])
        );
    }

    #[test]
    fn keeps_meaningful_characters_and_rejects_near_matches() {
        for (mention, title) in [
            ("", ""),
            ("Song", "Songs"),
            ("Beyonce", "Beyoncé"),
            ("dont", "don't"),
            ("Love", "'Love"),
            ("A+B", "AB"),
            ("A / B", "A-B"),
            ("S.O.S.", "SOS"),
            ("(Song", "Song"),
            ("(Song) (Live)", "Song) (Live"),
            ("Cafe", "Сafe"),
            ("👩‍🎤", "👩🎤"),
        ] {
            assert_eq!(
                unique_title(mention, [("1", title)].into_iter()),
                None,
                "{mention}"
            );
        }
    }
}
