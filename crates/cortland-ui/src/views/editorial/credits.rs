use super::title_match::parenthetical_parts;
use cortland_core::Collection;

pub(super) fn collaborator_names(album: &Collection) -> impl Iterator<Item = &str> + Clone {
    featured_in_title(&album.title)
        .chain(album.tracks.iter().flat_map(|track| {
            let display = track.artist.trim();
            // A complete, identified display name can itself contain a separator.
            let display_is_credited = album
                .artist_credits
                .iter()
                .any(|credit| credit.name.eq_ignore_ascii_case(display));
            let (lead, featured) = inline_feature(display, true).unwrap_or((display, ""));
            track
                .writers
                .iter()
                .map(String::as_str)
                .chain((!display_is_credited).then_some(lead))
                .chain(std::iter::once(featured))
                .chain(featured_in_title(display))
                .chain(featured_in_title(&track.title))
        }))
        .flat_map(credit_names)
}

fn featured_in_title(title: &str) -> impl Iterator<Item = &str> + Clone {
    let groups = parenthetical_parts(title)
        .into_iter()
        .flatten()
        .filter_map(|(part, grouped)| {
            if !grouped {
                return None;
            }
            let inner = part
                .trim()
                .strip_prefix(['(', '[', '（', '［'])?
                .strip_suffix([')', ']', '）', '］'])?;
            feature_credit(inner, true)
        });
    groups.chain(inline_feature(title, false).map(|(_, featured)| featured))
}

fn inline_feature(text: &str, allow_with: bool) -> Option<(&str, &str)> {
    text.match_indices(char::is_whitespace).find_map(|(i, _)| {
        feature_credit(&text[i..], allow_with).map(|featured| (&text[..i], featured))
    })
}

fn feature_credit(text: &str, allow_with: bool) -> Option<&str> {
    let text = text.trim_start();
    let boundary = text.find(|ch: char| ch == '.' || ch.is_whitespace())?;
    let (role, names) = text.split_at(boundary);
    let names = names.strip_prefix('.').unwrap_or(names).trim();
    let is_feature = ["feat", "ft", "featuring"]
        .iter()
        .any(|feature| role.eq_ignore_ascii_case(feature))
        || (allow_with && role.eq_ignore_ascii_case("with"));
    (is_feature && !names.is_empty()).then_some(names)
}

fn credit_names(credit: &str) -> impl Iterator<Item = &str> + Clone {
    let comma_or_semicolon = credit.split([',', ';']);
    // Keep the full name and intermediate groups for artists such as Tyler, The Creator.
    std::iter::once(credit)
        .chain(credit.split(" & "))
        .chain(comma_or_semicolon.clone())
        .chain(
            comma_or_semicolon
                .clone()
                .skip(1)
                .filter_map(|name| name.trim_start().strip_prefix("and ")),
        )
        .chain(comma_or_semicolon.flat_map(|name| name.split(" & ")))
        .map(str::trim)
        .filter(|name| !name.is_empty())
}
