//! A subscriber grant is deliberately independent of a playback runtime.
//! No profile lookup, credential prompt, or implicit account selection.
use crate::{AppleCatalog, StaticTokenProvider};
use cortland_core::{CoreError, CoreResult, LibrarySection, TokenProvider};
use std::sync::Arc;

pub struct MusicSession {
    tokens: Arc<StaticTokenProvider>,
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
        let catalog = AppleCatalog::new(tokens.clone(), None);
        let storefront = catalog.storefront()?;
        if storefront.len() != 2 || !storefront.bytes().all(|b| b.is_ascii_alphabetic()) {
            return Err(CoreError::Network("Invalid Apple Music storefront".into()));
        }
        catalog.sample_library_page(LibrarySection::Songs)?;
        Ok(Self { tokens, storefront })
    }

    /// Explicit integration-test adapter. Neither token can fall back to a
    /// saved account. Interactive providers can call authorize directly.
    pub fn from_environment() -> CoreResult<Self> {
        let read = |key| std::env::var(key).map_err(|_| missing_grant());
        Self::authorize(
            read("CORTLAND_APPLE_DEVELOPER_TOKEN")?,
            read("CORTLAND_APPLE_MUSIC_USER_TOKEN")?,
        )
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

fn valid_token(value: &str) -> bool {
    (1..=64 * 1024).contains(&value.len()) && value.bytes().all(|b| b.is_ascii_graphic())
}

fn missing_grant() -> CoreError {
    CoreError::AuthRequired("A developer token and Music User Token are required".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_malformed_grants_before_network_access() {
        for invalid in ["", " ", "a\nb", "a\0b", "bad\r\nHeader", &"a".repeat(65537)] {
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
