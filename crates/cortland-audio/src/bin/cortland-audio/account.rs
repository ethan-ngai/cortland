//! Managed mode owns a single dedicated account. External desktop and
//! uploads profiles never accept account deletion or token export commands.
use super::{Failure, Payload};
use cortland_audio::{
    native::{MediaSource, NativePlaybackEngine},
    streaming::StreamConfig,
};
use cortland_core::{CoreError, CoreResult, PlaybackPreference, TokenProvider};
use cortland_native::{ProfileStatus, ProfileTokens, check_profile, setup, sign_in_on_tty};
use serde_json::json;
use std::{
    fs,
    path::{Path, PathBuf},
};

const OWNER: &str = ".cortland-managed";
const MARKER: &[u8] = b"cortland-audio managed account v1\n";

#[derive(Clone)]
pub(super) struct Account {
    bundle: PathBuf,
    runtime: PathBuf,
    profile: PathBuf,
}

struct SignedOut;
impl MediaSource for SignedOut {
    fn resolve(&self, _: &str, _: PlaybackPreference) -> CoreResult<PathBuf> {
        Err(CoreError::AuthRequired("Sign in to Apple Music".into()))
    }
}

impl Account {
    pub fn new(bundle: &Path, data: &Path) -> Self {
        Self {
            bundle: bundle.to_owned(),
            runtime: data.join("runtime"),
            profile: data.join("session"),
        }
    }

    pub fn engine(&self) -> CoreResult<NativePlaybackEngine> {
        if !self.owned()
            || check_profile(&self.profile) != ProfileStatus::Valid
            || !self.runtime.is_dir()
            || !setup::helper_path(&self.bundle).is_file()
        {
            return Self::idle();
        }
        let config = StreamConfig::new(
            setup::helper_path(&self.bundle),
            self.runtime.clone(),
            self.profile.clone(),
            None,
        )?;
        NativePlaybackEngine::stream(config)
    }

    pub fn idle() -> CoreResult<NativePlaybackEngine> {
        NativePlaybackEngine::new(SignedOut)
    }

    pub fn doctor(&self) -> Payload {
        Payload::Data(json!({
            "helperPresent":setup::helper_path(&self.bundle).is_file(),
            "runtimePresent":self.runtime.is_dir(),
            "sessionPresent":self.owned() && check_profile(&self.profile)==ProfileStatus::Valid,
        }))
    }

    pub fn install(&self) -> Result<(), Failure> {
        setup::install(&self.bundle, &self.runtime).map_err(|_| Failure {
            code: "setup",
            message: "Could not verify the native runtime",
        })
    }

    pub fn authenticate(&self, canceled: &std::sync::atomic::AtomicBool) -> Result<(), Failure> {
        self.check_ownership()?;
        self.install()?;
        sign_in_on_tty(
            setup::helper_path(&self.bundle),
            self.runtime.clone(),
            self.profile.clone(),
            canceled,
        )?;
        fs::write(self.profile.join(OWNER), MARKER).map_err(|_| Failure::INVALID)
    }

    pub fn session(&self) -> Result<Payload, Failure> {
        self.check_ownership()?;
        let tokens = ProfileTokens::load(&self.profile)?;
        let user = tokens
            .media_user_token()?
            .ok_or_else(|| CoreError::AuthRequired("No user session".into()))?;
        Ok(Payload::Data(
            json!({"developerToken":tokens.developer_or_web_token()?,"mediaUserToken":user}),
        ))
    }

    fn owned(&self) -> bool {
        let marker = self.profile.join(OWNER);
        fs::symlink_metadata(&self.profile).is_ok_and(|m| m.is_dir())
            && fs::symlink_metadata(&marker)
                .is_ok_and(|m| m.is_file() && m.len() == MARKER.len() as u64)
            && fs::read(marker).is_ok_and(|bytes| bytes == MARKER)
    }

    fn check_ownership(&self) -> Result<(), Failure> {
        match fs::symlink_metadata(&self.profile) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Ok(_) if self.owned() => Ok(()),
            _ => Err(Failure::INVALID),
        }
    }

    pub fn logout(&self) -> Result<(), Failure> {
        self.check_ownership()?;
        if self.owned() {
            fs::remove_dir_all(&self.profile).map_err(|_| Failure::INVALID)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_managed_sessions_can_be_removed() {
        let dir = tempfile::tempdir().unwrap();
        let account = Account::new(dir.path(), dir.path());
        fs::create_dir(&account.profile).unwrap();
        let keep = account.profile.join("unrelated");
        fs::write(&keep, b"keep").unwrap();
        assert!(account.logout().is_err());
        assert!(account.session().is_err());
        assert!(keep.exists());
        fs::write(account.profile.join(OWNER), MARKER).unwrap();
        fs::create_dir(&account.runtime).unwrap();
        account.logout().unwrap();
        account.logout().unwrap();
        assert!(account.runtime.exists() && !account.profile.exists());
    }
}
