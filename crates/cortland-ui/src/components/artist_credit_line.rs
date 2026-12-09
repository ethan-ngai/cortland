use super::destination_link::{DestinationLinkAction, destination_link_with_focus};
use crate::{app::CortlandApp, theme::CortlandTheme};
use cortland_core::Track;
use gpui_kit::{prelude::FluentBuilder as _, *};
use std::rc::Rc;

#[derive(Clone, PartialEq, Eq)]
pub(crate) struct ArtistCreditLine(Vec<(String, Option<ArtistDestination>)>);

#[derive(Clone, PartialEq, Eq)]
struct ArtistDestination {
    id: Option<String>,
    name: String,
}

impl ArtistCreditLine {
    pub(crate) fn plain(text: impl Into<String>) -> Self {
        Self(vec![(text.into(), None)])
    }

    pub(crate) fn for_track(app: &CortlandApp, track: &Track) -> Self {
        let text = &track.artist;
        let cached = app.cached_track_artist_credits(track);
        let credits = track.artist_credits.iter().chain(cached);
        if credits.clone().next().is_none() {
            return Self(vec![(
                text.clone(),
                app.track_artist_name_target(text)
                    .map(|id| ArtistDestination {
                        id,
                        name: text.clone(),
                    }),
            )]);
        }

        let named = credits.filter_map(|credit| {
            let name = if credit.name.is_empty() {
                app.library().artist(&credit.id)?.name.as_str()
            } else {
                &credit.name
            };
            Some((name, credit.id.as_str()))
        });
        Self::with_credits(text, named)
    }

    fn with_credits<'a>(text: &str, credits: impl Iterator<Item = (&'a str, &'a str)>) -> Self {
        let folded = text.to_ascii_lowercase();
        let mut matches = Vec::new();
        for (name, id) in credits.filter(|(name, _)| !name.is_empty()) {
            for (start, matched) in folded.match_indices(&name.to_ascii_lowercase()) {
                let end = start + matched.len();
                if credit_boundary(&folded[..start], true) && credit_boundary(&folded[end..], false)
                {
                    matches.push((start..end, id));
                }
            }
        }
        matches
            .sort_unstable_by_key(|(range, id)| (range.start, std::cmp::Reverse(range.end), *id));
        matches.dedup();

        let mut pieces = Vec::new();
        let mut cursor = 0;
        let mut matches = matches.into_iter().peekable();
        while let Some((range, id)) = matches.next() {
            if range.start < cursor {
                continue;
            }
            // Equal names with different IDs are ambiguous. Reserve the whole name so shorter matches cannot claim it.
            let ambiguous = matches.next_if(|(other, _)| *other == range).is_some();
            if cursor < range.start {
                pieces.push((text[cursor..range.start].to_owned(), None));
            }
            cursor = range.end;
            let display = text[range].to_owned();
            pieces.push((
                display.clone(),
                (!ambiguous).then(|| ArtistDestination {
                    id: Some(id.to_owned()),
                    name: display,
                }),
            ));
        }
        if cursor < text.len() {
            pieces.push((text[cursor..].to_owned(), None));
        }
        Self(pieces)
    }

    pub(crate) fn link_count(&self) -> usize {
        self.0.iter().filter(|(_, target)| target.is_some()).count()
    }

    pub(crate) fn render(
        &self,
        key: &str,
        active_app: Option<&WeakEntity<CortlandApp>>,
        focus: &[FocusHandle],
        theme: &CortlandTheme,
        window: &mut Window,
        cx: &mut App,
    ) -> Div {
        let mut next_focus = focus.iter();
        let mut row = div().flex().min_w_0().max_w_full().overflow_hidden();
        for (index, (text, target)) in self.0.iter().enumerate() {
            let content = div().min_w_0().truncate().child(text.clone());
            if let Some((target, app)) = target.as_ref().zip(active_app) {
                let app = app.clone();
                let ArtistDestination { id, name } = target.clone();
                let label = format!("Open artist {name}");
                let action: DestinationLinkAction = Rc::new(move |_, _, cx| {
                    let _ = app.update(cx, |app, cx| {
                        app.open_artist_credit(id.as_deref(), &name, cx)
                    });
                });
                row = row.child(destination_link_with_focus(
                    SharedString::from(format!("{key}-{index}")),
                    content,
                    Some((action, label)),
                    next_focus.next(),
                    theme,
                    window,
                    cx,
                ));
            } else {
                row = row.child(content.when(self.0.len() > 1, |content| content.flex_none()));
            }
        }
        row
    }
}

fn credit_boundary(outside: &str, before: bool) -> bool {
    let tail = outside.trim();
    let edge = if before {
        tail.chars().next_back()
    } else {
        tail.chars().next()
    };
    edge.is_none_or(|edge| matches!(edge, ',' | '&' | '/' | ';' | '+' | '×' | '(' | ')'))
        || if before {
            [" feat.", " featuring", " with", " and", " x"]
                .iter()
                .any(|separator| tail.ends_with(separator))
        } else {
            ["feat. ", "featuring ", "with ", "and ", "x "]
                .iter()
                .any(|separator| tail.starts_with(separator))
        }
}

#[cfg(test)]
mod tests {
    use super::ArtistCreditLine;

    #[test]
    fn artist_credits_keep_display_punctuation_and_link_known_names() {
        let text = "Earth, Wind & Fire, Guest & Unknown";
        let line = ArtistCreditLine::with_credits(
            text,
            [
                ("Earth", "other"),
                ("Earth, Wind & Fire", "band"),
                ("guest", "guest"),
            ]
            .into_iter(),
        );
        assert_eq!(
            line.0
                .iter()
                .map(|(part, _)| part.as_str())
                .collect::<String>(),
            text
        );
        let links: Vec<_> = line
            .0
            .iter()
            .filter_map(|(_, link)| link.as_ref()?.id.as_deref())
            .collect();
        assert_eq!(links, ["band", "guest"]);
    }

    #[test]
    fn ambiguous_and_embedded_names_do_not_link() {
        let line = ArtistCreditLine::with_credits(
            "Guest Band & Guest",
            [("Guest", "one"), ("Guest", "two"), ("Band", "band")].into_iter(),
        );
        assert_eq!(line.link_count(), 0);
    }
}
