//! Keep a timed reading under its source glyphs, even across line breaks.
use super::{LyricLine, Range, Rc, group_segment_words, syllabic_script};

pub(super) const SIZE: f32 = 0.48;
pub(super) const HEIGHT: f32 = 0.52;

pub(super) struct Pair {
    pub lead: Range<usize>,
    pub reading: Range<usize>,
    pub width: f32,
    pub gap: f32,
}

pub(super) type Rows = Rc<[Vec<Pair>]>;

pub(super) fn wrap(
    line: &LyricLine,
    max_width: f32,
    size: f32,
    measure: impl Fn(&str, &str) -> f32,
) -> Option<Rows> {
    let rom = line.romanization.as_ref()?;
    if line.spans.is_empty() || line.spans.len() != rom.spans.len() || !syllabic_script(&line.text)
    {
        return None;
    }
    // Avoid breaking Latin words or guessing at unmatched backing vocals.
    let words = group_segment_words(&line.text, 0, &line.spans);
    if words.len() != rom.spans.len() {
        return None;
    }
    let mut rows = Vec::new();
    let mut row = Vec::new();
    let mut width = 0.;
    let mut lead_end = 0;
    let mut reading_end = 0;
    for (word, reading) in words.into_iter().zip(&rom.spans) {
        let lead = word.visual_range;
        let range = reading.range.clone();
        if word.start != reading.start
            || word.end != reading.end
            || !line.text.get(lead_end..lead.start)?.trim().is_empty()
            || !rom.text.get(reading_end..range.start)?.trim().is_empty()
        {
            return None;
        }
        let cell = measure(&line.text[lead.clone()], rom.text.get(range.clone())?);
        if cell > max_width {
            return None;
        }
        let mut gap = if lead.start > lead_end {
            size * 0.32
        } else {
            size * 0.09
        };
        if width + gap + cell > max_width && !row.is_empty() {
            rows.push(std::mem::take(&mut row));
            width = 0.;
        }
        if row.is_empty() {
            gap = 0.;
        }
        width += gap + cell;
        lead_end = lead.end;
        reading_end = range.end;
        row.push(Pair {
            lead,
            reading: range,
            width: cell,
            gap,
        });
    }
    if !line.text[lead_end..].trim().is_empty() || !rom.text[reading_end..].trim().is_empty() {
        return None;
    }
    rows.push(row);
    Some(rows.into())
}

#[cfg(test)]
mod tests {
    use super::wrap;
    use cortland_core::{LyricLine, LyricSpan, LyricSubLine};
    use std::time::Duration;

    #[test]
    fn wraps_as_pairs_and_falls_back_without_losing_text() {
        let span = |range, secs| LyricSpan {
            range,
            start: Duration::from_secs(secs),
            end: Duration::from_secs(secs + 1),
        };
        let mut line = super::super::tests::sample_line(0, 3000, "今天我");
        line.spans = vec![span(0..3, 0), span(3..6, 1), span(6..9, 2)];
        line.romanization = Some(LyricSubLine {
            text: "gam tin ngo".into(),
            start: None,
            end: None,
            spans: vec![span(0..3, 0), span(4..7, 1), span(8..11, 2)],
        });
        let layout = |line: &LyricLine| wrap(line, 44., 20., |_, _| 20.);
        let rows = layout(&line).unwrap();
        assert_eq!(rows.len(), 2);
        let last = &rows[1][0];
        assert_eq!(&line.text[last.lead.clone()], "我");
        assert_eq!(
            &line.romanization.as_ref().unwrap().text[last.reading.clone()],
            "ngo"
        );
        assert_eq!(last.gap, 0.);
        line.romanization.as_mut().unwrap().text.push('!');
        assert!(layout(&line).is_none());
        line.romanization.as_mut().unwrap().text.pop();
        line.spans[1].end += Duration::from_millis(50);
        assert!(layout(&line).is_none());
    }
}
