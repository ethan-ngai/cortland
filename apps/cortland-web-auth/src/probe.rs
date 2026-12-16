//! The probe never needs a subscriber token, even to invalidate an old result.
pub(crate) mod upload;
use std::cell::Cell;

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Connecting,
    Disconnecting,
    // Allow a late SDK notification from the popup, without automatically
    // checking an unrelated grant long after the sign-in attempt ended.
    Returning {
        until_ms: f64,
    },
    Queued,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Action {
    Ignore,
    ShowStatus,
    Verify(u64),
}

#[derive(Default)]
pub(crate) struct Grant {
    phase: Cell<Phase>,
    generation: Cell<u64>,
}

impl Grant {
    fn advance(&self) -> u64 {
        self.generation.update(|n| n.wrapping_add(1));
        self.generation()
    }

    pub fn begin_change(&self, disconnect: bool) -> u64 {
        self.phase.set(if disconnect {
            Phase::Disconnecting
        } else {
            Phase::Connecting
        });
        self.advance()
    }

    fn queue(&self) -> Action {
        self.phase.set(Phase::Queued);
        Action::Verify(self.advance())
    }

    // The popup promise and MusicKit events can arrive in either order.
    // Only the first positive result owns this attempt.
    pub fn settled(&self, attempt: u64, authorized: Option<bool>, now_ms: f64) -> Action {
        if attempt != self.generation() {
            return Action::Ignore;
        }
        match (self.phase.get(), authorized) {
            (Phase::Connecting, Some(true)) => return self.queue(),
            (Phase::Connecting, Some(false)) => self.phase.set(Phase::Returning {
                until_ms: now_ms + 5000.0,
            }),
            _ => self.phase.set(Phase::Idle),
        }
        Action::ShowStatus
    }

    pub fn changed(&self, authorized: Option<bool>, now_ms: f64) -> Action {
        match self.phase.get() {
            Phase::Disconnecting => return Action::Ignore,
            Phase::Connecting if authorized != Some(true) => return Action::Ignore,
            Phase::Connecting => return self.queue(),
            Phase::Returning { until_ms } if authorized == Some(true) && now_ms <= until_ms => {
                return self.queue();
            }
            // Coalesce synchronous status and token events before the first request.
            Phase::Queued if authorized == Some(true) => return Action::Ignore,
            _ => {}
        }
        self.advance();
        self.phase.set(Phase::Idle);
        Action::ShowStatus
    }

    pub fn start_check(&self, generation: u64) -> bool {
        if self.generation() != generation || !matches!(self.phase.get(), Phase::Queued) {
            return false;
        }
        self.phase.set(Phase::Idle);
        true
    }

    pub fn generation(&self) -> u64 {
        self.generation.get()
    }

    pub fn current(&self, generation: u64) -> bool {
        matches!(self.phase.get(), Phase::Idle) && self.generation.get() == generation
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
    fn event_before_popup_completion_starts_only_one_check() {
        let grant = Grant::default();
        let attempt = grant.begin_change(false);
        assert_eq!(grant.changed(Some(false), 0.), Action::Ignore);
        let Action::Verify(check) = grant.changed(Some(true), 1.) else {
            panic!()
        };
        assert_eq!(grant.changed(Some(true), 2.), Action::Ignore);
        assert!(grant.start_check(check));
        assert!(!grant.start_check(check));
        assert_eq!(grant.settled(attempt, Some(false), 3.), Action::Ignore);
        assert!(grant.current(check));
        assert_eq!(grant.changed(Some(true), 4.), Action::ShowStatus);
        assert!(!grant.current(check));
    }

    #[test]
    fn only_a_recent_return_can_resume_verification() {
        let grant = Grant::default();
        for delay in [100., 60_000.] {
            let attempt = grant.begin_change(false);
            assert_eq!(grant.settled(attempt, Some(false), 10.), Action::ShowStatus);
            let action = grant.changed(Some(true), 10. + delay);
            assert_eq!(matches!(action, Action::Verify(_)), delay == 100.);
        }
    }

    #[test]
    fn revocation_cancels_queued_verification() {
        let grant = Grant::default();
        let attempt = grant.begin_change(false);
        let Action::Verify(check) = grant.settled(attempt, Some(true), 0.) else {
            panic!()
        };
        assert_eq!(grant.changed(Some(false), 1.), Action::ShowStatus);
        assert!(!grant.start_check(check));
    }

    #[test]
    fn disconnect_invalidates_pending_check_and_old_popup() {
        let grant = Grant::default();
        let attempt = grant.begin_change(false);
        let Action::Verify(check) = grant.changed(Some(true), 0.) else {
            panic!()
        };
        assert!(grant.start_check(check));
        let disconnect = grant.begin_change(true);
        assert!(!grant.current(check));
        assert_eq!(grant.changed(Some(true), 1.), Action::Ignore);
        assert_eq!(
            grant.settled(disconnect, Some(false), 2.),
            Action::ShowStatus
        );
        assert_eq!(grant.settled(attempt, Some(true), 3.), Action::Ignore);
        assert!(!grant.current(check));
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
