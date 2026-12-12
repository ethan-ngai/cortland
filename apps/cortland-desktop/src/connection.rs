//! Serialize desktop account changes across windows and processes. Keep the
//! lock beside the connection file because a save replaces the file itself.
use crate::{AppleSetup, preferences};
use cortland_core::{CoreError, CoreResult};
use std::{fs, path::Path};

pub(super) fn verify(path: &Path, expected: Option<&AppleSetup>) -> CoreResult<()> {
    if preferences::load::<AppleSetup>(path)?.as_ref() != expected {
        return Err(CoreError::Settings(
            "The saved account changed in another window. Reopen Cortland.".into(),
        ));
    }
    Ok(())
}

pub(super) struct Edit<'a> {
    path: &'a Path,
    expected: Option<&'a AppleSetup>,
    lock: fs::File,
}

impl Drop for Edit<'_> {
    fn drop(&mut self) {
        // A concurrent process launch can briefly retain a duplicate descriptor.
        // End ownership with the edit even if that descriptor is still open.
        let _ = self.lock.unlock();
    }
}

impl<'a> Edit<'a> {
    pub(super) fn begin(path: &'a Path, expected: Option<&'a AppleSetup>) -> CoreResult<Self> {
        let failed = |err| preferences::io_error("lock", path, err);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(failed)?;
        }
        let lock =
            preferences::open_local_file(&path.with_extension("lock"), true).map_err(failed)?;
        lock.try_lock().map_err(|err| match err {
            fs::TryLockError::WouldBlock => CoreError::Settings(
                "Another Cortland window is changing accounts. Finish there and try again.".into(),
            ),
            fs::TryLockError::Error(error) => failed(error),
        })?;
        let edit = Self {
            path,
            expected,
            lock,
        };
        verify(path, expected)?;
        Ok(edit)
    }

    pub(super) fn login_target(
        &self,
        mut setup: AppleSetup,
        email: &str,
        managed: bool,
    ) -> CoreResult<AppleSetup> {
        // Editing runtime paths can clear the form's original account hint.
        // Resolve aliases before allowing the helper to replace an existing folder.
        if let Some(saved) = self.expected
            && (setup.profile == saved.profile
                || matches!(
                    (setup.profile.canonicalize(), saved.profile.canonicalize()),
                    (Ok(selected), Ok(active)) if selected == active
                ))
        {
            setup.account_email.clone_from(&saved.account_email);
        }
        if setup
            .account_email
            .as_ref()
            .is_some_and(|previous| !previous.trim().eq_ignore_ascii_case(email.trim()))
        {
            if managed {
                return Err(CoreError::Settings(
                    "Use a different profile folder for another Apple Account.".into(),
                ));
            }
            return Ok(setup.fresh_account());
        }
        Ok(setup)
    }

    pub(super) fn commit(self, next: &AppleSetup) -> CoreResult<()> {
        // Recheck after authentication in case the file was edited outside Cortland.
        verify(self.path, self.expected)?;
        if self.expected != Some(next) {
            preferences::save(self.path, next)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::AccountAction;
    use std::io::{self, BufRead, Read, Write};
    use std::process::{Command, Stdio};

    fn fixture(root: &Path) -> AppleSetup {
        AppleSetup {
            helper: root.join("helper"),
            runtime: root.join("runtime"),
            profile: root.join("profile"),
            storefront: Some("us".into()),
            account_email: Some("alice@example.test".into()),
        }
    }

    #[test]
    fn dropping_an_edit_releases_the_lock_even_with_a_duplicate_handle() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("account.json");
        let edit = Edit::begin(&path, None).unwrap();
        let _duplicate = edit.lock.try_clone().unwrap();
        assert!(Edit::begin(&path, None).is_err());
        drop(edit);
        Edit::begin(&path, None).unwrap();
    }

    #[test]
    fn stale_forms_cannot_restore_a_disconnected_account_or_replace_a_new_login() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("config/account.json");
        let original = fixture(root.path());
        Edit::begin(&path, None).unwrap().commit(&original).unwrap();
        assert!(Edit::begin(&path, None).is_err());
        original
            .leave_saved_account(AccountAction::Disconnect, &path)
            .unwrap();
        assert!(verify(&path, Some(&original)).is_err());
        assert!(Edit::begin(&path, Some(&original)).is_err());

        let disconnected = preferences::load::<AppleSetup>(&path).unwrap().unwrap();
        let replacement = disconnected.fresh_account();
        let pending = Edit::begin(&path, Some(&disconnected)).unwrap();
        // A settings writer outside Cortland doesn't participate in locking.
        preferences::save(&path, &replacement).unwrap();
        assert!(pending.commit(&original).is_err());
        verify(&path, Some(&replacement)).unwrap();
    }

    #[test]
    fn removing_the_connection_during_login_does_not_recreate_it() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("account.json");
        let original = fixture(root.path());
        preferences::save(&path, &original).unwrap();
        let pending = Edit::begin(&path, Some(&original)).unwrap();
        fs::remove_file(&path).unwrap();
        assert!(pending.commit(&original.fresh_account()).is_err());
        verify(&path, None).unwrap();
    }

    #[test]
    fn selecting_the_saved_directory_again_preserves_renewal_and_isolates_account_changes() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("account.json");
        let original = fixture(root.path());
        fs::create_dir(&original.profile).unwrap();
        fs::create_dir(root.path().join("other")).unwrap();
        preferences::save(&path, &original).unwrap();
        let edit = Edit::begin(&path, Some(&original)).unwrap();
        let mut selected = original.fresh_account();
        selected.profile = root.path().join("other/../profile");
        let renewal = edit
            .login_target(selected.clone(), "ALICE@example.test", false)
            .unwrap();
        assert_eq!(renewal.account_email, original.account_email);
        let different = edit
            .login_target(selected.clone(), "bob@example.test", false)
            .unwrap();
        assert_ne!(different.profile, selected.profile);
        assert!(!different.profile.exists());
        assert!(different.account_email.is_none());
        assert!(
            edit.login_target(selected, "bob@example.test", true)
                .is_err()
        );
        drop(edit);
        verify(&path, Some(&original)).unwrap();
    }

    #[test]
    fn competing_disconnect_is_rejected_until_the_sign_in_process_exits() {
        const CHILD: &str = "CORTLAND_TEST_CONNECTION_LOCK";
        if let Some(directory) = std::env::var_os(CHILD) {
            let root = Path::new(&directory);
            let path = root.join("account.json");
            let original = fixture(root);
            let _edit = Edit::begin(&path, Some(&original)).unwrap();
            println!("connection locked");
            io::stdout().flush().unwrap();
            let _ = io::stdin().read(&mut [0]);
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("account.json");
        let original = fixture(root.path());
        preferences::save(&path, &original).unwrap();
        let mut child = Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "connection::tests::competing_disconnect_is_rejected_until_the_sign_in_process_exits", "--nocapture"])
            .env(CHILD, root.path())
            .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let ready = io::BufReader::new(child.stdout.take().unwrap())
            .lines()
            .any(|line| line.unwrap().contains("connection locked"));
        let result = original.leave_saved_account(AccountAction::Disconnect, &path);
        let _ = child.kill();
        let status = child.wait().unwrap();
        assert!(ready && !status.success());
        assert!(
            matches!(result, Err(CoreError::Settings(reason)) if reason.contains("changing accounts"))
        );
        verify(&path, Some(&original)).unwrap();
        original
            .leave_saved_account(AccountAction::Disconnect, &path)
            .unwrap();
        assert!(verify(&path, Some(&original)).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn lock_file_rejects_symlinks_and_hard_links_without_changing_the_target() {
        let root = tempfile::tempdir().unwrap();
        let path = root.path().join("account.json");
        let lock = path.with_extension("lock");
        let unrelated = root.path().join("other");
        fs::write(&unrelated, "unchanged").unwrap();
        std::os::unix::fs::symlink(&unrelated, &lock).unwrap();
        assert!(Edit::begin(&path, None).is_err());
        fs::remove_file(&lock).unwrap();
        fs::hard_link(&unrelated, &lock).unwrap();
        assert!(Edit::begin(&path, None).is_err());
        assert_eq!(fs::read_to_string(&unrelated).unwrap(), "unchanged");
    }
}
