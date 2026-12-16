//! The probe never needs a subscriber token, even to invalidate an old result.
pub(crate) mod upload;
use std::cell::Cell;

#[derive(Default)]
pub(crate) struct Grant {
    changing: Cell<bool>,
    generation: Cell<u64>,
}

impl Grant {
    pub fn begin_change(&self) {
        self.changing.set(true);
        self.changed();
    }

    pub fn finish_change(&self) -> u64 {
        self.changing.set(false);
        self.generation.get()
    }

    /// MusicKit also sends events during authorize and unauthorize. Let the
    /// pending action settle before offering another button in that case.
    pub fn changed(&self) -> bool {
        self.generation.update(|n| n.wrapping_add(1));
        !self.changing.get()
    }

    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    pub fn current(&self, generation: u64) -> bool {
        !self.changing.get() && self.generation.get() == generation
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Check {
    Storefront,
    Library,
}

impl Check {
    pub fn path(self) -> &'static str {
        match self {
            Self::Storefront => "/v1/me/storefront",
            Self::Library => "/v1/me/library/songs?limit=1",
        }
    }

    pub fn accepts(self, count: u32, kind: &str, id: &str) -> bool {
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
    fn grant_replacement_invalidates_in_flight_results() {
        let grant = Grant::default();
        grant.begin_change();
        assert!(!grant.changed());
        let first = grant.finish_change();
        assert!(grant.current(first));
        assert!(grant.changed());
        assert!(!grant.current(first));
        grant.begin_change();
        assert!(!grant.changed());
        let second = grant.finish_change();
        assert!(grant.current(second));
        assert!(!grant.current(first));
    }

    #[test]
    fn disconnect_without_sdk_event_invalidates_pending_check() {
        let grant = Grant::default();
        let before = grant.generation();
        grant.begin_change();
        grant.finish_change();
        assert!(!grant.current(before));
    }

    #[test]
    fn only_the_library_can_be_empty() {
        assert_eq!(Check::Storefront.path(), "/v1/me/storefront");
        assert!(Check::Library.path().ends_with("?limit=1"));
        assert!(Check::Storefront.accepts(1, "storefronts", "gb"));
        assert!(!Check::Storefront.accepts(0, "", ""));
        assert!(!Check::Storefront.accepts(1, "storefronts", "12"));
        assert!(!Check::Storefront.accepts(1, "songs", "us"));
        assert!(Check::Library.accepts(0, "", ""));
        assert!(Check::Library.accepts(1, "library-songs", "i.test"));
        assert!(!Check::Library.accepts(1, "library-songs", " "));
        assert!(!Check::Library.accepts(1, "songs", "42"));
        assert!(!Check::Library.accepts(2, "library-songs", "i.test"));
    }
}
