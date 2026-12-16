/// Validation shared by native sessions and the MusicKit browser probe.
/// Either check can fail independently. Only a library may have no rows.
#[derive(Clone, Copy)]
pub enum MusicAccessCheck {
    Storefront,
    Library,
}

impl MusicAccessCheck {
    /// A fixed public query. Never include cookies, personal search terms or a user token.
    pub const DEVELOPER_URL: &'static str =
        "https://api.music.apple.com/v1/catalog/us/search?types=songs&term=music&limit=1";

    pub fn path(self) -> &'static str {
        match self {
            Self::Storefront => "/v1/me/storefront",
            Self::Library => "/v1/me/library/songs?limit=1",
        }
    }

    pub fn accepts(self, count: usize, kind: &str, id: &str) -> bool {
        match self {
            Self::Storefront => {
                count == 1
                    && kind == "storefronts"
                    && id.len() == 2
                    && id.bytes().all(|b| b.is_ascii_alphabetic())
            }
            Self::Library => {
                count == 0 || (count == 1 && kind == "library-songs" && !id.trim().is_empty())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_library_can_be_empty() {
        assert_eq!(MusicAccessCheck::Storefront.path(), "/v1/me/storefront");
        assert!(MusicAccessCheck::Library.path().ends_with("?limit=1"));
        assert!(MusicAccessCheck::Storefront.accepts(1, "storefronts", "gb"));
        assert!(!MusicAccessCheck::Storefront.accepts(0, "", ""));
        assert!(!MusicAccessCheck::Storefront.accepts(1, "storefronts", "12"));
        assert!(!MusicAccessCheck::Storefront.accepts(1, "songs", "us"));
        assert!(MusicAccessCheck::Library.accepts(0, "", ""));
        assert!(MusicAccessCheck::Library.accepts(1, "library-songs", "i.test"));
        assert!(!MusicAccessCheck::Library.accepts(1, "library-songs", " "));
        assert!(!MusicAccessCheck::Library.accepts(1, "songs", "42"));
        assert!(!MusicAccessCheck::Library.accepts(2, "library-songs", "i.test"));
    }
}
