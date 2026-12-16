//! A lead, duet line, or background part owns its text and supporting rows.
use super::*;
use cortland_core::LyricSubLine;

#[derive(Clone, Copy)]
pub(super) struct Voice<'a> {
    pub text: &'a str,
    pub spans: &'a [LyricSpan],
    pub romanization: Option<&'a LyricSubLine>,
    pub translation: Option<&'a str>,
    pub backing: bool,
}

pub(super) fn voices(line: &LyricLine) -> impl Iterator<Item = Voice<'_>> {
    std::iter::once(Voice {
        text: &line.text,
        spans: &line.spans,
        romanization: line.romanization.as_ref(),
        translation: line.translation.as_deref(),
        backing: false,
    })
    .chain(line.background.iter().map(|bg| Voice {
        text: &bg.vocal.text,
        spans: &bg.vocal.spans,
        romanization: bg.romanization.as_ref(),
        translation: bg.translation.as_deref(),
        backing: true,
    }))
}

#[derive(Clone, Copy)]
pub(super) enum Part {
    Vocal,
    Reading,
    Translation,
    PairedReading,
}

impl Voice<'_> {
    pub fn size(self, part: Part) -> f32 {
        match part {
            Part::Vocal => {
                if self.backing {
                    0.68
                } else {
                    1.
                }
            }
            Part::Reading => {
                if self.backing {
                    0.42
                } else {
                    0.60
                }
            }
            Part::Translation => {
                if self.backing {
                    0.42
                } else {
                    0.58
                }
            }
            Part::PairedReading => {
                if self.backing {
                    0.38
                } else {
                    pronunciation::SIZE
                }
            }
        }
    }
    fn height(self, part: Part) -> f32 {
        match part {
            Part::Vocal => {
                if self.backing {
                    0.72
                } else {
                    1.
                }
            }
            Part::Reading => {
                if self.backing {
                    0.48
                } else {
                    0.66
                }
            }
            Part::Translation => {
                if self.backing {
                    0.48
                } else {
                    0.64
                }
            }
            Part::PairedReading => {
                if self.backing {
                    0.42
                } else {
                    pronunciation::HEIGHT
                }
            }
        }
    }
}

#[derive(Default)]
pub(super) struct Layout {
    paired: Option<pronunciation::Rows>,
    vocal: Option<LyricWrapRanges>,
    reading: Option<LyricWrapRanges>,
    translation: Option<LyricWrapRanges>,
}

#[cfg(test)]
impl Layout {
    pub(super) fn paired_for_test(paired: pronunciation::Rows) -> Self {
        Self {
            paired: Some(paired),
            ..Default::default()
        }
    }
}

pub(super) type WrappedLyricRow = Rc<[Layout]>;

pub(super) fn wrap(
    line: &LyricLine,
    show: bool,
    width: Pixels,
    size: f32,
    font: &Font,
    sub: &Font,
    window: &Window,
) -> WrappedLyricRow {
    voices(line)
        .map(|voice| {
            let main = if voice.backing { sub } else { font };
            let wrap_text = |text: &str, part: Part, face: &Font| {
                (!text.is_empty()).then(|| {
                    wrap_lyric_lines(text, width, px(size * voice.size(part)), face, window)
                })
            };
            let paired = if show {
                pronunciation::wrap(
                    voice,
                    width.into(),
                    size * voice.size(Part::Vocal),
                    |lead, reading| {
                        let measure = |text: &str, part: Part, font: &Font| {
                            let size = size * voice.size(part);
                            f32::from(
                                window
                                    .text_system()
                                    .shape_line(
                                        text.to_owned().into(),
                                        px(size),
                                        &[TextRun {
                                            len: text.len(),
                                            font: font.clone(),
                                            ..Default::default()
                                        }],
                                        None,
                                    )
                                    .width,
                            )
                        };
                        measure(lead, Part::Vocal, main).max(measure(
                            reading,
                            Part::PairedReading,
                            sub,
                        ))
                    },
                )
            } else {
                None
            };
            Layout {
                vocal: if paired.is_none() {
                    wrap_text(voice.text, Part::Vocal, main)
                } else {
                    None
                },
                reading: voice
                    .romanization
                    .filter(|_| show && paired.is_none())
                    .and_then(|r| wrap_text(&r.text, Part::Reading, sub)),
                translation: voice
                    .translation
                    .filter(|_| show)
                    .and_then(|t| wrap_text(t, Part::Translation, sub)),
                paired,
            }
        })
        .collect()
}

pub(super) fn heights(
    line: &LyricLine,
    layouts: &[Layout],
    slot: f32,
    visible: f32,
    device: impl Fn(f32) -> f32,
    sweep: bool,
) -> (f32, f32) {
    let mut logical = 0.;
    let mut pixels = 0.;
    for (voice, layout) in voices(line).zip(layouts) {
        let mut reserve =
            |part: Part, gap: f32, text: &str, ranges: Option<&LyricWrapRanges>, timed: bool| {
                if logical > 0. {
                    logical += gap;
                    pixels += device(gap);
                }
                let h = voice.height(part);
                logical += slot * h * ranges.map_or(1, |s| s.len()) as f32;
                let row = device(visible * h);
                pixels += match ranges {
                    None => row,
                    Some(r) if timed && sweep => row * r.len() as f32,
                    Some(r) => r
                        .iter()
                        .map(|s| (text[s.clone()].split('\n').count() as f32 * row).ceil())
                        .sum(),
                };
            };
        let gap = if voice.backing { 4. } else { 0. };
        if let Some(pairs) = &layout.paired {
            for (i, row) in pairs.iter().enumerate() {
                reserve(Part::Vocal, if i == 0 { gap } else { 0. }, "", None, true);
                if row.iter().any(|cell| cell.reading.is_some()) {
                    reserve(Part::PairedReading, 0., "", None, true);
                }
            }
        }
        if let Some(r) = &layout.vocal {
            reserve(
                Part::Vocal,
                gap,
                voice.text,
                Some(r),
                !voice.spans.is_empty(),
            );
        }
        if let Some((r, rom)) = layout.reading.as_ref().zip(voice.romanization) {
            reserve(Part::Reading, 4., &rom.text, Some(r), !rom.spans.is_empty());
        }
        if let Some((r, tr)) = layout.translation.as_ref().zip(voice.translation) {
            reserve(Part::Translation, 3., tr, Some(r), false);
        }
    }
    (logical, pixels)
}

#[allow(clippy::too_many_arguments)]
pub(super) fn render(
    line: &LyricLine,
    layouts: &[Layout],
    size: f32,
    height: f32,
    font: &Font,
    sub: &Font,
    align: TextAlign,
    ink: Hsla,
    alpha: f32,
    dim: f32,
    bright: f32,
    sweep: bool,
    lift: f32,
    playhead: Duration,
    reduce_motion: bool,
) -> Vec<AnyElement> {
    let mut rows = Vec::new();
    for (voice, layout) in voices(line).zip(layouts) {
        let segment = |part: Part, range: Range<usize>, paired: bool| {
            let (text, spans, face, opacity, low, high, rise) = match part {
                Part::Vocal if voice.backing => {
                    (voice.text, voice.spans, sub, 0.84, 0.85, 0.86, 0.65)
                }
                Part::Vocal => (voice.text, voice.spans, font, 1., 1., 1., 1.),
                Part::Reading | Part::PairedReading => {
                    let rom = voice.romanization.unwrap();
                    (
                        rom.text.as_str(),
                        rom.spans.as_slice(),
                        sub,
                        0.78,
                        0.80,
                        0.82,
                        0.,
                    )
                }
                Part::Translation => (voice.translation.unwrap(), &[][..], sub, 0.72, 0., 0., 0.),
            };
            let size = size * voice.size(part);
            let height = height * voice.height(part);
            let align = if paired { TextAlign::Center } else { align };
            if sweep && !spans.is_empty() {
                return render_swept_segment(
                    text,
                    range,
                    spans,
                    playhead,
                    size,
                    height,
                    face,
                    align,
                    ink,
                    dim * low,
                    bright * high,
                    lift,
                    rise,
                    reduce_motion,
                );
            }
            let text = &text[range];
            let color = ink.alpha((alpha * opacity).max(0.12));

            div()
                .w_full()
                .font(face.clone())
                .text_size(px(size))
                .line_height(px(height))
                .text_color(color)
                .when(paired, |el| el.text_center())
                .whitespace_nowrap()
                .child(StyledText::new(text.to_owned()))
                .into_any_element()
        };
        let gap = if voice.backing && !rows.is_empty() {
            4.
        } else {
            0.
        };
        if let Some(pairs) = &layout.paired {
            for (index, row) in pairs.iter().enumerate() {
                let strip = div()
                    .flex()
                    .items_start()
                    .w_full()
                    .flex_none()
                    .when(index == 0, |el| el.pt(px(gap)))
                    .when(align == TextAlign::Center, |el| el.justify_center())
                    .when(align == TextAlign::Right, |el| el.justify_end())
                    .children(row.iter().map(|cell| {
                        div()
                            .flex_none()
                            .flex()
                            .flex_col()
                            .ml(px(cell.gap))
                            .w(px(cell.width))
                            .child(segment(Part::Vocal, cell.lead.clone(), true))
                            .when_some(cell.reading.clone(), |el, r| {
                                el.child(segment(Part::PairedReading, r, true))
                            })
                    }));
                rows.push(strip.into_any_element());
            }
        }
        for (part, ranges, padding) in [
            (Part::Vocal, &layout.vocal, gap),
            (Part::Reading, &layout.reading, 4.),
            (Part::Translation, &layout.translation, 3.),
        ] {
            if let Some(ranges) = ranges {
                rows.push(
                    div()
                        .flex()
                        .flex_col()
                        .w_full()
                        .when(!rows.is_empty(), |el| el.pt(px(padding)))
                        .children(ranges.iter().cloned().map(|r| segment(part, r, false)))
                        .into_any_element(),
                );
            }
        }
    }
    rows
}
