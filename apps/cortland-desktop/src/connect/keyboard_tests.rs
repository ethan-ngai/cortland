use super::{AppleSetup, ConnectLaunch, ConnectWindow, Phase, open_form};
use gpui_kit::{
    AnyWindowHandle, AppContext, Entity, Focusable, TestAppContext, test::TestWindowExt,
};

fn form(
    cx: &mut TestAppContext,
    setup: Option<AppleSetup>,
) -> (AnyWindowHandle, Entity<ConnectWindow>) {
    let launch = ConnectLaunch {
        fixture: setup.is_none(),
        setup,
        saved: None,
        notice: None,
        reauth: false,
    };
    let form = cx.update(|cx| {
        gpui_kit::init(cx);
        open_form(launch, cx).unwrap()
    });
    cx.run_until_parked();
    form
}

#[gpui_kit::test]
fn credential_controls_are_keyboard_operable(cx: &mut TestAppContext) {
    let (handle, view) = form(cx, None);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        assert!(
            view.read(cx)
                .email
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        window.input("fixture@example.test", cx);
        window.press("tab", cx);
        window.press("enter", cx);
        assert!(matches!(view.read(cx).phase, Phase::Password));
        assert!(
            view.read(cx)
                .password
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        window.input("sample", cx);
        assert_eq!(view.read(cx).password.read(cx).value().as_ref(), "sample");
        window.press("tab", cx);
        window.press("space", cx);
        assert!(view.read(cx).show_password);
        window.press("enter", cx);
        assert!(!view.read(cx).show_password);
        window.press("shift-tab", cx);
        assert!(
            view.read(cx)
                .password
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn runtime_back_restores_focus_and_invalid_path_refocuses_helper(cx: &mut TestAppContext) {
    let root = tempfile::tempdir().unwrap();
    let (handle, view) = form(
        cx,
        Some(AppleSetup {
            helper: std::env::current_exe().unwrap(),
            runtime: root.path().to_owned(),
            profile: root.path().join("profile"),
            storefront: None,
            account_email: None,
        }),
    );
    cx.update_window(handle, |_, window, cx| {
        // The disabled email arrow must be skipped.
        window.press("tab", cx);
        window.press("enter", cx);
        assert!(matches!(view.read(cx).phase, Phase::RuntimeSetup));
        assert!(
            view.read(cx)
                .helper_path
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        view.read(cx)
            .helper_path
            .clone()
            .update(cx, |field, cx| field.set_value("", window, cx));
    })
    .unwrap();
    for _ in 0..3 {
        cx.update_window(handle, |_, window, cx| window.press("enter", cx))
            .unwrap();
        cx.run_until_parked();
    }
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(
            view.read(cx).error.as_deref(),
            Some(super::text::HELPER_MISSING.text())
        );
        assert!(
            view.read(cx)
                .helper_path
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        window.press("escape", cx);
        assert!(matches!(view.read(cx).phase, Phase::Email));
        assert!(
            view.read(cx)
                .email
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
        window.input("fixture@example.test", cx);
        window.press("tab", cx);
        window.press("enter", cx);
        window.input("sample", cx);
        window.press("tab", cx);
        window.press("space", cx);
        assert!(view.read(cx).show_password);
        window.press("tab", cx);
        window.press("tab", cx);
        window.press("enter", cx);
        assert!(matches!(view.read(cx).phase, Phase::RuntimeSetup));
        window.press("escape", cx);
        assert!(!view.read(cx).show_password);
        assert!(
            view.read(cx)
                .password
                .read(cx)
                .focus_handle(cx)
                .is_focused(window)
        );
    })
    .unwrap();
}

#[gpui_kit::test]
fn verification_rejects_letters_submits_once_and_handles_escape(cx: &mut TestAppContext) {
    let (handle, view) = form(cx, None);
    let canceled = super::Arc::new(super::AtomicBool::new(false));
    let (to, codes) = super::mpsc::channel();
    cx.update_window(handle, |_, window, cx| {
        view.update(cx, |view, cx| {
            view.canceled = Some(canceled.clone());
            view.update(super::Update::Verification { to, attempt: 1 }, window, cx);
        });
        window.input("1a2345", cx);
        assert_eq!(view.read(cx).code.read(cx).value().as_ref(), "12345");
        assert!(codes.try_recv().is_err());
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| window.input("6", cx))
        .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        assert_eq!(codes.try_recv().unwrap().as_str(), "123456");
        assert!(codes.try_recv().is_err());
        assert!(view.read(cx).code.read(cx).value().is_empty());
        let (to, _) = super::mpsc::channel();
        view.update(cx, |view, cx| {
            view.update(super::Update::Verification { to, attempt: 2 }, window, cx)
        });
        assert_eq!(
            view.read(cx).error.as_deref(),
            Some(super::text::RETRY.text())
        );
        window.input("12", cx);
        window.press("escape", cx);
        assert!(canceled.load(super::Ordering::Relaxed));
        assert!(matches!(view.read(cx).phase, Phase::Canceling));
        assert!(view.read(cx).code.read(cx).value().is_empty());
    })
    .unwrap();
}

#[gpui_kit::test]
fn back_masks_and_discards_password_and_invalid_email_recovers(cx: &mut TestAppContext) {
    let (handle, view) = form(cx, None);
    cx.update_window(handle, |_, window, cx| {
        window.render_frame(cx);
        window.input("fixture", cx);
        window.press("tab", cx);
        window.press("enter", cx);
        assert!(matches!(view.read(cx).phase, Phase::Email));
        assert!(view.read(cx).error.is_some());
        window.press("shift-tab", cx);
        window.input("@example.test", cx);
    })
    .unwrap();
    cx.run_until_parked();
    cx.update_window(handle, |_, window, cx| {
        assert!(view.read(cx).error.is_none());
        window.press("tab", cx);
        window.press("enter", cx);
        window.input("sample", cx);
        window.press("tab", cx);
        window.press("space", cx);
        assert!(view.read(cx).show_password);
        window.press("escape", cx);
        assert!(matches!(view.read(cx).phase, Phase::Email));
        assert!(view.read(cx).password.read(cx).value().is_empty());
        assert!(!view.read(cx).show_password);
        window.press("escape", cx);
        assert!(matches!(view.read(cx).phase, Phase::Welcome));
        window.press("enter", cx);
        assert!(matches!(view.read(cx).phase, Phase::Password));
    })
    .unwrap();
}

#[test]
fn formatted_codes_accept_separators_but_not_arbitrary_text() {
    for raw in ["123 456", "123-456", "123\u{202f}456"] {
        assert!(super::valid_code_input(raw));
        assert_eq!(super::code_digits(raw), "123456");
    }
    assert!(!super::valid_code_input("1234567"));
    assert!(!super::valid_code_input("a123456"));
}
