use std::{
    env,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc,
    },
    thread,
    time::{Duration, Instant},
};

use cortland_audio::streaming::AuthStage;
use cortland_core::{ArtworkPalette, CoreError, CoreResult};
use cortland_ui::{
    AppearanceMode, CortlandTheme,
    assets::CortlandIcon,
    components::glass::icon,
    loading_indicator, sign_in as text,
    theme::{TRAFFIC_LIGHT_INSET, display_font, tabular_sans_font, ui_font},
};
use gpui_kit::{
    base::{
        Spring, h_flex,
        input::{InputAccessibility, InputEvent, InputState},
        spring, v_flex,
    },
    component::input::Input,
    prelude::FluentBuilder as _,
    *,
};
use zeroize::Zeroizing;

use crate::{AppleSetup, ConnectLaunch, Services, app_window_defaults, open_player};

const FOCUS_SPRING: Spring = Spring::new(Duration::from_millis(150)).with_damping(0.92);
const BUTTON_SPRING: Spring = Spring::new(Duration::from_millis(170)).with_damping(0.72);
const REVEAL_SPRING: Spring = Spring::new(Duration::from_millis(220)).with_damping(0.86);

pub(crate) fn open(launch: ConnectLaunch, cx: &mut App) -> gpui_kit::Result<()> {
    open_form(launch, cx).map(|_| ())
}

fn open_form(
    launch: ConnectLaunch,
    cx: &mut App,
) -> gpui_kit::Result<(AnyWindowHandle, Entity<ConnectWindow>)> {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::centered(None, size(px(420.), px(468.)), cx)),
        titlebar: Some(TitlebarOptions {
            title: Some("Cortland".into()),
            appears_transparent: true,
            traffic_light_position: Some(point(TRAFFIC_LIGHT_INSET, TRAFFIC_LIGHT_INSET)),
        }),
        window_background: WindowBackgroundAppearance::Blurred,
        is_resizable: false,
        ..app_window_defaults()
    };
    open_window(options, cx, |window, cx| {
        sync_appearance(window, cx);
        cx.new(|cx| ConnectWindow::new(launch, window, cx))
    })
}

type Code = Zeroizing<String>;

enum Phase {
    RuntimeSetup,
    Email,
    Password,
    Waiting(AuthStage),
    Verification(mpsc::Sender<Code>),
    Canceling,
}

enum Update {
    Stage(AuthStage),
    Verification {
        to: mpsc::Sender<Code>,
        attempt: u32,
    },
    Finished(CoreResult<Services>),
}

#[derive(Default, Clone, Copy)]
struct HoverPress {
    hovered: bool,
    pressed: bool,
}

struct ConnectWindow {
    saved: Option<Box<AppleSetup>>,
    setup: Option<AppleSetup>,
    reauth: bool,
    fixture: bool,
    email: Entity<InputState>,
    password: Entity<InputState>,
    show_password: bool,
    code: Entity<InputState>,
    helper_path: Entity<InputState>,
    runtime_path: Entity<InputState>,
    profile_path: Entity<InputState>,
    phase: Phase,
    canceled: Option<Arc<AtomicBool>>,
    notice: Option<String>,
    error: Option<String>,
    transition: usize,
    auto_submitted_code: bool,
}

impl ConnectWindow {
    fn new(launch: ConnectLaunch, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let initial_theme = theme_for_window(window, cx);
        let initial_email = launch
            .setup
            .as_ref()
            .and_then(|s| s.account_email.clone())
            .unwrap_or_default();
        let initial_helper = launch
            .setup
            .as_ref()
            .map(|s| s.helper.to_string_lossy().into_owned())
            .unwrap_or_default();
        let initial_runtime = launch
            .setup
            .as_ref()
            .map(|s| s.runtime.to_string_lossy().into_owned())
            .unwrap_or_default();
        let initial_profile = launch
            .setup
            .as_ref()
            .map(|s| s.profile.to_string_lossy().into_owned())
            .unwrap_or_else(default_profile_path_string);

        let email = make_input(
            text::ACCOUNT.text(),
            text::ACCOUNT.text(),
            false,
            319,
            &initial_email,
            initial_theme,
            window,
            cx,
        );
        let password = make_input(
            text::PASSWORD.text(),
            text::PASSWORD.text(),
            true,
            700,
            "",
            initial_theme,
            window,
            cx,
        );
        let code = make_input(
            text::CODE.text(),
            text::CODE.text(),
            true,
            6,
            "",
            initial_theme,
            window,
            cx,
        );
        code.update(cx, |input, cx| {
            input.set_validator(
                |value, _| value.len() <= 6 && value.bytes().all(|byte| byte.is_ascii_digit()),
                cx,
            );
        });

        let helper_path = make_input(
            text::HELPER_PATH.text(),
            "/path/to/native-helper",
            false,
            1024,
            &initial_helper,
            initial_theme,
            window,
            cx,
        );
        let runtime_path = make_input(
            text::RUNTIME_PATH.text(),
            "/path/to/runtime",
            false,
            1024,
            &initial_runtime,
            initial_theme,
            window,
            cx,
        );
        let profile_path = make_input(
            text::PROFILE_PATH.text(),
            "/path/to/profile",
            false,
            1024,
            &initial_profile,
            initial_theme,
            window,
            cx,
        );

        let all_inputs = [
            email.clone(),
            password.clone(),
            code.clone(),
            helper_path.clone(),
            runtime_path.clone(),
            profile_path.clone(),
        ];

        cx.observe_window_appearance(window, {
            let inputs = all_inputs.clone();
            move |_, window, cx| {
                sync_appearance(window, cx);
                let theme = theme_for_window(window, cx);
                for input in &inputs {
                    input.update(cx, |state, _| {
                        state.set_editor_style(theme.search_input_style());
                    });
                }
                cx.notify();
            }
        })
        .detach();

        for input in &all_inputs {
            let focus = input.read(cx).focus_handle(cx);
            cx.on_focus_in(&focus, window, |_, _, cx| cx.notify())
                .detach();
            cx.on_blur(&focus, window, |_, _, cx| cx.notify()).detach();
            cx.subscribe_in(
                input,
                window,
                |this, input, event: &InputEvent, window, cx| match event {
                    InputEvent::PressEnter { .. } if *input == this.email => {
                        this.advance_from_email(window, cx);
                    }
                    InputEvent::PressEnter { .. } if *input == this.helper_path => {
                        this.runtime_path
                            .update(cx, |field, cx| field.focus(window, cx));
                    }
                    InputEvent::PressEnter { .. } if *input == this.runtime_path => {
                        this.profile_path
                            .update(cx, |field, cx| field.focus(window, cx));
                    }
                    InputEvent::PressEnter { .. } => this.submit(window, cx),
                    InputEvent::Change if *input == this.code => {
                        let value = this.code.read(cx).value();
                        if value.len() == 6
                            && value.bytes().all(|b| b.is_ascii_digit())
                            && matches!(this.phase, Phase::Verification(_))
                            && !this.auto_submitted_code
                        {
                            this.auto_submitted_code = true;
                            this.submit(window, cx);
                        } else if value.len() < 6 {
                            this.auto_submitted_code = false;
                            cx.notify();
                        }
                    }
                    InputEvent::Change => cx.notify(),
                    _ => {}
                },
            )
            .detach();
        }

        let needs_runtime = !launch.fixture
            && !launch
                .setup
                .as_ref()
                .is_some_and(AppleSetup::runtime_available);
        let initial_phase = if needs_runtime {
            Phase::RuntimeSetup
        } else if initial_email.is_empty() {
            Phase::Email
        } else {
            Phase::Password
        };
        let initial_focus = match initial_phase {
            Phase::RuntimeSetup => helper_path.clone(),
            Phase::Email => email.clone(),
            _ => password.clone(),
        };
        window.defer(cx, move |window, cx| {
            initial_focus.update(cx, |field, cx| field.focus(window, cx));
        });

        Self {
            saved: launch.saved,
            setup: launch.setup,
            reauth: launch.reauth,
            fixture: launch.fixture,
            email,
            password,
            show_password: false,
            code,
            helper_path,
            runtime_path,
            profile_path,
            phase: initial_phase,
            canceled: None,
            notice: launch.notice,
            error: None,
            transition: 0,
            auto_submitted_code: false,
        }
    }

    fn toggle_password_visibility(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.show_password = !self.show_password;
        let masked = !self.show_password;
        self.password.update(cx, |field, cx| {
            field.set_masked(masked, window, cx);
        });
        cx.notify();
    }

    fn advance_from_email(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let email = self.email.read(cx).value();
        if email.trim().is_empty() {
            self.error = Some(text::EMAIL_REQUIRED.text().into());
            cx.notify();
            return;
        }
        self.error = None;
        if matches!(self.phase, Phase::Email) {
            self.set_phase(Phase::Password, cx);
        }
        self.password
            .update(cx, |field, cx| field.focus(window, cx));
    }

    fn open_runtime_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.phase, Phase::Waiting(_) | Phase::Canceling) {
            return;
        }
        self.error = None;
        // A revealed password must not reappear after visiting another screen.
        if self.show_password {
            self.toggle_password_visibility(window, cx);
        }
        self.set_phase(Phase::RuntimeSetup, cx);
        self.helper_path
            .update(cx, |field, cx| field.focus(window, cx));
    }

    fn save_runtime_setup(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let helper = resolve_path(self.helper_path.read(cx).value().trim());
        let runtime = resolve_path(self.runtime_path.read(cx).value().trim());
        let profile = resolve_path(self.profile_path.read(cx).value().trim());

        if !helper.is_file() {
            self.error = Some(text::HELPER_MISSING.text().into());
            self.helper_path
                .update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
            return;
        }
        if !runtime.is_dir() {
            self.error = Some(text::RUNTIME_MISSING.text().into());
            self.runtime_path
                .update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
            return;
        }
        if profile.as_os_str().is_empty() {
            self.error = Some(text::PROFILE_REQUIRED.text().into());
            self.profile_path
                .update(cx, |field, cx| field.focus(window, cx));
            cx.notify();
            return;
        }

        let existing = self.setup.as_ref().filter(|setup| setup.profile == profile);
        let next = AppleSetup {
            helper,
            runtime,
            profile,
            storefront: existing.and_then(|s| s.storefront.clone()),
            account_email: existing.and_then(|s| s.account_email.clone()),
        };
        // Validate the paths now. Commit only after authentication and player setup.
        if let Err(error) = next.sign_in() {
            self.error = Some(sign_in_error(error));
            cx.notify();
            return;
        }
        self.setup = Some(next);
        self.error = None;
        self.notice = None;

        self.focus_credentials(window, cx);
    }

    fn focus_credentials(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.email.read(cx).value().trim().is_empty() {
            self.set_phase(Phase::Email, cx);
            self.email.update(cx, |field, cx| field.focus(window, cx));
        } else {
            self.set_phase(Phase::Password, cx);
            self.password
                .update(cx, |field, cx| field.focus(window, cx));
        }
    }

    fn launch_demo(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.canceled {
            cancel.store(true, Ordering::Relaxed);
        }
        if Services::demo().is_ok_and(|services| open_player(services, cx).is_ok()) {
            window.remove_window();
        } else {
            self.error = Some(text::DEMO_FAILED.text().into());
            cx.notify();
        }
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.error = None;
        match &self.phase {
            Phase::RuntimeSetup => self.save_runtime_setup(window, cx),
            Phase::Email => self.advance_from_email(window, cx),
            Phase::Password => {
                let email_raw = self.email.read(cx).value().trim().to_string();
                let email = Zeroizing::new(email_raw);
                let password = Zeroizing::new(self.password.read(cx).value().to_string());
                if email.is_empty() {
                    self.error = Some(text::EMAIL_REQUIRED.text().into());
                    self.email.update(cx, |field, cx| field.focus(window, cx));
                    cx.notify();
                    return;
                }
                if password.is_empty() {
                    self.error = Some(text::PASSWORD_REQUIRED.text().into());
                    self.password
                        .update(cx, |field, cx| field.focus(window, cx));
                    cx.notify();
                    return;
                }
                if self.fixture {
                    self.show_password = false;
                    self.password.update(cx, |field, cx| {
                        field.set_masked(true, window, cx);
                        field.set_value("", window, cx);
                    });
                    self.start_fixture(password, window, cx);
                    return;
                }
                let Some(setup) = self.setup.clone() else {
                    self.open_runtime_setup(window, cx);
                    return;
                };
                if !setup.runtime_available() {
                    self.open_runtime_setup(window, cx);
                    self.error = Some(text::PATHS_REQUIRED.text().into());
                    return;
                }
                self.show_password = false;
                self.password.update(cx, |field, cx| {
                    field.set_masked(true, window, cx);
                    field.set_value("", window, cx);
                });
                self.start(setup, email, password, window, cx);
            }
            Phase::Verification(to) => {
                let code = Zeroizing::new(self.code.read(cx).value().trim().to_string());
                if code.len() != 6 || !code.bytes().all(|byte| byte.is_ascii_digit()) {
                    self.auto_submitted_code = false;
                    self.error = Some(text::CODE_REQUIRED.text().into());
                    cx.notify();
                    return;
                }
                self.code
                    .update(cx, |field, cx| field.set_value("", window, cx));
                if to.send(code).is_err() {
                    if let Some(cancel) = &self.canceled {
                        cancel.store(true, Ordering::Relaxed);
                    }
                    self.error = Some(text::EXPIRED.text().into());
                }
                self.set_phase(Phase::Waiting(AuthStage::VerifyingCode), cx);
            }
            Phase::Waiting(_) | Phase::Canceling => {}
        }
    }

    fn start(
        &mut self,
        setup: AppleSetup,
        email: Zeroizing<String>,
        password: Zeroizing<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let canceled = Arc::new(AtomicBool::new(false));
        let cancel_worker = canceled.clone();
        let (send, updates) = async_channel::unbounded();
        let saved = self.saved.clone();
        let started = thread::Builder::new()
            .name("cortland-sign-in".into())
            .spawn(move || {
                let stage_sender = send.clone();
                let attempt_counter = std::cell::Cell::new(0_u32);
                let result = (|| {
                    let path = crate::preferences::connection_path()?;
                    let edit = crate::connection::Edit::begin(&path, saved.as_deref())?;
                    let mut setup = edit.login_target(
                        setup,
                        &email,
                        env::var_os("CORTLAND_APPLE_PROFILE_DIR").is_some(),
                    )?;
                    let login = setup.sign_in()?;
                    setup.account_email = Some(email.to_string());
                    login.authenticate_with_progress(
                        email,
                        password,
                        |stage| {
                            if let AuthStage::WaitingForCode { attempt } = stage {
                                attempt_counter.set(attempt);
                            }
                            let _ = stage_sender.send_blocking(Update::Stage(stage));
                        },
                        || request_code(&send, attempt_counter.get().max(1), &cancel_worker),
                        &cancel_worker,
                    )?;
                    let services = setup.services()?;
                    if cancel_worker.load(Ordering::Relaxed) {
                        return Err(canceled_error());
                    }
                    edit.commit(&setup)?;
                    Ok(services)
                })();
                let _ = send.send_blocking(Update::Finished(result));
            });
        if started.is_err() {
            self.error = Some(text::START_FAILED.text().into());
            cx.notify();
            return;
        }
        self.spawn_worker_listener(canceled, updates, window, cx);
    }

    fn start_fixture(
        &mut self,
        password: Zeroizing<String>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        let canceled = Arc::new(AtomicBool::new(false));
        let cancel_worker = canceled.clone();
        let (send, updates) = async_channel::unbounded();
        let started = thread::Builder::new()
            .name("cortland-sign-in-fixture".into())
            .spawn(move || {
                let result = run_fixture_auth(&password, &send, &cancel_worker)
                    .and_then(|()| Services::demo());
                let _ = send.send_blocking(Update::Finished(result));
            });
        if started.is_err() {
            self.error = Some(text::START_FAILED.text().into());
            cx.notify();
            return;
        }
        self.spawn_worker_listener(canceled, updates, window, cx);
    }

    fn spawn_worker_listener(
        &mut self,
        canceled: Arc<AtomicBool>,
        updates: async_channel::Receiver<Update>,
        window: &Window,
        cx: &mut Context<Self>,
    ) {
        self.canceled = Some(canceled);
        self.notice = None;
        self.auto_submitted_code = false;
        self.set_phase(Phase::Waiting(AuthStage::Starting), cx);
        cx.spawn_in(window, async move |view, cx| {
            while let Ok(update) = updates.recv().await {
                if view
                    .update_in(cx, |this, window, cx| this.update(update, window, cx))
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn update(&mut self, event: Update, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Update::Stage(stage) => {
                if matches!(self.phase, Phase::Waiting(_)) {
                    self.phase = Phase::Waiting(stage);
                    cx.notify();
                }
            }
            Update::Verification { to, attempt } => {
                if !matches!(self.phase, Phase::Canceling) {
                    self.auto_submitted_code = false;
                    self.error = (attempt > 1).then(|| text::RETRY.text().into());
                    self.set_phase(Phase::Verification(to), cx);
                    self.code.update(cx, |field, cx| {
                        field.set_value("", window, cx);
                        field.focus(window, cx);
                    });
                }
            }
            Update::Finished(result) => {
                let was_canceled = matches!(self.phase, Phase::Canceling);
                self.canceled = None;
                self.auto_submitted_code = false;
                match result {
                    Ok(services) => {
                        if open_player(services, cx).is_ok() {
                            window.remove_window();
                            return;
                        }
                        self.error = Some(text::REOPEN.text().into());
                        self.set_phase(Phase::Password, cx);
                    }
                    Err(error) => {
                        self.error = (!was_canceled).then(|| sign_in_error(error));
                        self.set_phase(Phase::Password, cx);
                        self.password
                            .update(cx, |field, cx| field.focus(window, cx));
                    }
                }
            }
        }
    }

    fn set_phase(&mut self, phase: Phase, cx: &mut Context<Self>) {
        self.phase = phase;
        self.transition = self.transition.wrapping_add(1);
        cx.notify();
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(cancel) = &self.canceled {
            cancel.store(true, Ordering::Relaxed);
            self.code
                .update(cx, |field, cx| field.set_value("", window, cx));
            self.error = None;
            self.set_phase(Phase::Canceling, cx);
        } else if matches!(self.phase, Phase::RuntimeSetup)
            && self
                .setup
                .as_ref()
                .is_some_and(AppleSetup::runtime_available)
        {
            self.error = None;
            self.focus_credentials(window, cx);
        } else {
            window.remove_window();
        }
    }
}

impl Drop for ConnectWindow {
    fn drop(&mut self) {
        if let Some(cancel) = &self.canceled {
            cancel.store(true, Ordering::Relaxed);
        }
    }
}

impl Render for ConnectWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme_for_window(window, cx);
        let dark = theme.mode == AppearanceMode::Dark;
        let reduce_motion = theme.reduce_motion;

        let setup_mode = matches!(self.phase, Phase::RuntimeSetup);
        let verifying = matches!(self.phase, Phase::Verification(_));
        let busy = matches!(self.phase, Phase::Waiting(_) | Phase::Canceling);
        let show_password_row = matches!(
            self.phase,
            Phase::Password | Phase::Waiting(_) | Phase::Canceling
        );

        let (title, subtitle) = match &self.phase {
            Phase::RuntimeSetup => (text::SETUP.text(), text::SETUP_HELP.text()),
            Phase::Verification(_) => (text::TWO_FACTOR.text(), text::CODE_HELP.text()),
            Phase::Waiting(stage) => (
                if self.reauth {
                    text::REFRESH.text()
                } else {
                    text::TITLE.text()
                },
                text::native_message(stage.label()).unwrap_or_else(|| stage.label()),
            ),
            Phase::Canceling => (text::TITLE.text(), text::CANCELING.text()),
            Phase::Email | Phase::Password if self.reauth => (
                text::TITLE.text(),
                self.notice.as_deref().unwrap_or(text::REAUTH.text()),
            ),
            Phase::Email | Phase::Password => (text::TITLE.text(), text::WELCOME.text()),
        };

        let email_val = self.email.read(cx).value();
        let password_val = self.password.read(cx).value();
        let code_val = self.code.read(cx).value().to_string();

        let email_focused = self.email.read(cx).focus_handle(cx).is_focused(window);
        let password_focused = self.password.read(cx).focus_handle(cx).is_focused(window);
        let code_focused = self.code.read(cx).focus_handle(cx).is_focused(window);
        let helper_focused = self
            .helper_path
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let runtime_focused = self
            .runtime_path
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);
        let profile_focused = self
            .profile_path
            .read(cx)
            .focus_handle(cx)
            .is_focused(window);

        let group_focused = if setup_mode {
            helper_focused || runtime_focused || profile_focused
        } else {
            email_focused || password_focused
        };
        let focus_t = spring(
            "apple-auth-group-focus",
            if group_focused { 1.0_f32 } else { 0.0 },
            FOCUS_SPRING.with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let password_reveal = spring(
            "apple-auth-password-reveal",
            if show_password_row { 1.0_f32 } else { 0.0 },
            REVEAL_SPRING.with_travel(!reduce_motion),
            window,
            cx,
        )
        .clamp(0.0, 1.0);

        let field_bg = if dark {
            theme.settings_card_bg.alpha(0.08)
        } else {
            theme.settings_card_bg
        };
        let field_border = theme
            .settings_card_border
            .blend(theme.accent.alpha(focus_t * 0.65));

        let can_advance_email = !email_val.trim().is_empty() && !busy;
        let can_submit_password = !email_val.trim().is_empty() && !password_val.is_empty() && !busy;

        let on_advance_email =
            cx.listener(|this, _, window, cx| this.advance_from_email(window, cx));
        let on_submit = cx.listener(|this, _, window, cx| this.submit(window, cx));
        let on_toggle_password =
            cx.listener(|this, _, window, cx| this.toggle_password_visibility(window, cx));
        let on_cancel = cx.listener(|this, _, window, cx| this.cancel(window, cx));
        let on_demo = cx.listener(|this, _, window, cx| this.launch_demo(window, cx));
        let on_runtime = cx.listener(|this, _, window, cx| this.open_runtime_setup(window, cx));

        let password_toggle = (show_password_row && !busy && !password_val.is_empty()).then(|| {
            subtle_link(
                "password-visibility-toggle",
                if self.show_password {
                    text::HIDE.text()
                } else {
                    text::SHOW.text()
                },
                theme,
                window,
                cx,
                on_toggle_password,
            )
            .aria_label(if self.show_password {
                text::HIDE_PASSWORD.text()
            } else {
                text::SHOW_PASSWORD.text()
            })
        });

        let email_arrow = (!show_password_row).then(|| {
            circle_submit_button(
                "email-continue",
                can_advance_email,
                false,
                theme,
                window,
                cx,
                on_advance_email,
            )
        });
        let password_arrow = show_password_row.then(|| {
            circle_submit_button(
                "password-submit",
                can_submit_password,
                busy,
                theme,
                window,
                cx,
                on_submit,
            )
        });

        let helper_ok = resolve_path(self.helper_path.read(cx).value().trim()).is_file();
        let runtime_ok = resolve_path(self.runtime_path.read(cx).value().trim()).is_dir();
        let profile_ok = !self.profile_path.read(cx).value().trim().is_empty();

        let on_save_runtime =
            cx.listener(|this, _, window, cx| this.save_runtime_setup(window, cx));
        let setup_continue_btn = setup_mode.then(|| {
            primary_pill_button(
                "save-runtime-paths",
                text::CONTINUE.text(),
                !(helper_ok && runtime_ok && profile_ok),
                theme,
                window,
                cx,
                on_save_runtime,
            )
        });

        let cancel_link = (matches!(self.phase, Phase::Waiting(_))
            || verifying
            || (setup_mode
                && self
                    .setup
                    .as_ref()
                    .is_some_and(AppleSetup::runtime_available)))
        .then(|| {
            let label = if verifying || setup_mode {
                text::BACK.text()
            } else {
                text::CANCEL.text()
            };
            subtle_link("auth-cancel-link", label, theme, window, cx, on_cancel)
        });

        let demo_link = (!busy).then(|| {
            subtle_link(
                "auth-demo-link",
                text::DEMO.text(),
                theme,
                window,
                cx,
                on_demo,
            )
        });
        let runtime_link = (!self.fixture && !setup_mode && !busy && !verifying).then(|| {
            subtle_link(
                "auth-runtime-link",
                text::PATHS.text(),
                theme,
                window,
                cx,
                on_runtime,
            )
        });

        let feedback = self.error.clone().or_else(|| {
            self.notice
                .as_ref()
                .filter(|_| !self.reauth && !busy && !verifying)
                .cloned()
        });
        let is_error = self.error.is_some();

        // Calm, restrained canvas matching macOS Dark/Light sheet with a whisper of Cortland warmth.
        let top_bg = theme
            .background
            .blend(theme.accent.alpha(if dark { 0.045 } else { 0.025 }))
            .alpha(1.0);
        let bottom_bg = theme.background.alpha(1.0);

        let body =
            if setup_mode {
                v_flex()
                    .w(px(320.))
                    .gap(rems(1.))
                    .child(
                        v_flex()
                            .w_full()
                            .rounded(px(12.))
                            .bg(field_bg)
                            .border_1()
                            .border_color(field_border)
                            .overflow_hidden()
                            .child(runtime_row(
                                text::HELPER.text(),
                                &self.helper_path,
                                helper_ok,
                                theme,
                            ))
                            .child(div().w_full().h(px(1.)).bg(theme.row_divider))
                            .child(runtime_row(
                                text::RUNTIME.text(),
                                &self.runtime_path,
                                runtime_ok,
                                theme,
                            ))
                            .child(div().w_full().h(px(1.)).bg(theme.row_divider))
                            .child(runtime_row(
                                text::PROFILE.text(),
                                &self.profile_path,
                                profile_ok,
                                theme,
                            )),
                    )
                    .when_some(setup_continue_btn, |col, btn| {
                        col.child(h_flex().w_full().justify_center().child(btn))
                    })
                    .into_any_element()
            } else if verifying {
                let code_entity = self.code.clone();
                let active_index = code_val.len().min(5);
                let digits: Vec<Option<char>> = (0..6).map(|i| code_val.chars().nth(i)).collect();
                const OTP_IDS: [&str; 6] = ["otp-0", "otp-1", "otp-2", "otp-3", "otp-4", "otp-5"];
                let slots: Vec<Div> = digits
                    .into_iter()
                    .enumerate()
                    .map(|(idx, ch)| {
                        let is_active = code_focused && idx == active_index;
                        let slot_focus_t = spring(
                            OTP_IDS[idx],
                            if is_active { 1.0_f32 } else { 0.0 },
                            FOCUS_SPRING.with_travel(!reduce_motion),
                            window,
                            cx,
                        )
                        .clamp(0.0, 1.0);
                        div()
                            .w(px(42.))
                            .h(px(48.))
                            .rounded(px(10.))
                            .bg(field_bg)
                            .border_1()
                            .border_color(
                                theme
                                    .settings_card_border
                                    .blend(theme.accent.alpha(slot_focus_t * 0.85)),
                            )
                            .flex()
                            .items_center()
                            .justify_center()
                            .font(tabular_sans_font())
                            .text_size(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(theme.text_primary)
                            .child(ch.map(|c| c.to_string()).unwrap_or_default())
                    })
                    .collect();

                v_flex()
                    .w(px(320.))
                    .items_center()
                    .gap(rems(0.75))
                    .child(
                        div()
                            .id("otp-box-group")
                            .relative()
                            .cursor_text()
                            .on_click(move |_, window, cx| {
                                code_entity.update(cx, |field, cx| field.focus(window, cx));
                            })
                            .child(h_flex().gap(px(8.)).children(slots))
                            .child(
                                div()
                                    .absolute()
                                    .inset_0()
                                    .opacity(0.001)
                                    .overflow_hidden()
                                    .child(Input::new(&self.code).appearance(false)),
                            ),
                    )
                    .into_any_element()
            } else {
                // Apple's iconic unified Account + unfolding Password grouped container.
                v_flex()
                    .w(px(316.))
                    .rounded(px(12.))
                    .bg(field_bg)
                    .border_1()
                    .border_color(field_border)
                    .overflow_hidden()
                    .child(
                        h_flex()
                            .w_full()
                            .h(px(44.))
                            .pl(px(14.))
                            .pr(px(8.))
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div().flex_1().min_w_0().text_size(px(14.5)).child(
                                    Input::new(&self.email).disabled(busy).appearance(false),
                                ),
                            )
                            .when_some(email_arrow, |row, arrow| row.child(arrow)),
                    )
                    .when(show_password_row, |group| {
                        group
                            .child(
                                div().w_full().h(px(1.)).bg(theme
                                    .row_divider
                                    .alpha(theme.row_divider.a * password_reveal)),
                            )
                            .child(
                                h_flex()
                                    .w_full()
                                    .h(px(44. * password_reveal))
                                    .pl(px(14.))
                                    .pr(px(8.))
                                    .items_center()
                                    .gap(px(8.))
                                    .opacity(password_reveal)
                                    .overflow_hidden()
                                    .child(div().flex_1().min_w_0().text_size(px(14.5)).child(
                                        Input::new(&self.password).disabled(busy).appearance(false),
                                    ))
                                    .when_some(password_toggle, |row, toggle| row.child(toggle))
                                    .when_some(password_arrow, |row, arrow| row.child(arrow)),
                            )
                    })
                    .into_any_element()
            };

        div()
            .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                if event.keystroke.key == "escape" && !event.keystroke.modifiers.modified()
                    && !event.is_held && !matches!(this.phase, Phase::Canceling) {
                    cx.stop_propagation();
                    this.cancel(window, cx);
                }
            }))
            .size_full()
            .bg(linear_gradient(
                180.,
                linear_color_stop(top_bg, 0.),
                linear_color_stop(bottom_bg, 1.),
            ))
            .text_color(theme.text_primary)
            .font(ui_font())
            .child(
                v_flex()
                    .size_full()
                    .px(rems(2.))
                    .pt(rems(3.5))
                    .pb(rems(1.5))
                    .items_center()
                    .justify_between()
                    // Centered main stack
                    .child(
                        v_flex()
                            .w_full()
                            .items_center()
                            .gap(rems(1.5))
                            // Emblem + Title + concise subtitle
                            .child(
                                v_flex()
                                    .items_center()
                                    .gap(rems(0.625))
                                    .child(icon(
                                        if verifying {
                                            CortlandIcon::Shield
                                        } else {
                                            CortlandIcon::LosslessWave
                                        },
                                        px(34.),
                                        theme.accent,
                                    ))
                                    .child(
                                        div()
                                            .pt(rems(0.25))
                                            .font(display_font())
                                            .text_center()
                                            .text_size(px(23.))
                                            .line_height(px(28.))
                                            .text_color(theme.text_primary)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(300.))
                                            .text_center()
                                            .text_size(px(13.))
                                            .line_height(px(18.))
                                            .text_color(theme.text_secondary)
                                            .child(subtitle.to_owned()),
                                    ),
                            )
                            // Input stage with smooth phase transition
                            .child(
                                v_flex()
                                    .w_full()
                                    .items_center()
                                    .gap(rems(0.75))
                                    .child(body)
                                    .when_some(feedback, |col, msg| {
                                        col.child(
                                            div()
                                                .id("sign-in-feedback")
                                                .role(if is_error { Role::Alert } else { Role::Status })
                                                .aria_label(msg.clone())
                                                .max_w(px(316.))
                                                .text_center()
                                                .text_size(px(12.5))
                                                .line_height(px(17.))
                                                .text_color(if is_error {
                                                    theme.accent_text
                                                } else {
                                                    theme.text_secondary
                                                })
                                                .child(msg),
                                        )
                                    })
                                    .with_animation(
                                        ("apple-auth-phase", self.transition),
                                        Animation::new(Duration::from_millis(if reduce_motion {
                                            1
                                        } else {
                                            180
                                        })),
                                        |el, t| el.opacity(0.6 + t * 0.4),
                                    ),
                            ),
                    )
                    // Quiet Apple-style footer links
                    .child(
                        h_flex()
                            .items_center()
                            .justify_center()
                            .gap(rems(0.875))
                            .flex_wrap()
                            .when_some(cancel_link, |row, link| row.child(link))
                            .when_some(runtime_link, |row, link| row.child(link))
                            .when_some(demo_link, |row, link| row.child(link)),
                    ),
            )
    }
}

fn runtime_row(
    label: &'static str,
    input: &Entity<InputState>,
    valid: bool,
    theme: CortlandTheme,
) -> Div {
    h_flex()
        .w_full()
        .h(px(42.))
        .px(px(12.))
        .items_center()
        .gap(px(10.))
        .child(
            div()
                .w(rems(4.25))
                .text_size(px(13.))
                .font_weight(FontWeight::MEDIUM)
                .text_color(theme.text_secondary)
                .child(label),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .text_size(px(13.))
                .child(Input::new(input).appearance(false)),
        )
        .child(icon(
            if valid {
                CortlandIcon::Check
            } else {
                CortlandIcon::Close
            },
            px(13.),
            if valid {
                theme.accent_text
            } else {
                theme.text_muted.alpha(0.55)
            },
        ))
}

fn keyboard_button(
    button: Stateful<Div>,
    label: &'static str,
    theme: CortlandTheme,
) -> Stateful<Div> {
    // GPUI dispatches Enter and Space through the same click listener as a pointer.
    button
        .role(Role::Button)
        .aria_label(label)
        .focusable()
        .tab_stop(true)
        .focus_visible(move |style| style.border_1().border_color(theme.accent_text))
}

fn circle_submit_button(
    id: &'static str,
    enabled: bool,
    busy: bool,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let state = window.use_keyed_state(
        ElementId::from(SharedString::from(format!("circle-btn-{id}"))),
        cx,
        |_, _| HoverPress::default(),
    );
    let snap = *state.read(cx);
    let hover_t = spring(
        ("circle-hover", id),
        if snap.hovered && enabled && !busy {
            1.0_f32
        } else {
            0.0
        },
        FOCUS_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let press_t = spring(
        ("circle-press", id),
        if snap.pressed && enabled && !busy {
            1.0_f32
        } else {
            0.0
        },
        BUTTON_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let bg = if busy {
        theme.settings_control_bg.alpha(0.0)
    } else if enabled {
        lerp_hsla(
            theme.primary_button_bg,
            theme.primary_button_bg.blend(theme.accent.alpha(0.14)),
            hover_t,
        )
    } else {
        theme.settings_control_bg
    };
    let fg = if enabled {
        theme.primary_button_fg
    } else {
        theme.text_muted
    };

    let h_state = state.clone();
    let d_state = state.clone();
    let u_state = state.clone();
    let uo_state = state;

    div()
        .id(id)
        .when(enabled && !busy, |el| {
            keyboard_button(
                el,
                if id == "email-continue" {
                    text::CONTINUE.text()
                } else {
                    text::SIGN_IN.text()
                },
                theme,
            )
        })
        .size(px(28.))
        .rounded(px(9999.))
        .bg(bg)
        .opacity(1.0 - press_t * 0.14)
        .flex()
        .items_center()
        .justify_center()
        .when(enabled && !busy, |el| el.cursor_pointer())
        .on_hover(move |hovered, _, cx| {
            h_state.update(cx, |s, cx| {
                s.hovered = *hovered;
                if !*hovered {
                    s.pressed = false;
                }
                cx.notify();
            });
        })
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            d_state.update(cx, |s, cx| {
                s.pressed = true;
                cx.notify();
            });
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            u_state.update(cx, |s, cx| {
                s.pressed = false;
                cx.notify();
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            uo_state.update(cx, |s, cx| {
                s.pressed = false;
                cx.notify();
            });
        })
        .when(enabled && !busy, |el| el.on_click(on_click))
        .child(if busy {
            loading_indicator(&theme, theme.text_secondary)
        } else {
            icon(CortlandIcon::ChevronRight, px(15.), fg).into_any_element()
        })
}

fn primary_pill_button(
    id: &'static str,
    label: &'static str,
    disabled: bool,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let state = window.use_keyed_state(
        ElementId::from(SharedString::from(format!("primary-btn-{id}"))),
        cx,
        |_, _| HoverPress::default(),
    );
    let snap = *state.read(cx);
    let hover_t = spring(
        ("primary-hover", id),
        if snap.hovered && !disabled {
            1.0_f32
        } else {
            0.0
        },
        FOCUS_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let press_t = spring(
        ("primary-press", id),
        if snap.pressed && !disabled {
            1.0_f32
        } else {
            0.0
        },
        BUTTON_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);

    let bg = lerp_hsla(
        theme.primary_button_bg,
        theme.primary_button_bg.blend(theme.accent.alpha(0.12)),
        hover_t,
    );
    let h_state = state.clone();
    let d_state = state.clone();
    let u_state = state.clone();
    let uo_state = state;

    h_flex()
        .id(id)
        .when(!disabled, |el| keyboard_button(el, label, theme))
        .h(px(36.))
        .px(rems(1.5))
        .rounded(px(9999.))
        .bg(bg)
        .opacity(if disabled { 0.42 } else { 1.0 - press_t * 0.12 })
        .items_center()
        .justify_center()
        .when(!disabled, |el| el.cursor_pointer())
        .on_hover(move |hovered, _, cx| {
            h_state.update(cx, |s, cx| {
                s.hovered = *hovered;
                if !*hovered {
                    s.pressed = false;
                }
                cx.notify();
            });
        })
        .on_mouse_down(MouseButton::Left, move |_, _, cx| {
            d_state.update(cx, |s, cx| {
                s.pressed = true;
                cx.notify();
            });
        })
        .on_mouse_up(MouseButton::Left, move |_, _, cx| {
            u_state.update(cx, |s, cx| {
                s.pressed = false;
                cx.notify();
            });
        })
        .on_mouse_up_out(MouseButton::Left, move |_, _, cx| {
            uo_state.update(cx, |s, cx| {
                s.pressed = false;
                cx.notify();
            });
        })
        .when(!disabled, |el| el.on_click(on_click))
        .child(
            div()
                .font(ui_font())
                .text_size(px(13.5))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme.primary_button_fg)
                .child(label),
        )
}

fn subtle_link(
    id: &'static str,
    label: &'static str,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let state = window.use_keyed_state(
        ElementId::from(SharedString::from(format!("subtle-link-{id}"))),
        cx,
        |_, _| HoverPress::default(),
    );
    let snap = *state.read(cx);
    let hover_t = spring(
        ("link-hover", id),
        if snap.hovered { 1.0_f32 } else { 0.0 },
        FOCUS_SPRING.with_travel(!theme.reduce_motion),
        window,
        cx,
    )
    .clamp(0.0, 1.0);
    let fg = lerp_hsla(theme.text_muted, theme.text_primary, hover_t);
    let h_state = state;

    keyboard_button(div().id(id), label, theme)
        .px(px(6.))
        .py(px(4.))
        .cursor_pointer()
        .text_size(px(12.5))
        .text_color(fg)
        .on_hover(move |hovered, _, cx| {
            h_state.update(cx, |s, cx| {
                s.hovered = *hovered;
                cx.notify();
            });
        })
        .on_click(on_click)
        .child(label)
}

fn lerp_hsla(from: Hsla, to: Hsla, t: f32) -> Hsla {
    let t = t.clamp(0.0, 1.0);
    let a = from.to_rgb();
    let b = to.to_rgb();
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

fn theme_for_window(window: &Window, cx: &App) -> CortlandTheme {
    let mode = match window.appearance() {
        WindowAppearance::Dark | WindowAppearance::VibrantDark => AppearanceMode::Dark,
        _ => AppearanceMode::Light,
    };
    CortlandTheme::from_palette(mode, ArtworkPalette::default())
        .with_accessibility(false, cx.reduce_motion())
}

fn sync_appearance(window: &mut Window, cx: &mut App) {
    gpui_kit::component::Theme::sync_system_appearance(Some(window), cx);
    gpui_kit::component::Theme::global_mut(cx).font_family = "Cortland Sans UI".into();
}

#[allow(clippy::too_many_arguments)]
fn make_input(
    label: &'static str,
    placeholder: &'static str,
    masked: bool,
    limit: usize,
    initial: &str,
    theme: CortlandTheme,
    window: &mut Window,
    cx: &mut Context<ConnectWindow>,
) -> Entity<InputState> {
    let initial = initial.to_owned();
    cx.new(|cx| {
        let mut field = InputState::new(window, cx)
            .placeholder(placeholder)
            .masked(masked)
            .validate(move |value, _| value.len() <= limit);
        field.set_editor_style(theme.search_input_style());
        field.set_accessibility(InputAccessibility::new(None).with_label(Some(label.into())));
        if !initial.is_empty() {
            field.set_value(initial, window, cx);
        }
        field
    })
}

fn sign_in_error(error: CoreError) -> String {
    match error {
        CoreError::AuthRequired(message)
        | CoreError::Network(message)
        | CoreError::Settings(message) => text::native_message(&message)
            .map(str::to_owned)
            .unwrap_or(message),
        CoreError::Unavailable("Apple Music binary runtime") => text::PATHS_REQUIRED.text().into(),
        other => other.to_string(),
    }
}

fn resolve_path(raw: &str) -> PathBuf {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return PathBuf::new();
    }
    if let Some(rest) = trimmed.strip_prefix("~/")
        && let Some(home) = dirs::home_dir()
    {
        return home.join(rest);
    }
    let path = PathBuf::from(trimmed);
    if path.is_absolute() {
        path
    } else if let Ok(cwd) = env::current_dir() {
        cwd.join(path)
    } else {
        path
    }
}

fn default_profile_path_string() -> String {
    dirs::data_local_dir()
        .or_else(dirs::config_dir)
        .map(|dir| {
            dir.join("Cortland")
                .join("apple-profile")
                .to_string_lossy()
                .into_owned()
        })
        .unwrap_or_default()
}

fn run_fixture_auth(
    password: &str,
    send: &async_channel::Sender<Update>,
    canceled: &AtomicBool,
) -> CoreResult<()> {
    let sleep_step = |ms: u64| -> CoreResult<()> {
        let deadline = Instant::now() + Duration::from_millis(if cfg!(test) { 0 } else { ms });
        while Instant::now() < deadline {
            if canceled.load(Ordering::Relaxed) {
                return Err(CoreError::AuthRequired(
                    "Apple Music sign-in canceled".into(),
                ));
            }
            thread::sleep(Duration::from_millis(30));
        }
        Ok(())
    };
    let emit = |stage: AuthStage| {
        let _ = send.send_blocking(Update::Stage(stage));
    };

    emit(AuthStage::Starting);
    sleep_step(350)?;
    emit(AuthStage::SigningIn);
    sleep_step(500)?;

    match password {
        "bad" => {
            return Err(CoreError::AuthRequired(
                "Apple rejected your email or password. Check both and try again.".into(),
            ));
        }
        "locked" => {
            return Err(CoreError::AuthRequired(
                "Apple locked this account. Unlock it at appleid.apple.com before retrying.".into(),
            ));
        }
        "network" => {
            return Err(CoreError::Network(
                "Couldn't reach Apple. Check your internet connection and try again.".into(),
            ));
        }
        _ => {}
    }

    for attempt in 1..=3 {
        let code = request_code(send, attempt, canceled)?;
        emit(AuthStage::VerifyingCode);
        sleep_step(450)?;
        if code.as_str() == "123456" {
            emit(AuthStage::SecuringSession);
            sleep_step(450)?;
            emit(AuthStage::FetchingTokens);
            sleep_step(400)?;
            emit(AuthStage::Finalizing);
            sleep_step(300)?;
            return Ok(());
        }
    }

    Err(CoreError::AuthRequired(
        "The verification code wasn't accepted. Sign in again to request a new code.".into(),
    ))
}

fn canceled_error() -> CoreError {
    CoreError::AuthRequired("Apple Music sign-in canceled".into())
}

fn request_code(
    send: &async_channel::Sender<Update>,
    attempt: u32,
    canceled: &AtomicBool,
) -> CoreResult<Code> {
    let (to, from) = mpsc::channel();
    if canceled.load(Ordering::Relaxed) {
        return Err(canceled_error());
    }
    send.send_blocking(Update::Verification { to, attempt })
        .map_err(|_| canceled_error())?;
    let deadline = Instant::now() + Duration::from_secs(180);
    while !canceled.load(Ordering::Relaxed) && Instant::now() < deadline {
        match from.recv_timeout(Duration::from_millis(100)) {
            Ok(_) if canceled.load(Ordering::Relaxed) => return Err(canceled_error()),
            Ok(code) => return Ok(code),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Err(canceled_error()),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
    if canceled.load(Ordering::Relaxed) {
        Err(canceled_error())
    } else {
        Err(CoreError::AuthRequired(
            "Apple Music verification expired".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::{
        AtomicBool, AuthStage, CoreError, CoreResult, Update, Zeroizing, request_code,
        run_fixture_auth, sign_in_error, text, thread,
    };

    fn fixture(codes: &[&str]) -> CoreResult<()> {
        let (send, updates) = async_channel::unbounded();
        let canceled = AtomicBool::new(false);
        thread::scope(|scope| {
            let worker = scope.spawn(move || run_fixture_auth("fixture", &send, &canceled));
            let mut attempts = 0;
            while let Ok(update) = updates.recv_blocking() {
                if let Update::Verification { to, attempt } = update {
                    assert_eq!(attempt as usize, attempts + 1);
                    if let Some(code) = codes.get(attempts) {
                        to.send(Zeroizing::new((*code).to_owned())).unwrap();
                        attempts += 1;
                    }
                }
            }
            assert_eq!(attempts, codes.len());
            worker.join().unwrap()
        })
    }

    #[test]
    fn helper_stages_and_common_failures_have_translations() {
        for stage in [
            AuthStage::Starting,
            AuthStage::SigningIn,
            AuthStage::WaitingForCode { attempt: 1 },
            AuthStage::WaitingForCode { attempt: 2 },
            AuthStage::VerifyingCode,
            AuthStage::SecuringSession,
            AuthStage::FetchingTokens,
            AuthStage::Finalizing,
        ] {
            assert!(text::native_message(stage.label()).is_some());
        }
        for password in ["bad", "locked", "network"] {
            let (send, _updates) = async_channel::unbounded();
            let error = run_fixture_auth(password, &send, &AtomicBool::new(false)).unwrap_err();
            let expected = match password {
                "bad" => text::BAD_CREDENTIALS,
                "locked" => text::LOCKED,
                _ => text::OFFLINE,
            };
            assert_eq!(sign_in_error(error), expected.text());
        }
        assert_eq!(
            sign_in_error(fixture(&["000000"; 3]).unwrap_err()),
            text::REJECTED.text()
        );
        assert!(text::native_message("A playlist named Apple Music sign-in canceled").is_none());
    }

    #[test]
    fn verification_retries_stop_at_success_or_three_rejections() {
        fixture(&["000000", "123456"]).unwrap();
        assert!(
            matches!(fixture(&["000000"; 3]), Err(CoreError::AuthRequired(message)) if message.contains("wasn't accepted"))
        );
        assert!(
            matches!(fixture(&[]), Err(CoreError::AuthRequired(message)) if message.contains("canceled"))
        );
    }

    #[test]
    fn canceled_verification_never_waits_for_a_code() {
        let (send, updates) = async_channel::unbounded();
        assert!(matches!(
            request_code(&send, 1, &AtomicBool::new(true)),
            Err(CoreError::AuthRequired(_))
        ));
        assert!(updates.is_empty());
    }

    #[test]
    fn sign_in_distinguishes_offline_from_credential_rejection() {
        let (send, updates) = async_channel::unbounded();
        let attempt = |password| run_fixture_auth(password, &send, &AtomicBool::new(false));
        assert!(matches!(attempt("network"), Err(CoreError::Network(_))));
        for password in ["bad", "locked"] {
            assert!(matches!(attempt(password), Err(CoreError::AuthRequired(_))));
        }
        while let Ok(update) = updates.try_recv() {
            assert!(matches!(update, Update::Stage(_)));
        }
    }
}

#[cfg(all(test, feature = "sign-in-tests"))]
mod keyboard_tests;
