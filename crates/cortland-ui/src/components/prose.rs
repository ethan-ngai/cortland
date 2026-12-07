use crate::theme::CortlandTheme;
use gpui_kit::{
    base::{Spring, spring},
    *,
};
use html5ever::{QualName, local_name, namespace_url, ns, parse_fragment, tendril::TendrilSink};
use markup5ever_rcdom::{Handle, NodeData, RcDom};
use std::{ops::Range, rc::Rc, time::Duration};

const LINK_HOVER: Spring = Spring::new(Duration::from_millis(165)).with_damping(0.88);

#[derive(Clone, Copy, Default)]
struct Emphasis {
    bold: bool,
    italic: bool,
}

#[derive(Clone, Copy)]
pub(crate) enum Mention {
    Italic,
    Bold,
}

pub(crate) struct ProseLink {
    pub(crate) range: Range<usize>,
    pub(crate) label: String,
    pub(crate) playing: bool,
}

#[derive(Default)]
pub(crate) struct Prose {
    text: String,
    runs: Vec<(Range<usize>, Emphasis)>,
    mentions: Vec<(Range<usize>, Mention)>,
}

impl Prose {
    pub(crate) fn cached(
        id: impl Into<ElementId>,
        source: &str,
        window: &mut Window,
        cx: &mut App,
    ) -> Rc<Self> {
        let state = window.use_keyed_state(id, cx, |_, _| {
            (source.to_owned(), Rc::new(Self::parse(source)))
        });
        if state.read(cx).0 != source {
            state.update(cx, |cached, _| {
                *cached = (source.to_owned(), Rc::new(Self::parse(source)))
            });
        }
        state.read(cx).1.clone()
    }

    pub(crate) fn parse(source: &str) -> Self {
        let dom = parse_fragment(
            RcDom::default(),
            Default::default(),
            QualName::new(None, ns!(html), local_name!("div")),
            Vec::new(),
        )
        .one(source);
        let mut prose = Self::default();
        prose.append(&dom.document, Emphasis::default());
        prose.text.truncate(prose.text.trim_end().len());
        prose
    }

    fn append(&mut self, node: &Handle, mut emphasis: Emphasis) {
        let tag = match &node.data {
            NodeData::Text { contents } => {
                let start = self.text.len();
                self.text.push_str(&contents.borrow());
                self.runs.push((start..self.text.len(), emphasis));
                return;
            }
            NodeData::Document => "",
            NodeData::Element { name, .. } if name.ns == ns!(html) => name.local.as_ref(),
            _ => return,
        };
        if matches!(tag, "script" | "style" | "template") {
            return;
        }
        if tag == "br" {
            self.text.push('\n');
            return;
        }
        let block = matches!(tag, "p" | "div" | "li" | "blockquote");
        if block {
            self.block_break();
        }
        let mention = match tag {
            "i" | "em" => {
                emphasis.italic = true;
                Some(Mention::Italic)
            }
            "b" | "strong" => {
                emphasis.bold = true;
                Some(Mention::Bold)
            }
            _ => None,
        };
        let start = self.text.len();
        for child in node.children.borrow().iter() {
            self.append(child, emphasis);
        }
        if let Some(mention) = mention.filter(|_| self.text.len() > start) {
            self.mentions.push((start..self.text.len(), mention));
        }
        if block {
            self.block_break();
        }
    }

    fn block_break(&mut self) {
        if !self.text.is_empty() && !self.text.ends_with("\n\n") {
            if !self.text.ends_with('\n') {
                self.text.push('\n');
            }
            self.text.push('\n');
        }
    }

    pub(crate) fn text(&self) -> StyledText {
        self.styled(&[], &[])
    }

    pub(crate) fn links<T>(
        &self,
        mut resolve: impl FnMut(Mention, &str) -> Option<T>,
    ) -> Vec<(Range<usize>, T)> {
        let mut links: Vec<(Range<usize>, T)> = Vec::new();
        for (range, mention, text) in self.mentions() {
            if links
                .iter()
                .any(|(other, _)| range.start < other.end && other.start < range.end)
            {
                continue;
            }
            if let Some(target) = resolve(mention, text) {
                links.push((range, target));
            }
        }
        links.sort_by_key(|(range, _)| range.start);
        links
    }

    pub(crate) fn mentions(&self) -> impl Iterator<Item = (Range<usize>, Mention, &str)> {
        self.mentions.iter().filter_map(|(range, mention)| {
            let range = range.start..range.end.min(self.text.len());
            let text = self.text.get(range.clone())?;
            (!text.is_empty()).then_some((range, *mention, text))
        })
    }

    fn styled(&self, links: &[Range<usize>], styles: &[HighlightStyle]) -> StyledText {
        StyledText::new(self.text.clone()).with_highlights(self.highlights(links, styles))
    }

    fn highlights(
        &self,
        links: &[Range<usize>],
        styles: &[HighlightStyle],
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        self.runs
            .iter()
            .filter_map(|(range, emphasis)| {
                let end = range.end.min(self.text.len());
                if range.start >= end {
                    return None;
                }
                let mut style = links
                    .iter()
                    .position(|link| link.contains(&range.start))
                    .map_or_else(HighlightStyle::default, |index| styles[index]);
                style.font_weight = emphasis.bold.then_some(FontWeight::BOLD);
                style.font_style = emphasis.italic.then_some(FontStyle::Italic);
                (style != HighlightStyle::default()).then_some((range.start..end, style))
            })
            .collect()
    }

    pub(crate) fn render_links(
        &self,
        id: &'static str,
        links: Vec<ProseLink>,
        theme: CortlandTheme,
        activate: impl Fn(usize, &mut Window, &mut App) + 'static,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if links.is_empty() {
            return self.text().into_any_element();
        }

        let hovered =
            window.use_keyed_state((ElementId::from(id), "hover"), cx, |_, _| None::<usize>);
        let selected = *hovered.read(cx);
        let activate = Rc::new(activate);
        let mut ranges = Vec::with_capacity(links.len());
        let mut styles = Vec::with_capacity(links.len());
        let mut element = div().id(id).relative().on_hover({
            let hovered = hovered.clone();
            move |inside, _, cx| {
                if !inside && hovered.read(cx).is_some() {
                    hovered.update(cx, |hovered, cx| {
                        *hovered = None;
                        cx.notify();
                    });
                }
            }
        });
        let key = SharedString::from(id);
        for (
            index,
            ProseLink {
                range,
                label,
                playing,
            },
        ) in links.into_iter().enumerate()
        {
            let focus = window
                .use_keyed_state((key.clone(), index), cx, |_, cx| {
                    cx.focus_handle().tab_stop(true)
                })
                .read(cx)
                .clone();
            let focused = focus.is_focused(window);
            let t = spring(
                (key.clone(), index.to_string()),
                if selected == Some(index) || focused {
                    1.0_f32
                } else {
                    0.0
                },
                LINK_HOVER.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            let playing = spring(
                (key.clone(), format!("playing-{index}")),
                f32::from(playing),
                LINK_HOVER.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0.0, 1.0);
            styles.push(HighlightStyle {
                color: Some(theme.accent_text.blend(theme.text_primary.alpha(t * 0.30))),
                background_color: (focused || playing > 0.0).then_some(
                    theme
                        .accent_soft
                        .opacity(if focused { 1.0 } else { playing }),
                ),
                ..Default::default()
            });
            ranges.push(range);
            let activate = activate.clone();
            // The shaped text owns mouse hit testing. Each link has its own keyboard and accessibility target.
            element = element.child(
                div()
                    .id(index)
                    .absolute()
                    .size(px(1.))
                    .track_focus(&focus)
                    .role(Role::Link)
                    .aria_label(label)
                    .on_click(move |_, window, cx| activate(index, window, cx)),
            );
        }

        let text = self.styled(&ranges, &styles);
        let hover_ranges = ranges.clone();
        element
            .child(
                InteractiveText::new("inline-links", text)
                    .on_click(ranges, move |index, window, cx| activate(index, window, cx))
                    .on_hover(move |position, _, _, cx| {
                        let index = position.and_then(|position| {
                            hover_ranges
                                .iter()
                                .position(|range| range.contains(&position))
                        });
                        if *hovered.read(cx) != index {
                            hovered.update(cx, |hovered, _| *hovered = index);
                        }
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{Mention, Prose};
    use gpui_kit::{FontStyle, FontWeight};

    #[test]
    fn keeps_decoded_text_emphasis_and_title_ranges_aligned() {
        let prose = Prose::parse(
            "<p><i>For <span>Élise &amp; Co.</span></i><br><b>‘<em>Track</em>’</b></p>\
             <p>Second paragraph<script>hidden</script></p>",
        );
        assert_eq!(prose.text, "For Élise & Co.\n‘Track’\n\nSecond paragraph");

        let links = prose.links(|kind, text| match (kind, text) {
            (Mention::Italic, "For Élise & Co.") => Some("album"),
            (Mention::Bold, "‘Track’") => Some("track"),
            _ => None,
        });
        assert_eq!(links.len(), 2);
        assert_eq!(
            (&prose.text[links[0].0.clone()], links[0].1),
            ("For Élise & Co.", "album")
        );
        assert_eq!(
            (&prose.text[links[1].0.clone()], links[1].1),
            ("‘Track’", "track")
        );

        let highlights = prose.highlights(&[], &[]);
        assert!(highlights.iter().any(|(range, style)| {
            &prose.text[range.clone()] == "Track"
                && style.font_style == Some(FontStyle::Italic)
                && style.font_weight == Some(FontWeight::BOLD)
        }));
    }
}
