//! Serialize desktop account changes across windows and processes. Keep the
//! lock beside the connection file because a save replaces the file itself.
use crate::{AppleSetup, preferences};
use cortland_core::{CoreError, CoreResult};
use cortland_ui::CortlandApp;
use gpui_kit::Context;
use notify::{RecursiveMode, Watcher};
use std::{fs, path::Path, sync::Arc, time::Duration};

// Watch the parent because committing a connection replaces the file. Only
// re-read the saved setup on the background executor, never on the UI thread.
fn watch_changes(
    path: &Path,
    wake: async_channel::Sender<()>,
) -> Option<notify::RecommendedWatcher> {
    let name = path.file_name()?.to_owned();
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        if event.map_or(true, |event| {
            event.need_rescan()
                || (!event.kind.is_access()
                    && event.paths.iter().any(|p| p.file_name() == Some(&name)))
        }) {
            let _ = wake.try_send(());
        }
    })
    .ok()?;
    watcher
        .watch(path.parent()?, RecursiveMode::NonRecursive)
        .ok()?;
    Some(watcher)
}

pub(super) fn attach_account(
    setup: AppleSetup,
    player: &mut CortlandApp,
    cx: &mut Context<CortlandApp>,
) {
    let setup = Arc::new(setup);
    let current = setup.clone();
    let managed = std::env::var_os("CORTLAND_APPLE_PROFILE_DIR").is_some();
    player.set_account_handler(managed, Some(setup.profile.clone()), move |action| {
        current.leave_account(action)
    });
    if managed {
        return;
    }
    cx.spawn(async move |app, cx| {
        let (wake, changes) = async_channel::bounded(1);
        let watcher = cx
            .background_executor()
            .spawn(async move { watch_changes(&preferences::connection_path().ok()?, wake) })
            .await;
        let mut errors = 0;
        // Check immediately after registration to close the startup race. Keep
        // a periodic check in case the OS loses an event or replaces the parent.
        while app.upgrade().is_some() {
            let expected = setup.clone();
            let active = cx
                .background_executor()
                .spawn(
                    async move { matches_saved(&preferences::connection_path()?, Some(&expected)) },
                )
                .await;
            match active {
                Ok(true) => errors = 0,
                // Retry transient read failures, but do not keep playing
                // indefinitely if the saved identity can no longer be verified.
                Err(_) if errors < 2 => {
                    errors += 1;
                    cx.background_executor()
                        .timer(Duration::from_millis(250))
                        .await;
                    continue;
                }
                Ok(false) | Err(_) => {
                    let _ = app.update(cx, |_, cx| cx.quit());
                    return;
                }
            }
            if watcher.is_some() && !changes.is_closed() {
                futures_lite::future::or(
                    async {
                        let _ = changes.recv().await;
                    },
                    cx.background_executor().timer(Duration::from_secs(30)),
                )
                .await;
            } else {
                cx.background_executor().timer(Duration::from_secs(2)).await;
            }
        }
    })
    .detach();
}

fn matches_saved(path: &Path, expected: Option<&AppleSetup>) -> CoreResult<bool> {
    Ok(preferences::load::<AppleSetup>(path)?.as_ref() == expected)
}

pub(super) fn verify(path: &Path, expected: Option<&AppleSetup>) -> CoreResult<()> {
    if !matches_saved(path, expected)? {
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
    use cortland_ui::app::AccountAction;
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
    fn saved_player_detects_disconnect_in_another_process() {
        const CHILD: &str = "CORTLAND_TEST_DISCONNECT_PROFILE";
        if let Some(directory) = std::env::var_os(CHILD) {
            let root = Path::new(&directory);
            fixture(root)
                .leave_saved_account(AccountAction::Disconnect, &root.join("account.json"))
                .unwrap();
            return;
        }
        let root = tempfile::tempdir().unwrap();
        let original = fixture(root.path());
        let path = root.path().join("account.json");
        preferences::save(&path, &original).unwrap();
        let (wake, changes) = async_channel::bounded(1);
        let _watcher = watch_changes(&path, wake).expect("watch temporary account directory");
        drop(Edit::begin(&path, Some(&original)).unwrap());
        assert!(matches_saved(&path, Some(&original)).unwrap());
        let status = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "connection::tests::saved_player_detects_disconnect_in_another_process",
            ])
            .env(CHILD, root.path())
            .stdout(Stdio::null())
            .status()
            .unwrap();
        assert!(status.success());
        let deadline = std::time::Instant::now() + Duration::from_secs(5);
        while changes.try_recv().is_err() {
            assert!(
                std::time::Instant::now() < deadline,
                "missed atomic connection replacement"
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(!matches_saved(&path, Some(&original)).unwrap());
        let disconnected = preferences::load::<AppleSetup>(&path).unwrap().unwrap();
        assert!(matches_saved(&path, Some(&disconnected)).unwrap());
        fs::remove_file(&path).unwrap();
        assert!(!matches_saved(&path, Some(&disconnected)).unwrap());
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
