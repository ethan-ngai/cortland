//! The probe never needs a subscriber token, even to invalidate an old result.
pub(crate) mod upload;
use std::cell::Cell;

#[derive(Clone, Copy, Default)]
enum Phase {
    #[default]
    Idle,
    Connecting,
    Disconnecting,
    Disconnected,
    // Allow a late SDK notification from the popup, without automatically
    // checking an unrelated grant long after the sign-in attempt ended.
    Returning {
        until_ms: f64,
    },
    Queued,
    Checking,
}

#[derive(Clone, Copy, Default, PartialEq)]
pub(crate) enum Intent {
    #[default]
    Connect,
    Uploads,
    Disconnect,
}

#[derive(Debug, PartialEq)]
pub(crate) enum Action {
    Ignore,
    ShowStatus,
    Confirming,
    Verify(u64),
}

#[derive(Default)]
pub(crate) struct Grant {
    phase: Cell<Phase>,
    intent: Cell<Intent>,
    retried: Cell<bool>,
    generation: Cell<u64>,
}

impl Grant {
    fn advance(&self) -> u64 {
        self.generation.update(|n| n.wrapping_add(1));
        self.generation()
    }

    pub fn begin_change(&self, intent: Intent) -> u64 {
        self.intent.set(intent);
        self.retried.set(false);
        self.phase.set(if intent == Intent::Disconnect {
            Phase::Disconnecting
        } else {
            Phase::Connecting
        });
        self.advance()
    }

    /// Stop local work only. MusicKit owns the popup and any resulting grant.
    pub fn cancel(&self) {
        self.advance();
        self.phase.set(Phase::Idle);
    }

    fn queue(&self) -> Action {
        self.phase.set(Phase::Queued);
        Action::Verify(self.advance())
    }

    // MusicKit can dispatch a positive event before its own storefront
    // request fails. Only the settled popup can confirm that provisional grant.
    pub fn settled(&self, attempt: u64, authorized: Option<bool>, now_ms: f64) -> Action {
        if attempt != self.generation() {
            return Action::Ignore;
        }
        match (self.phase.get(), authorized) {
            (Phase::Connecting, Some(true)) => return self.queue(),
            (Phase::Connecting, Some(false)) => self.phase.set(Phase::Returning {
                until_ms: now_ms + 5000.0,
            }),
            (Phase::Disconnecting, Some(false)) => self.phase.set(Phase::Disconnected),
            _ => self.phase.set(Phase::Idle),
        }
        Action::ShowStatus
    }

    pub fn changed(&self, authorized: Option<bool>, now_ms: f64) -> Action {
        match self.phase.get() {
            Phase::Disconnecting => return Action::Ignore,
            Phase::Connecting if authorized == Some(true) => return Action::Confirming,
            Phase::Connecting => return Action::Ignore,
            // A duplicate signed-out event must not erase an error or logout confirmation.
            Phase::Returning { .. } | Phase::Disconnected if authorized == Some(false) => {
                return Action::Ignore;
            }
            Phase::Returning { until_ms } if authorized == Some(true) && now_ms <= until_ms => {
                return self.queue();
            }
            // Coalesce synchronous status and token events before the first request.
            Phase::Queued if authorized == Some(true) => return Action::Ignore,
            // Never continue a paginated scan across a grant change. Restart
            // at storefront verification once, then leave retry to the user.
            Phase::Checking if authorized == Some(true) && !self.retried.replace(true) => {
                return self.queue();
            }
            _ => {}
        }
        self.advance();
        self.phase.set(Phase::Idle);
        Action::ShowStatus
    }

    pub fn start_check(&self, generation: u64) -> Option<Intent> {
        if self.generation() != generation || !matches!(self.phase.get(), Phase::Queued) {
            return None;
        }
        self.phase.set(Phase::Checking);
        Some(self.intent.get())
    }

    pub fn finish_check(&self, generation: u64) -> bool {
        if !self.current(generation) {
            return false;
        }
        self.phase.set(Phase::Idle);
        true
    }

    fn generation(&self) -> u64 {
        self.generation.get()
    }

    pub fn current(&self, generation: u64) -> bool {
        matches!(self.phase.get(), Phase::Checking) && self.generation.get() == generation
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn event_before_popup_completion_starts_only_one_check() {
        let grant = Grant::default();
        let attempt = grant.begin_change(Intent::Connect);
        assert_eq!(grant.changed(Some(false), 0.), Action::Ignore);
        assert_eq!(grant.changed(Some(true), 1.), Action::Confirming);
        assert_eq!(grant.changed(Some(true), 2.), Action::Confirming);
        let Action::Verify(check) = grant.settled(attempt, Some(true), 3.) else {
            panic!()
        };
        assert!(grant.start_check(check).is_some());
        assert!(grant.start_check(check).is_none());
        assert!(grant.current(check));
        assert!(grant.finish_check(check));
        assert_eq!(grant.changed(Some(true), 4.), Action::ShowStatus);
        assert!(!grant.current(check));
    }

    #[test]
    fn failed_storefront_after_provisional_grant_preserves_popup_failure() {
        let grant = Grant::default();
        let attempt = grant.begin_change(Intent::Uploads);
        assert_eq!(grant.changed(Some(true), 1.), Action::Confirming);
        assert_eq!(grant.changed(Some(false), 2.), Action::Ignore);
        assert_eq!(grant.settled(attempt, Some(false), 3.), Action::ShowStatus);
        assert_eq!(grant.changed(Some(false), 4.), Action::Ignore);
        assert!(!grant.current(attempt));
    }

    #[test]
    fn replacement_restarts_the_requested_upload_once_and_discards_old_results() {
        let grant = Grant::default();
        let attempt = grant.begin_change(Intent::Uploads);
        let Action::Verify(first) = grant.settled(attempt, Some(true), 0.) else {
            panic!()
        };
        assert!(matches!(grant.start_check(first), Some(Intent::Uploads)));
        let Action::Verify(second) = grant.changed(Some(true), 1.) else {
            panic!()
        };
        assert!(matches!(grant.start_check(second), Some(Intent::Uploads)));
        assert!(!grant.finish_check(first));
        assert!(grant.current(second));
        assert_eq!(grant.changed(Some(true), 2.), Action::ShowStatus);
        assert!(!grant.finish_check(second));
    }

    #[test]
    fn only_a_recent_return_can_resume_verification() {
        let grant = Grant::default();
        for delay in [100., 60_000.] {
            let attempt = grant.begin_change(Intent::Connect);
            assert_eq!(grant.settled(attempt, Some(false), 10.), Action::ShowStatus);
            let action = grant.changed(Some(true), 10. + delay);
            assert_eq!(matches!(action, Action::Verify(_)), delay == 100.);
        }
    }

    #[test]
    fn cancellation_ignores_late_popup_and_scan_results_without_revoking_access() {
        let grant = Grant::default();
        let popup = grant.begin_change(Intent::Uploads);
        grant.cancel();
        assert_eq!(grant.settled(popup, Some(true), 0.), Action::Ignore);
        assert_eq!(grant.changed(Some(true), 1.), Action::ShowStatus);

        let attempt = grant.begin_change(Intent::Uploads);
        let Action::Verify(scan) = grant.settled(attempt, Some(true), 2.) else {
            panic!()
        };
        assert!(grant.start_check(scan).is_some());
        grant.cancel();
        assert!(!grant.current(scan));
        let retry = grant.begin_change(Intent::Connect);
        assert!(!grant.finish_check(scan));
        assert!(matches!(
            grant.settled(retry, Some(true), 3.),
            Action::Verify(_)
        ));
    }

    #[test]
    fn revocation_cancels_queued_verification() {
        let grant = Grant::default();
        let attempt = grant.begin_change(Intent::Connect);
        let Action::Verify(check) = grant.settled(attempt, Some(true), 0.) else {
            panic!()
        };
        assert_eq!(grant.changed(Some(false), 1.), Action::ShowStatus);
        assert!(grant.start_check(check).is_none());
    }

    #[test]
    fn disconnect_invalidates_pending_check_and_old_popup() {
        let grant = Grant::default();
        let attempt = grant.begin_change(Intent::Connect);
        let Action::Verify(check) = grant.settled(attempt, Some(true), 0.) else {
            panic!()
        };
        assert!(grant.start_check(check).is_some());
        let disconnect = grant.begin_change(Intent::Disconnect);
        assert!(!grant.current(check));
        assert_eq!(grant.changed(Some(true), 1.), Action::Ignore);
        assert_eq!(
            grant.settled(disconnect, Some(false), 2.),
            Action::ShowStatus
        );
        assert_eq!(grant.settled(attempt, Some(true), 3.), Action::Ignore);
        assert!(!grant.current(check));
    }
}

/// Configure MusicKit once, with the most recent developer token. Never
/// retry a subscriber request or repeat the catalog check with the same JWT.
pub(crate) async fn preflight<T: PartialEq, E>(
    token: T,
    check: impl AsyncFn(&T) -> Result<u16, E>,
    refresh: impl AsyncFnOnce() -> Result<T, E>,
) -> (T, Result<u16, E>) {
    let status = check(&token).await;
    if matches!(status, Ok(401))
        && let Ok(next) = refresh().await
        && next != token
    {
        let status = check(&next).await;
        return (next, status);
    }
    (token, status)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[test]
fn only_retry_rejected_catalog_access_once_after_rotation() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .build()
        .unwrap();
    for (first, replacement, expected, checks) in [
        (Ok(401), Ok(2), (2, Ok(200)), 2),
        (Ok(401), Ok(3), (3, Ok(401)), 2),
        (Ok(401), Ok(1), (1, Ok(401)), 1),
        (Ok(401), Err(()), (1, Ok(401)), 1),
        (Ok(200), Ok(2), (1, Ok(200)), 1),
        (Ok(403), Ok(2), (1, Ok(403)), 1),
        (Ok(429), Ok(2), (1, Ok(429)), 1),
        (Err(()), Ok(2), (1, Err(())), 1),
    ] {
        let calls = Cell::new(0);
        let outcome = runtime.block_on(preflight(
            1,
            async |token: &i32| {
                calls.update(|n| n + 1);
                if *token == 2 { Ok(200) } else { first }
            },
            async || {
                assert_eq!(first, Ok(401));
                replacement
            },
        ));
        assert_eq!(outcome, expected);
        assert_eq!(calls.get(), checks);
    }
}
