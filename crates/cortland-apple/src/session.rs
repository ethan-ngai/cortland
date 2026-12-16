//! A subscriber grant is deliberately independent of a playback runtime.
//! No profile lookup, credential prompt, or implicit account selection.
use crate::{AppleCatalog, StaticTokenProvider};
use cortland_core::{CoreError, CoreResult, MusicAccessCheck, TokenProvider};
use std::sync::Arc;

pub struct MusicSession {
    tokens: Arc<dyn TokenProvider>,
    storefront: String,
}

impl MusicSession {
    /// Check a developer token with the native HTTP client. Never attach
    /// a subscriber grant, browser origin or saved account.
    pub fn check_developer_access(developer: String) -> CoreResult<()> {
        let tokens = Arc::new(StaticTokenProvider::new(developer, None));
        if !valid_token(&tokens.developer_token) {
            return Err(CoreError::Unavailable("Apple Music developer token"));
        }
        check_developer(&AppleCatalog::new(tokens, None))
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
        })
        .map_err(|error| diagnose_access(error, || check_developer(&catalog)))?;
        Ok(Self { tokens, storefront })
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
    mut send: impl FnMut(&str) -> CoreResult<Response>,
) -> CoreResult<Response> {
    let token = zeroize::Zeroizing::new(tokens.developer_or_web_token()?);
    let response = send(&token)?;
    if let Some(next) = replacement_for_read(tokens, &token, &response, can_retry)? {
        drop(response);
        return send(&next);
    }
    Ok(response)
}

// The caller owns the retry budget. Check cancellation on both sides of
// renewal because refreshing a public developer token may require network IO.
pub(super) fn replacement_for_read(
    tokens: &dyn TokenProvider,
    token: &str,
    response: &Response,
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

fn check_developer(catalog: &AppleCatalog) -> CoreResult<()> {
    let url = url::Url::parse(MusicAccessCheck::DEVELOPER_URL).unwrap();
    catalog.request_with_timeout::<serde::de::IgnoredAny>(
        &url,
        None,
        Some(std::time::Duration::from_secs(4)),
    )?;
    Ok(())
}

// A failed personalized read alone cannot identify which credential failed.
// Keep the original error unless a separate public request proves denial.
fn diagnose_access(error: CoreError, check: impl FnOnce() -> CoreResult<()>) -> CoreError {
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
