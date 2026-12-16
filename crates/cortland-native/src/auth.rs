use std::{
    fs::{self, DirBuilder},
    io::{self, BufReader, IsTerminal, Write},
    path::{Path, PathBuf},
    process::{Child, Stdio},
    sync::{
        atomic::{AtomicBool, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError},
    },
    thread,
    time::{Duration, Instant},
};

use cortland_core::{CoreError, CoreResult};
use serde::Deserialize;
use zeroize::Zeroizing;

use super::{
    profile::ProfileTokens,
    runtime::{Runtime, read_event},
};

const EVENT_LIMIT: u64 = 64 * 1024;
const REQUEST_LIMIT: usize = 4096;
const SIGN_IN_TIMEOUT: Duration = Duration::from_secs(8 * 60);
const EXIT_TIMEOUT: Duration = Duration::from_secs(5);
static STAGING_NONCE: AtomicU64 = AtomicU64::new(1);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuthStage {
    Starting,
    SigningIn,
    WaitingForCode { attempt: u32 },
    VerifyingCode,
    SecuringSession,
    FetchingTokens,
    Finalizing,
}

impl AuthStage {
    pub fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting Apple Music helper...",
            Self::SigningIn => "Signing in with Apple...",
            Self::WaitingForCode { attempt } if attempt > 1 => {
                "That code was rejected. Enter the new six-digit code."
            }
            Self::WaitingForCode { .. } => "Waiting for verification code...",
            Self::VerifyingCode => "Verifying six-digit code...",
            Self::SecuringSession => "Securing playback session...",
            Self::FetchingTokens => "Loading Apple Music tokens...",
            Self::Finalizing => "Saving subscriber profile...",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProfileStatus {
    Missing,
    Valid,
    Expired,
    Invalid,
}

pub fn check_profile(profile: &Path) -> ProfileStatus {
    if !profile.exists() {
        return ProfileStatus::Missing;
    }
    match ProfileTokens::load(profile) {
        Ok(tokens) if tokens.is_developer_token_expired() => ProfileStatus::Expired,
        Ok(_) => ProfileStatus::Valid,
        Err(_) => ProfileStatus::Invalid,
    }
}

/// Create or refresh a subscriber profile through the installed binary helper.
pub fn sign_in(helper: PathBuf, runtime: PathBuf, profile: PathBuf) -> CoreResult<()> {
    if !io::stdin().is_terminal() {
        return Err(auth_error("Run sign-in from an interactive terminal"));
    }
    sign_in_on_tty(helper, runtime, profile, &AtomicBool::new(false))
}

/// Prompts read the controlling terminal directly, leaving stdin dedicated
/// to the caller's protocol. Fail closed if there is no terminal.
pub fn sign_in_on_tty(
    helper: PathBuf,
    runtime: PathBuf,
    profile: PathBuf,
    canceled: &AtomicBool,
) -> CoreResult<()> {
    check_canceled(canceled)?;
    let login = SignIn::new(helper, runtime, profile)?;
    eprintln!("Local sign-in via the installed Apple Music helper.");
    let username = prompt("Apple Account email: ")?;
    let password = prompt("Apple Account password: ")?;
    login.authenticate(
        username,
        password,
        || prompt("Apple verification code: "),
        canceled,
    )
}

#[derive(Clone)]
pub struct SignIn {
    runtime: Runtime,
    previous_account: Option<String>,
}

impl SignIn {
    pub fn new(helper: PathBuf, runtime: PathBuf, profile: PathBuf) -> CoreResult<Self> {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            if helper
                .metadata()
                .is_ok_and(|meta| meta.permissions().mode() & 0o111 == 0)
            {
                return Err(auth_error("Choose an executable Apple Music helper."));
            }
        }
        let runtime = Runtime::new(helper, runtime, profile)?;
        validate_profile_target(runtime.profile())?;
        Ok(Self {
            runtime,
            previous_account: None,
        })
    }

    /// Pass only the account previously authenticated in this exact profile.
    pub fn with_previous_account(mut self, account: Option<String>) -> Self {
        self.previous_account = account;
        self
    }

    pub fn authenticate(
        &self,
        username: Zeroizing<String>,
        password: Zeroizing<String>,
        code: impl FnMut() -> CoreResult<Zeroizing<String>>,
        canceled: &AtomicBool,
    ) -> CoreResult<()> {
        self.authenticate_with_progress(username, password, |_| {}, code, canceled)
    }

    pub fn authenticate_with_progress(
        &self,
        username: Zeroizing<String>,
        password: Zeroizing<String>,
        on_stage: impl FnMut(AuthStage),
        code: impl FnMut() -> CoreResult<Zeroizing<String>>,
        canceled: &AtomicBool,
    ) -> CoreResult<()> {
        authenticate(self, username, password, on_stage, code, canceled)
    }
}

fn authenticate(
    login: &SignIn,
    username: Zeroizing<String>,
    password: Zeroizing<String>,
    mut on_stage: impl FnMut(AuthStage),
    code: impl FnMut() -> CoreResult<Zeroizing<String>>,
    canceled: &AtomicBool,
) -> CoreResult<()> {
    check_canceled(canceled)?;
    let email = username.trim();
    if email.is_empty()
        || email.len() > 319
        || password.is_empty()
        || password.len() > 700
        || email.contains('\0')
        || password.contains('\0')
    {
        return Err(auth_error("Enter your Apple Account email and password"));
    }

    let runtime = &login.runtime;
    let renewing = login
        .previous_account
        .as_deref()
        .is_some_and(|previous| previous.trim().eq_ignore_ascii_case(email));
    on_stage(AuthStage::Starting);
    let profile = PendingProfile::create_staging(runtime.profile())?;

    let mut child = AuthChild(
        runtime
            .auth_command_for(profile.path())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|_| auth_error("Could not start the Apple Music sign-in helper"))?,
    );
    let mut input = child.0.stdin.take().expect("helper stdin is piped");
    let events = listen(child.0.stdout.take().expect("helper stdout is piped"))?;
    on_stage(AuthStage::SigningIn);
    // Keep serialization buffers private too. serde's I/O errors never reach the terminal.
    send_credentials(
        &mut input,
        &Credentials {
            username: email,
            password: &password,
        },
    )?;
    drop(username);
    drop(password);
    exchange(&mut input, &events, &mut on_stage, code, canceled)?;
    drop(input);
    on_stage(AuthStage::Finalizing);
    child.finish()?;
    check_canceled(canceled)?;
    profile.commit(renewing)?;
    Ok(())
}

fn prompt(label: &str) -> CoreResult<Zeroizing<String>> {
    rpassword::prompt_password(label)
        .map(Zeroizing::new)
        .map_err(|_| auth_error("Apple Music sign-in canceled or terminal unavailable"))
}

#[derive(serde::Serialize)]
struct Credentials<'a> {
    username: &'a str,
    password: &'a str,
}

#[derive(serde::Serialize)]
struct Verification<'a> {
    method: &'static str,
    challenge: u32,
    code: &'a str,
}

fn send_credentials(to: &mut impl Write, data: &impl serde::Serialize) -> CoreResult<()> {
    let mut bytes = Zeroizing::new(Vec::with_capacity(2 * REQUEST_LIMIT));
    serde_json::to_writer(&mut *bytes, data)
        .map_err(|_| auth_error("Could not encode the sign-in request"))?;
    if bytes.len() >= REQUEST_LIMIT - 1 {
        return Err(auth_error("Apple Music sign-in request is too long"));
    }
    bytes.push(b'\n');
    to.write_all(&bytes)
        .and_then(|()| to.flush())
        .map_err(|_| auth_error("Apple Music sign-in pipe closed"))
}

#[derive(Default, Deserialize)]
#[serde(default, rename_all = "camelCase")]
struct Event {
    event: String,
    challenge: u32,
    native_sign_in_verified: bool,
    stage: String,
    state: String,
    kind: String,
    reason: String,
}

fn listen(output: impl io::Read + Send + 'static) -> CoreResult<Receiver<Event>> {
    let (send, receive) = mpsc::sync_channel(8);
    thread::Builder::new()
        .name("cortland-auth-helper".into())
        .spawn(move || {
            let mut reader = BufReader::new(output);
            while let Ok(event) = read_event::<Event>(&mut reader, EVENT_LIMIT) {
                if matches!(
                    event.event.as_str(),
                    "twoFactorRequired"
                        | "twoFactorSubmitted"
                        | "stage"
                        | "nativePhase"
                        | "state"
                        | "authResult"
                        | "failure"
                ) && send.send(event).is_err()
                {
                    return;
                }
            }
        })
        .map_err(|_| auth_error("Could not read Apple Music helper status"))?;
    Ok(receive)
}

fn exchange(
    to: &mut impl Write,
    events: &Receiver<Event>,
    on_stage: &mut impl FnMut(AuthStage),
    mut code: impl FnMut() -> CoreResult<Zeroizing<String>>,
    canceled: &AtomicBool,
) -> CoreResult<()> {
    let deadline = Instant::now() + SIGN_IN_TIMEOUT;
    let mut last_challenge = 0;
    let mut remembered_reason = String::new();
    loop {
        check_canceled(canceled)?;
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(auth_error("Apple Music sign-in timed out"));
        }
        let event = match events.recv_timeout(remaining.min(Duration::from_millis(100))) {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return Err(auth_error("Apple Music helper exited during sign-in"));
            }
        };
        for candidate in [&event.kind, &event.reason] {
            if is_known_reason(candidate) {
                remembered_reason.clone_from(candidate);
            }
        }
        match event.event.as_str() {
            "stage" | "nativePhase" => match event.stage.as_str() {
                "PHASE_ACCOUNT_LOGIN" | "PHASE_LOGIN_FLOW_RUN" => on_stage(AuthStage::SigningIn),
                "session_lease" | "PHASE_PLAYBACK_LEASE" => on_stage(AuthStage::SecuringSession),
                "account_tokens" | "PHASE_ACCOUNT_TOKENS" => on_stage(AuthStage::FetchingTokens),
                _ => {}
            },
            "state" => match event.state.as_str() {
                "LOGIN" => on_stage(AuthStage::SigningIn),
                "INITIALIZING_FAIRPLAY" => on_stage(AuthStage::SecuringSession),
                _ => {}
            },
            "twoFactorSubmitted" => on_stage(AuthStage::VerifyingCode),
            "twoFactorRequired" => {
                if event.challenge <= last_challenge || event.challenge > 3 {
                    return Err(auth_error("Invalid Apple Music verification challenge"));
                }
                last_challenge = event.challenge;
                on_stage(AuthStage::WaitingForCode {
                    attempt: event.challenge,
                });
                let code = code()?;
                check_canceled(canceled)?;
                if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(auth_error("Enter a six-digit Apple verification code"));
                }
                on_stage(AuthStage::VerifyingCode);
                send_credentials(
                    to,
                    &Verification {
                        method: "verify-code",
                        challenge: event.challenge,
                        code: &code,
                    },
                )?;
            }
            "authResult" if event.native_sign_in_verified => return Ok(()),
            "authResult" | "failure" => {
                let reason = if is_known_reason(&event.reason) {
                    event.reason.as_str()
                } else if is_known_reason(&event.kind) {
                    event.kind.as_str()
                } else {
                    remembered_reason.as_str()
                };
                return Err(rejection(reason));
            }
            _ => continue,
        }
    }
}

fn is_known_reason(reason: &str) -> bool {
    matches!(
        reason,
        "network_error"
            | "account_locked"
            | "terms_required"
            | "verification_failed"
            | "invalid_credentials"
            | "bad_credentials"
    )
}

fn check_canceled(canceled: &AtomicBool) -> CoreResult<()> {
    if canceled.load(Ordering::Relaxed) {
        Err(auth_error("Apple Music sign-in canceled"))
    } else {
        Ok(())
    }
}

fn rejection(reason: &str) -> CoreError {
    match reason {
        "network_error" => CoreError::Network(
            "Couldn't reach Apple. Check your internet connection and try again.".into(),
        ),
        "account_locked" => {
            auth_error("Apple locked this account. Unlock it at appleid.apple.com before retrying.")
        }
        "terms_required" => {
            auth_error("Accept Apple's updated Media Services terms before retrying.")
        }
        "verification_failed" => auth_error(
            "The verification code wasn't accepted. Sign in again to request a new code.",
        ),
        "invalid_credentials" | "bad_credentials" => {
            auth_error("Apple rejected your email or password. Check both and try again.")
        }
        _ => auth_error(
            "Apple couldn't verify this account. Check your email, password, and active Apple Music subscription.",
        ),
    }
}

struct AuthChild(Child);

impl AuthChild {
    fn finish(&mut self) -> CoreResult<()> {
        let deadline = Instant::now() + EXIT_TIMEOUT;
        while Instant::now() < deadline {
            match self.0.try_wait() {
                Ok(Some(status)) if status.success() => return Ok(()),
                Ok(None) => thread::sleep(Duration::from_millis(20)),
                _ => return Err(auth_error("Apple Music helper failed to finish sign-in")),
            }
        }
        Err(auth_error(
            "Apple Music helper timed out while saving the profile",
        ))
    }
}

impl Drop for AuthChild {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

// Sign-in replaces a directory. Never treat a general-purpose folder as a profile.
fn validate_profile_target(target: &Path) -> CoreResult<()> {
    let invalid = || auth_error("Choose an empty folder or an existing Apple Music profile.");
    if target.file_name().is_none() {
        return Err(invalid());
    }
    match fs::symlink_metadata(target) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
        Ok(meta) if meta.is_dir() => {}
        _ => return Err(invalid()),
    }
    let empty = fs::read_dir(target)
        .map_err(|_| invalid())?
        .next()
        .is_none();
    if empty
        || ["DEVELOPER_TOKEN", "MUSIC_TOKEN"]
            .iter()
            .all(|name| fs::symlink_metadata(target.join(name)).is_ok_and(|meta| meta.is_file()))
    {
        Ok(())
    } else {
        Err(invalid())
    }
}

struct PendingProfile {
    target: PathBuf,
    staging: PathBuf,
    committed: bool,
}

impl PendingProfile {
    fn create_staging(target: &Path) -> CoreResult<Self> {
        validate_profile_target(target)?;
        let parent = target
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .ok_or_else(|| auth_error("Choose a profile directory inside an existing folder"))?;
        fs::create_dir_all(parent)
            .map_err(|_| auth_error("Could not create the parent folder for the profile"))?;
        let name = target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("profile");
        let nonce = STAGING_NONCE.fetch_add(1, Ordering::Relaxed);
        let staging = parent.join(format!(
            ".{name}.cortland-auth-{}-{nonce}",
            std::process::id()
        ));
        create_private_dir(&staging)?;
        Ok(Self {
            target: target.to_path_buf(),
            staging,
            committed: false,
        })
    }

    fn path(&self) -> &Path {
        &self.staging
    }

    fn preserve(&self, name: &str) -> CoreResult<()> {
        let source = self.target.join(name);
        let destination = self.staging.join(name);
        let failed = || {
            auth_error(
                "Could not preserve the saved playback session. The old profile is unchanged.",
            )
        };
        match fs::symlink_metadata(&source) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Ok(meta) if meta.is_file() => {}
            _ => return Err(failed()),
        }
        let mut input = open_profile_file(&source).map_err(|_| failed())?;
        let mut options = fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o600);
        }
        let mut output = options.open(destination).map_err(|_| failed())?;
        io::copy(&mut input, &mut output).map_err(|_| failed())?;
        output.sync_all().map_err(|_| failed())
    }

    fn commit(mut self, renewing: bool) -> CoreResult<()> {
        // The user can change the destination while verification is pending.
        validate_profile_target(&self.target)?;
        ProfileTokens::load(self.path())?;
        #[cfg(unix)]
        for name in ["DEVELOPER_TOKEN", "MUSIC_TOKEN"] {
            use std::os::unix::fs::PermissionsExt as _;
            open_profile_file(&self.staging.join(name))
                .and_then(|file| file.set_permissions(fs::Permissions::from_mode(0o600)))
                .map_err(|_| auth_error("Could not restrict access to the new profile"))?;
        }
        if !self.target.exists() {
            fs::rename(&self.staging, &self.target)
                .map_err(|_| auth_error("Could not save the authenticated profile"))?;
            self.committed = true;
            return Ok(());
        }

        // Finish copying before the swap so any failure leaves the working profile intact.
        self.preserve("cortland-playback.json")?;
        if renewing {
            // Keep a new device session if the sign-in provider supplied one.
            let session = crate::daap::SESSION_FILE;
            if !self
                .staging
                .join(session)
                .try_exists()
                .map_err(|_| auth_error("Could not check Store session"))?
            {
                self.preserve(session)?;
            }
            for file in [
                "cortland-session.json",
                "cortland-session.playhead-v1",
                "cortland-session.position.json",
            ] {
                self.preserve(file)?;
            }
        }
        let parent = self
            .target
            .parent()
            .ok_or_else(|| auth_error("Could not update the existing profile"))?;
        let name = self
            .target
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("profile");
        let nonce = STAGING_NONCE.fetch_add(1, Ordering::Relaxed);
        let backup = parent.join(format!(
            ".{name}.cortland-backup-{}-{nonce}",
            std::process::id()
        ));
        fs::rename(&self.target, &backup)
            .map_err(|_| auth_error("Could not replace the existing profile"))?;
        if fs::rename(&self.staging, &self.target).is_err() {
            let _ = fs::rename(&backup, &self.target);
            return Err(auth_error("Could not save the authenticated profile"));
        }
        self.committed = true;

        let _ = fs::remove_dir_all(&backup);
        Ok(())
    }
}

impl Drop for PendingProfile {
    fn drop(&mut self) {
        if !self.committed {
            let _ = fs::remove_dir_all(&self.staging);
        }
    }
}

// Operate on the opened file so a link swapped in during sign-in cannot
// redirect a checkpoint copy or permission change to an unrelated file.
pub(super) fn open_profile_file(path: &Path) -> io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = options.open(path)?;
    let metadata = file.metadata()?;
    if !metadata.is_file() {
        return Err(io::ErrorKind::InvalidData.into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if metadata.nlink() != 1 {
            return Err(io::ErrorKind::InvalidData.into());
        }
    }
    Ok(file)
}

fn create_private_dir(path: &Path) -> CoreResult<()> {
    let builder = DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt as _;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    builder
        .create(path)
        .map_err(|_| auth_error("Could not create the staging profile directory"))
}

fn auth_error(message: &str) -> CoreError {
    CoreError::AuthRequired(message.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sign_in_preserves_unrelated_files_even_if_added_during_verification() {
        let root =
            std::env::temp_dir().join(format!("cortland-profile-guard-{}", std::process::id()));
        let target = root.join("subscriber");
        fs::create_dir_all(&target).unwrap();
        let pending = PendingProfile::create_staging(&target).unwrap();
        let document = target.join("notes.txt");
        fs::write(&document, "keep").unwrap();
        assert!(pending.commit(false).is_err());
        assert!(PendingProfile::create_staging(&target).is_err());
        assert!(PendingProfile::create_staging(&document).is_err());
        assert_eq!(fs::read_to_string(&document).unwrap(), "keep");
        #[cfg(unix)]
        {
            let alias = root.join("alias");
            std::os::unix::fs::symlink(&target, &alias).unwrap();
            assert!(PendingProfile::create_staging(&alias).is_err());
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn atomic_profile_swap_preserves_existing_profile_on_drop_and_replaces_on_commit() {
        let root = std::env::temp_dir().join(format!("cortland-auth-swap-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        let target = root.join("subscriber");

        // Initial commit into fresh target.
        let first = PendingProfile::create_staging(&target).unwrap();
        fs::write(first.path().join("DEVELOPER_TOKEN"), "dev-v1").unwrap();
        fs::write(first.path().join("MUSIC_TOKEN"), "music-v1").unwrap();
        first.commit(false).unwrap();
        assert_eq!(check_profile(&target), ProfileStatus::Valid);

        // Failed/dropped re-auth must leave existing profile intact.
        {
            let aborted = PendingProfile::create_staging(&target).unwrap();
            fs::write(aborted.path().join("DEVELOPER_TOKEN"), "dev-broken").unwrap();
        }
        assert_eq!(
            fs::read_to_string(target.join("DEVELOPER_TOKEN")).unwrap(),
            "dev-v1"
        );

        // Successful re-auth replaces tokens atomically and preserves legacy playback settings.
        fs::write(target.join("cortland-playback.json"), "{}").unwrap();
        fs::write(target.join("cortland-session.json"), "queue").unwrap();
        fs::write(target.join("cortland-session.playhead-v1"), "position").unwrap();
        fs::write(target.join(crate::daap::SESSION_FILE), "saved").unwrap();
        let conflict = PendingProfile::create_staging(&target).unwrap();
        fs::write(conflict.path().join("DEVELOPER_TOKEN"), "dev").unwrap();
        fs::write(conflict.path().join("MUSIC_TOKEN"), "music").unwrap();
        fs::write(conflict.path().join("cortland-session.json"), "unexpected").unwrap();
        assert!(conflict.commit(true).is_err());
        assert_eq!(
            fs::read_to_string(target.join("DEVELOPER_TOKEN")).unwrap(),
            "dev-v1"
        );
        let second = PendingProfile::create_staging(&target).unwrap();
        fs::write(second.path().join("DEVELOPER_TOKEN"), "dev-v2").unwrap();
        fs::write(second.path().join("MUSIC_TOKEN"), "music-v2").unwrap();
        second.commit(true).unwrap();

        assert_eq!(
            fs::read_to_string(target.join("DEVELOPER_TOKEN")).unwrap(),
            "dev-v2"
        );
        assert_eq!(
            fs::read_to_string(target.join(crate::daap::SESSION_FILE)).unwrap(),
            "saved"
        );
        assert!(target.join("cortland-playback.json").is_file());
        assert_eq!(
            fs::read_to_string(target.join("cortland-session.json")).unwrap(),
            "queue"
        );
        assert_eq!(
            fs::read_to_string(target.join("cortland-session.playhead-v1")).unwrap(),
            "position"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            for name in [
                "DEVELOPER_TOKEN",
                "MUSIC_TOKEN",
                crate::daap::SESSION_FILE,
                "cortland-session.json",
                "cortland-session.playhead-v1",
                "cortland-playback.json",
            ] {
                assert_eq!(
                    fs::metadata(target.join(name))
                        .unwrap()
                        .permissions()
                        .mode()
                        & 0o077,
                    0
                );
            }
            let linked = PendingProfile::create_staging(&target).unwrap();
            fs::hard_link(
                target.join("DEVELOPER_TOKEN"),
                linked.path().join("DEVELOPER_TOKEN"),
            )
            .unwrap();
            fs::write(linked.path().join("MUSIC_TOKEN"), "music").unwrap();
            assert!(linked.commit(false).is_err());
        }
        let incomplete = PendingProfile::create_staging(&target).unwrap();
        assert!(incomplete.commit(false).is_err());
        assert_eq!(check_profile(&target), ProfileStatus::Valid);
        let other = PendingProfile::create_staging(&target).unwrap();
        fs::write(other.path().join("DEVELOPER_TOKEN"), "dev-v3").unwrap();
        fs::write(other.path().join("MUSIC_TOKEN"), "music-v3").unwrap();
        other.commit(false).unwrap();
        assert!(!target.join(crate::daap::SESSION_FILE).exists());
        assert!(!target.join("cortland-session.json").exists());
        assert!(!target.join("cortland-session.playhead-v1").exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn check_profile_classifies_missing_invalid_and_expired_profiles() {
        let root =
            std::env::temp_dir().join(format!("cortland-auth-status-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let missing = root.join("missing");
        assert_eq!(check_profile(&missing), ProfileStatus::Missing);

        fs::create_dir_all(&missing).unwrap();
        assert_eq!(check_profile(&missing), ProfileStatus::Invalid);

        // Expired JWT: {"exp":1000} -> eyJleHAiOjEwMDB9
        fs::write(
            missing.join("DEVELOPER_TOKEN"),
            "eyJhbGciOiJFUzI1NiJ9.eyJleHAiOjEwMDB9.sig",
        )
        .unwrap();
        fs::write(missing.join("MUSIC_TOKEN"), "music-token").unwrap();
        assert_eq!(check_profile(&missing), ProfileStatus::Expired);
        let _ = fs::remove_dir_all(&root);
    }
}
