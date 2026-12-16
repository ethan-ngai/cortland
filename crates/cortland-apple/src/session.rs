//! A subscriber grant is deliberately independent of a playback runtime.
//! No profile lookup, credential prompt, or implicit account selection.
use crate::{AppleCatalog, StaticTokenProvider};
use cortland_core::{CoreError, CoreResult, LibrarySection, TokenProvider};
use std::sync::Arc;

pub struct MusicSession {
    tokens: Arc<dyn TokenProvider>,
    storefront: String,
}

impl MusicSession {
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
        let storefront = catalog
            .storefront()
            .map_err(|e| grant_error(e, "storefront"))?;
        if storefront.len() != 2 || !storefront.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(CoreError::Network("Invalid Apple Music storefront".into()));
        }
        catalog
            .sample_library_page(LibrarySection::Songs)
            .map_err(|e| grant_error(e, "library"))?;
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
