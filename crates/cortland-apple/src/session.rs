//! A subscriber grant is deliberately independent of a playback runtime.
//! No profile lookup, credential prompt, or implicit account selection.
use crate::{AppleCatalog, StaticTokenProvider};
use cortland_core::{CoreError, CoreResult, MusicAccessCheck, TokenProvider};
use sha2::{Digest, Sha256};
use std::{
    sync::{Arc, Mutex, OnceLock},
    time::{Duration, Instant},
};
use zeroize::Zeroize;

/// Keep the session alive for the lifetime of the player or service.
/// Dropping it cuts off credential access for all derived clients.
#[must_use]
pub struct MusicSession {
    tokens: Arc<SessionTokens>,
    storefront: String,
}

struct SessionTokens(Mutex<Option<Arc<dyn TokenProvider>>>);

fn disconnected() -> CoreError {
    CoreError::AuthRequired("Apple Music disconnected".into())
}

impl SessionTokens {
    fn read<T: Zeroize>(
        &self,
        read: impl FnOnce(&dyn TokenProvider) -> CoreResult<T>,
    ) -> CoreResult<T> {
        // Renewal can involve network IO. Never hold the lock across it or
        // let a late result start another request after the owner has gone.
        let provider = self.0.lock().unwrap().clone().ok_or_else(disconnected)?;
        let mut result = read(provider.as_ref());
        if self.0.lock().unwrap().is_none() {
            if let Ok(value) = &mut result {
                value.zeroize();
            }
            return Err(disconnected());
        }
        result
    }
}

impl TokenProvider for SessionTokens {
    fn check_session(&self) -> CoreResult<()> {
        self.0
            .lock()
            .unwrap()
            .as_ref()
            .map(|_| ())
            .ok_or_else(disconnected)
    }

    fn developer_or_web_token(&self) -> CoreResult<String> {
        self.read(|provider| provider.developer_or_web_token())
    }

    fn media_user_token(&self) -> CoreResult<Option<String>> {
        self.read(|provider| provider.media_user_token())
    }

    fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
        self.read(|provider| provider.refresh_developer_token(rejected))
    }
}

impl Drop for MusicSession {
    fn drop(&mut self) {
        self.tokens.0.lock().unwrap().take();
    }
}

impl MusicSession {
    /// Check a developer token with the native HTTP client. Never attach
    /// a subscriber grant, browser origin or saved account.
    pub fn check_developer_access(developer: String) -> CoreResult<()> {
        let tokens = Arc::new(StaticTokenProvider::new(developer, None));
        if !valid_token(&tokens.developer_token) {
            return Err(CoreError::Unavailable("Apple Music developer token"));
        }
        AppleCatalog::new(tokens.clone(), None).check_developer(&tokens.developer_token)
    }

    /// Validate both personalized API calls before publishing a session.
    /// An empty library is valid. A storefront override cannot skip validation.
    pub fn authorize(developer: String, user: String) -> CoreResult<Self> {
        let tokens = Arc::new(StaticTokenProvider::new(developer, Some(user)));
        if !valid_token(&tokens.developer_token)
            || !tokens.music_user_token.as_deref().is_some_and(valid_token)
        {
            return Err(missing_grant());
        }
        Self::validate(tokens)
    }

    /// The subscriber grant must already be authorized on this device.
    pub fn with_web_developer_token(user: String) -> CoreResult<Self> {
        let user = zeroize::Zeroizing::new(user);
        if !valid_token(&user) {
            return Err(missing_grant());
        }
        Self::validate(Arc::new(crate::web_token::WebTokens::new(user)))
    }

    fn validate(tokens: Arc<dyn TokenProvider>) -> CoreResult<Self> {
        let catalog = AppleCatalog::new(tokens.clone(), None);
        let user = zeroize::Zeroizing::new(tokens.media_user_token()?.ok_or_else(missing_grant)?);
        let storefront = verify_access(|check| {
            let url = url::Url::parse(crate::catalog::API)
                .unwrap()
                .join(check.path())
                .unwrap();
            catalog.request(&url, Some(&user))
        })?;
        Ok(Self::validated(tokens, storefront))
    }

    fn validated(tokens: Arc<dyn TokenProvider>, storefront: String) -> Self {
        Self {
            tokens: Arc::new(SessionTokens(Mutex::new(Some(tokens)))),
            storefront,
        }
    }

    /// An explicit developer override is authoritative even when malformed.
    /// The subscriber token never falls back to a saved profile.
    pub fn from_environment() -> CoreResult<Self> {
        let user = std::env::var("CORTLAND_APPLE_MUSIC_USER_TOKEN").map_err(|_| missing_grant())?;
        match std::env::var("CORTLAND_APPLE_DEVELOPER_TOKEN") {
            Ok(developer) => Self::authorize(developer, user),
            Err(std::env::VarError::NotPresent) => Self::with_web_developer_token(user),
            Err(std::env::VarError::NotUnicode(_)) => Err(missing_grant()),
        }
    }

    /// A scoped client handle. Cloning it never extends the session.
    pub fn tokens(&self) -> Arc<dyn TokenProvider> {
        self.tokens.clone()
    }

    pub fn storefront(&self) -> &str {
        &self.storefront
    }

    pub fn catalog(&self) -> AppleCatalog {
        AppleCatalog::new(self.tokens(), Some(self.storefront.clone()))
    }
}

type Response = ureq::http::Response<ureq::Body>;

/// Only ordinary GET requests can repeat. A timeout-limited enrichment or
/// cancelled search should never start a separate bundle download.
/// The sender must return HTTP status responses intact and must never perform writes.
pub fn read_with_renewal(
    tokens: &dyn TokenProvider,
    can_retry: &dyn Fn() -> bool,
    send: impl FnMut(&str) -> CoreResult<Response>,
) -> CoreResult<Response> {
    read_with_token(tokens, can_retry, send).map(|(response, _)| response)
}

/// Keep the final credential local to the client for a developer-only
/// access check. Renewal may have replaced the one used on the first try.
pub(super) fn read_with_token<B>(
    tokens: &dyn TokenProvider,
    can_retry: &dyn Fn() -> bool,
    mut send: impl FnMut(&str) -> CoreResult<ureq::http::Response<B>>,
) -> CoreResult<(ureq::http::Response<B>, zeroize::Zeroizing<String>)> {
    let token = zeroize::Zeroizing::new(tokens.developer_or_web_token()?);
    let response = tokens.session_read(|| send(&token))?;
    if let Some(next) = replacement_for_read(tokens, &token, &response, can_retry)? {
        drop(response);
        let response = tokens.session_read(|| send(&next))?;
        return Ok((response, next));
    }
    Ok((response, token))
}

// The caller owns the retry budget. Check cancellation on both sides of
// renewal because refreshing a public developer token may require network IO.
pub(super) fn replacement_for_read<B>(
    tokens: &dyn TokenProvider,
    token: &str,
    response: &ureq::http::Response<B>,
    can_retry: &dyn Fn() -> bool,
) -> CoreResult<Option<zeroize::Zeroizing<String>>> {
    if response.status() == 401
        && !response.headers().contains_key("retry-after")
        && can_retry()
        && let Some(next) = tokens
            .refresh_developer_token(token)?
            .map(zeroize::Zeroizing::new)
        && next.as_str() != token
        && can_retry()
    {
        return Ok(Some(next));
    }
    Ok(None)
}

// Avoid enriching a song or following pagination during authorization.
#[derive(serde::Deserialize)]
struct AccessPage {
    data: Vec<AccessResource>,
    #[serde(default)]
    errors: Vec<serde::de::IgnoredAny>,
}

#[derive(serde::Deserialize)]
struct AccessResource {
    #[serde(rename = "type")]
    kind: String,
    id: String,
}

fn verify_access(
    mut request: impl FnMut(MusicAccessCheck) -> CoreResult<AccessPage>,
) -> CoreResult<String> {
    let mut read = |check: MusicAccessCheck, stage| {
        let page = request(check).map_err(|e| grant_error(e, stage))?;
        let count = page.data.len();
        let (kind, id) = page
            .data
            .into_iter()
            .next()
            .map(|row| (row.kind, row.id))
            .unwrap_or_default();
        if !page.errors.is_empty() || !check.accepts(count, &kind, &id) {
            return Err(CoreError::Network(format!(
                "Invalid Apple Music {stage} response"
            )));
        }
        Ok(id)
    };
    let storefront = read(MusicAccessCheck::Storefront, "storefront")?;
    read(MusicAccessCheck::Library, "library")?;
    Ok(storefront)
}

/// Coalesce failures across views. Never retain a bearer token or hold
/// a lock across network I/O. Rotation detaches an older in-flight check.
#[derive(Default)]
pub(super) struct DeveloperChecks(Mutex<Option<Arc<DeveloperCheck>>>);

struct DeveloperCheck {
    digest: [u8; 32],
    result: OnceLock<(Instant, CoreResult<()>)>,
}

impl DeveloperChecks {
    pub(super) fn check(
        &self,
        token: &str,
        fetch: impl FnOnce() -> CoreResult<()>,
    ) -> CoreResult<()> {
        let digest: [u8; 32] = Sha256::digest(token.as_bytes()).into();
        let check = {
            let mut slot = self.0.lock().unwrap();
            if let Some(current) = slot.as_ref()
                && current.digest == digest
                && current
                    .result
                    .get()
                    .is_none_or(|(at, _)| at.elapsed() < Duration::from_secs(10))
            {
                current.clone()
            } else {
                let next = Arc::new(DeveloperCheck {
                    digest,
                    result: OnceLock::new(),
                });
                *slot = Some(next.clone());
                next
            }
        };
        let (_, result) = check.result.get_or_init(|| {
            let result = fetch();
            (Instant::now(), result)
        });
        result.clone()
    }
}

// A failed personalized read alone cannot identify which credential failed.
// Keep the original error unless a separate public request proves denial.
pub(super) fn diagnose_access(
    error: CoreError,
    check: impl FnOnce() -> CoreResult<()>,
) -> CoreError {
    if matches!(error, CoreError::AuthRequired(_))
        && let Err(denied @ CoreError::DeveloperAccessDenied(_)) = check()
    {
        return denied;
    }
    error
}

fn grant_error(error: CoreError, stage: &str) -> CoreError {
    match error {
        CoreError::AuthRequired(_) => CoreError::AuthRequired(format!(
            "Apple Music rejected this token pair during {stage} validation"
        )),
        other => other,
    }
}

fn valid_token(value: &str) -> bool {
    (1..=64 * 1024).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
}

fn missing_grant() -> CoreError {
    CoreError::AuthRequired(
        "Provide a valid Music User Token and check any developer token override".into(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn closing_a_session_releases_credentials_even_with_live_consumers() {
        let original = Arc::new(StaticTokenProvider::new("dev".into(), Some("one".into())));
        let weak = Arc::downgrade(&original);
        let first = MusicSession::validated(original, "us".into());
        let second = MusicSession::validated(
            Arc::new(StaticTokenProvider::new("dev".into(), Some("two".into()))),
            "us".into(),
        );
        let worker = first.tokens();
        let catalog = first.catalog();
        assert_eq!(worker.media_user_token().unwrap().as_deref(), Some("one"));
        assert_eq!(worker.developer_or_web_token().unwrap(), "dev");
        drop(first);
        assert!(weak.upgrade().is_none());
        assert!(matches!(
            worker.media_user_token(),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(matches!(
            worker.developer_or_web_token(),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(matches!(
            worker.refresh_developer_token("dev"),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(matches!(
            catalog.library_upload("i.test"),
            Err(CoreError::AuthRequired(_))
        ));
        assert_eq!(
            second.tokens().media_user_token().unwrap().as_deref(),
            Some("two")
        );
    }

    #[test]
    fn disconnect_discards_inflight_success_and_blocks_private_cache_hits() {
        let session = MusicSession::validated(
            Arc::new(StaticTokenProvider::new("dev".into(), Some("one".into()))),
            "us".into(),
        );
        let worker = session.tokens();
        let catalog = session.catalog();
        let url = url::Url::parse("https://example.org/library").unwrap();
        catalog.responses.put(
            url.as_str(),
            Some("one"),
            0,
            crate::response_cache::USER_TTL,
            Arc::new(b"42".to_vec()),
        );
        assert_eq!(catalog.request::<u8>(&url, Some("one")).unwrap(), 42);
        let mut owner = Some(session);
        let result = read_with_renewal(worker.as_ref(), &|| true, |_| {
            drop(owner.take());
            Ok(Response::new(ureq::Body::builder().data("private")))
        });
        assert!(matches!(result, Err(CoreError::AuthRequired(_))));
        assert!(matches!(
            worker.session_read(|| -> CoreResult<()> { panic!("read after disconnect") }),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(matches!(
            catalog.request::<u8>(&url, Some("one")),
            Err(CoreError::AuthRequired(_))
        ));
    }

    #[test]
    fn disconnect_during_renewal_suppresses_the_retry() {
        use std::sync::mpsc;
        use std::time::Duration;

        struct Refresh {
            started: mpsc::Sender<()>,
            resume: Mutex<mpsc::Receiver<()>>,
        }

        impl TokenProvider for Refresh {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                Ok("initial".into())
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                unreachable!()
            }
            fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
                assert_eq!(rejected, "initial");
                self.started.send(()).unwrap();
                self.resume
                    .lock()
                    .unwrap()
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap();
                Ok(Some("replacement".into()))
            }
        }

        let (started, refreshing) = mpsc::channel();
        let (resume, wait) = mpsc::channel();
        let session = MusicSession::validated(
            Arc::new(Refresh {
                started,
                resume: Mutex::new(wait),
            }),
            "us".into(),
        );
        let worker = session.tokens();
        let job = std::thread::spawn(move || {
            read_with_renewal(worker.as_ref(), &|| true, |token| {
                assert_eq!(token, "initial", "retry after disconnect");
                Ok(ureq::http::Response::builder()
                    .status(401)
                    .body(ureq::Body::builder().data("".as_bytes()))
                    .unwrap())
            })
            .map(drop)
        });
        refreshing.recv_timeout(Duration::from_secs(5)).unwrap();
        drop(session);
        resume.send(()).unwrap();
        assert!(matches!(
            job.join().unwrap(),
            Err(CoreError::AuthRequired(_))
        ));
    }

    #[test]
    fn only_retry_an_active_unauthorized_read_with_a_changed_token_once() {
        use std::cell::Cell;
        struct Rotating(&'static str);
        impl TokenProvider for Rotating {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                Ok("first".into())
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                panic!()
            }
            fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
                assert_eq!(rejected, "first");
                Ok(Some(self.0.into()))
            }
        }
        for (status, retry_after, budget, next, count) in [
            (200, false, 2, "second", 1),
            (403, false, 2, "second", 1),
            (401, true, 2, "second", 1),
            (401, false, 0, "second", 1),
            (401, false, 1, "second", 1),
            (401, false, 2, "first", 1),
            (401, false, 2, "second", 2),
        ] {
            let remaining = Cell::new(budget);
            let mut calls = Vec::new();
            let response = read_with_renewal(
                &Rotating(next),
                &|| {
                    remaining.set(remaining.get() - 1);
                    remaining.get() >= 0
                },
                |token| {
                    calls.push(token.to_string());
                    let mut builder = ureq::http::Response::builder().status(status);
                    if retry_after {
                        builder = builder.header("Retry-After", "60");
                    }
                    Ok(builder.body(ureq::Body::builder().data("")).unwrap())
                },
            )
            .unwrap();
            assert_eq!(response.status(), status);
            assert_eq!(calls, &["first", "second"][..count]);
        }
    }

    #[test]
    fn validation_requires_two_well_formed_personalized_reads() {
        let storefront = r#"{"data":[{"type":"storefronts","id":"us"}]}"#;
        let empty = r#"{"data":[]}"#;
        let library = r#"{"data":[{"type":"library-songs","id":"i.test"}],"next":"ignored"}"#;
        for (first, second, expected) in [
            (storefront, empty, true),
            (storefront, library, true),
            (library, empty, false),
            (storefront, storefront, false),
            (
                storefront,
                r#"{"errors":[{"detail":"private"}],"data":[]}"#,
                false,
            ),
            (
                storefront,
                r#"{"data":[{"type":"library-songs","id":" "}]}"#,
                false,
            ),
            (r#"{"data":[{"type":"songs","id":"us"}]}"#, empty, false),
        ] {
            let mut paths = Vec::new();
            let result = verify_access(|check| {
                paths.push(check.path());
                Ok(serde_json::from_str(if paths.len() == 1 { first } else { second }).unwrap())
            });
            if expected {
                assert_eq!(result.unwrap(), "us");
            } else {
                assert!(!result.unwrap_err().to_string().contains("private"));
            }
            assert_eq!(paths[0], "/v1/me/storefront");
            if first == storefront {
                assert_eq!(paths, ["/v1/me/storefront", "/v1/me/library/songs?limit=1"]);
            } else {
                assert_eq!(paths.len(), 1);
            }
        }
    }

    #[test]
    #[ignore = "contacts Apple Music without subscriber credentials"]
    fn live_developer_catalog_access() -> CoreResult<()> {
        let token = crate::WebDeveloperToken::default().get()?;
        match MusicSession::check_developer_access(token) {
            Ok(()) => println!("Catalog accepted the public web token"),
            Err(CoreError::DeveloperAccessDenied(status)) => {
                println!("Catalog denied developer access (HTTP {status})");
            }
            Err(error) => return Err(error),
        }
        Ok(())
    }

    #[test]
    fn library_denial_checks_only_the_final_developer_token() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        struct Rotating;
        impl TokenProvider for Rotating {
            fn developer_or_web_token(&self) -> CoreResult<String> {
                Ok("old".into())
            }
            fn media_user_token(&self) -> CoreResult<Option<String>> {
                panic!("diagnosis must not request subscriber credentials")
            }
            fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
                assert_eq!(rejected, "old");
                Ok(Some("new".into()))
            }
        }

        let probes = Arc::new(AtomicUsize::new(0));
        let sent = probes.clone();
        let mut catalog = AppleCatalog::new(Arc::new(Rotating), None);
        catalog.agent = ureq::config::Config::builder()
            .middleware(
                move |req: ureq::http::Request<ureq::SendBody>,
                      _: ureq::middleware::MiddlewareNext| {
                    let mut response = ureq::http::Response::builder();
                    let status = if req.uri() == MusicAccessCheck::DEVELOPER_URL {
                        assert_eq!(req.headers()["authorization"], "Bearer new");
                        for name in ["music-user-token", "media-user-token", "cookie", "origin"] {
                            assert!(!req.headers().contains_key(name));
                        }
                        sent.fetch_add(1, Ordering::Relaxed);
                        403
                    } else {
                        assert_eq!(req.headers()["music-user-token"], "subscriber");
                        if req.uri().path().ends_with("/defer") {
                            response = response.header("retry-after", "10");
                        }
                        401
                    };
                    Ok(response
                        .status(status)
                        .body(ureq::Body::builder().data("{}"))
                        .unwrap())
                },
            )
            .build()
            .into();
        let read = |path: &str, timeout| {
            let url = url::Url::parse(crate::catalog::API)
                .unwrap()
                .join(path)
                .unwrap();
            catalog.request_with_timeout::<u8>(&url, Some("subscriber"), timeout)
        };
        assert!(matches!(
            read("/defer", None),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(matches!(
            read("/limited", Some(Duration::from_secs(1))),
            Err(CoreError::AuthRequired(_))
        ));
        assert_eq!(probes.load(Ordering::Relaxed), 0);
        let start = std::sync::Barrier::new(2);
        std::thread::scope(|scope| {
            for path in ["/v1/me/library/songs", "/v1/me/library/albums"] {
                let start = &start;
                scope.spawn(move || {
                    start.wait();
                    assert!(matches!(
                        read(path, None),
                        Err(CoreError::DeveloperAccessDenied(403))
                    ));
                });
            }
        });
        assert_eq!(probes.load(Ordering::Relaxed), 1);
    }

    #[test]
    fn rotating_developer_token_detaches_a_pending_diagnosis() {
        let checks = DeveloperChecks::default();
        let result = checks.check("first", || {
            checks.check("second", || Ok(()))?;
            Err(CoreError::DeveloperAccessDenied(401))
        });
        assert!(matches!(result, Err(CoreError::DeveloperAccessDenied(401))));
        checks
            .check("second", || panic!("late denial replaced newer result"))
            .unwrap();
    }

    #[test]
    fn diagnose_only_ambiguous_auth_failures_and_preserve_inconclusive_results() {
        let auth = || CoreError::AuthRequired("storefront".into());
        let denied = || Err::<(), _>(CoreError::DeveloperAccessDenied(401));
        assert!(matches!(
            diagnose_access(auth(), denied),
            CoreError::DeveloperAccessDenied(401)
        ));
        for result in [
            Ok(()),
            Err(CoreError::Network("offline".into())),
            Err(CoreError::RegionUnavailable),
        ] {
            assert!(
                matches!(diagnose_access(auth(), || result), CoreError::AuthRequired(stage) if stage == "storefront")
            );
        }
        assert!(matches!(
            diagnose_access(CoreError::Network("offline".into()), || panic!()),
            CoreError::Network(_)
        ));
    }

    #[test]
    fn rejects_malformed_grants_before_network_access() {
        for invalid in ["", " ", "a\nb", "a\0b", "bad\r\nHeader", &"a".repeat(65537)] {
            assert!(matches!(
                MusicSession::with_web_developer_token(invalid.into()),
                Err(CoreError::AuthRequired(_))
            ));
            for (developer, user) in [(invalid, "private-user"), ("private-developer", invalid)] {
                let Err(CoreError::AuthRequired(message)) =
                    MusicSession::authorize(developer.into(), user.into())
                else {
                    panic!("malformed grant accepted")
                };
                assert!(!message.contains("private"));
            }
        }
    }
}
