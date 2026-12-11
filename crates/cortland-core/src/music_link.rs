use url::Url;

/// Only catalog identifiers cross the storefront boundary. Never fetch a pasted URL.
#[derive(Debug, PartialEq, Eq)]
pub enum MusicLink {
    Album { id: String, song: Option<String> },
    Artist(String),
    Playlist(String),
    Song(String),
}

impl MusicLink {
    pub fn parse(input: &str) -> Option<Self> {
        let url = Url::parse(input.trim()).ok()?;
        if url.scheme() != "https"
            || url.host_str()? != "music.apple.com"
            || url.port().is_some()
            || !url.username().is_empty()
            || url.password().is_some()
        {
            return None;
        }
        let path = url.path().trim_matches('/').split('/').collect::<Vec<_>>();
        let path = match path.as_slice() {
            [country, tail @ ..]
                if country.len() == 2 && country.bytes().all(|b| b.is_ascii_alphabetic()) =>
            {
                tail
            }
            other => other,
        };
        let (&kind, &id) = match path {
            [kind, id] | [kind, _, id] => (kind, id),
            _ => return None,
        };
        let numeric = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
        match kind {
            "album" if numeric(id) => Some(Self::Album {
                id: id.into(),
                song: url
                    .query_pairs()
                    .find(|(key, value)| key == "i" && numeric(value))
                    .map(|(_, value)| value.into_owned()),
            }),
            "artist" if numeric(id) => Some(Self::Artist(id.into())),
            "song" if numeric(id) => Some(Self::Song(id.into())),
            "playlist"
                if id.strip_prefix("pl.").is_some_and(|tail| {
                    !tail.is_empty()
                        && tail
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
                }) =>
            {
                Some(Self::Playlist(id.into()))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_public_links_without_tracking_data() {
        assert_eq!(
            MusicLink::parse(" https://music.apple.com/gb/album/some-name/123?ls=1&i=456#x "),
            Some(MusicLink::Album {
                id: "123".into(),
                song: Some("456".into())
            })
        );
        assert_eq!(
            MusicLink::parse("https://music.apple.com/artist/12/"),
            Some(MusicLink::Artist("12".into()))
        );
        assert_eq!(
            MusicLink::parse("https://music.apple.com/jp/song/曲/42"),
            Some(MusicLink::Song("42".into()))
        );
        assert_eq!(
            MusicLink::parse("https://music.apple.com/us/playlist/mix/pl.u-abc_1"),
            Some(MusicLink::Playlist("pl.u-abc_1".into()))
        );
    }

    #[test]
    fn rejects_other_origins_and_ambiguous_paths() {
        for input in [
            "ordinary text",
            "https://music.apple.com.example.org/song/12",
            "https://user@music.apple.com/song/123",
            "https://music.apple.com/us/album/12%2F34",
            "https://music.apple.com/us/playlist/pl.",
            "https://music.apple.com/us/library/playlist/p.123",
        ] {
            assert_eq!(MusicLink::parse(input), None);
        }
    }
}
