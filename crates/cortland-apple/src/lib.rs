use cortland_core::{CoreError, CoreResult, TokenProvider};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AuthMode {
    WebToken {
        bearer_token: String,
        media_user_token: Option<String>,
    },
    FairPlayHelperSession {
        helper_base_url: String,
        media_user_token: String,
    },
    DeveloperKey {
        developer_token: String,
        media_user_token: Option<String>,
    },
}

#[derive(Debug, Clone)]
pub struct StaticTokenProvider {
    mode: AuthMode,
}

impl StaticTokenProvider {
    pub fn new(mode: AuthMode) -> Self {
        Self { mode }
    }

    pub fn mode(&self) -> &AuthMode {
        &self.mode
    }
}

impl TokenProvider for StaticTokenProvider {
    fn developer_or_web_token(&self) -> CoreResult<String> {
        match &self.mode {
            AuthMode::WebToken { bearer_token, .. } => Ok(bearer_token.clone()),
            AuthMode::DeveloperKey {
                developer_token, ..
            } => Ok(developer_token.clone()),
            AuthMode::FairPlayHelperSession { .. } => Err(CoreError::AuthRequired(
                "helper session token exchange is not yet initialized".into(),
            )),
        }
    }

    fn media_user_token(&self) -> CoreResult<Option<String>> {
        match &self.mode {
            AuthMode::WebToken {
                media_user_token, ..
            }
            | AuthMode::DeveloperKey {
                media_user_token, ..
            } => Ok(media_user_token.clone()),
            AuthMode::FairPlayHelperSession {
                media_user_token, ..
            } => Ok(Some(media_user_token.clone())),
        }
    }
}
