use super::*;
use cortland_ui::theme::{AMBIENT_GRADIENT_ANGLE, SIGN_IN_FIELD_HEIGHT, SIGN_IN_WIDTH};

const GUIDE_URL: &str =
    "https://github.com/InkCitrus/apple-music-native-core/tree/v0.2.0#build-and-run";
const RECOVER_URL: &str = "https://iforgot.apple.com/";
const CODE_URL: &str = "https://support.apple.com/102606";

impl ConnectWindow {
    fn eye(&self, theme: CortlandTheme, cx: &Context<Self>) -> impl IntoElement + use<> {
        let hidden = !self.show_password;
        let label = if hidden {
            text::SHOW_PASSWORD
        } else {
            text::HIDE_PASSWORD
        }
        .text();
        div()
            .id("eye-hint")
            .tooltip(move |window, cx| {
                gpui_kit::component::tooltip::Tooltip::new(label).build(window, cx)
            })
            .child(
                SpringIconButton::new(
                    "password-visibility-toggle",
                    SpringButtonGlyph::Custom(Box::new(move |size, _, window, cx| {
                        let slash = spring(
                            "password-slash",
                            f32::from(hidden),
                            REVEAL_SPRING.with_travel(!theme.reduce_motion),
                            window,
                            cx,
                        )
                        .clamp(0., 1.);
                        slashed_icon(CortlandIcon::Eye, size, theme.text_secondary, slash)
                    })),
                    36.,
                    19.,
                    false,
                    theme.text_secondary,
                    theme.accent_soft,
                    theme.row_hover,
                    cx.listener(|this, _, window, cx| this.toggle_password_visibility(window, cx)),
                )
                .accessibility_label(label),
            )
    }

    fn field(
        &self,
        input: &Entity<InputState>,
        label: &'static str,
        theme: CortlandTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let setup = matches!(self.phase, Phase::RuntimeSetup);
        let busy = matches!(self.phase, Phase::Waiting(_) | Phase::Canceling);
        let (key, glass_id) = if *input == self.password {
            ("password", "password-field")
        } else if *input == self.email {
            ("email", "email-field")
        } else if *input == self.helper_path {
            ("helper", "helper-field")
        } else if *input == self.runtime_path {
            ("runtime", "runtime-field")
        } else if *input == self.profile_path {
            ("profile", "profile-field")
        } else {
            ("code", "code-field")
        };
        let focused = input.read(cx).focus_handle(cx).is_focused(window);
        let t = spring(
            ("field-focus", key),
            f32::from(focused),
            FOCUS_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let field = input.clone();
        let browse =
            cx.listener(move |this, _, window, cx| this.choose(Some(field.clone()), window, cx));
        let row = h_flex()
            .size_full()
            .items_center()
            .pl(rems(1.))
            .pr(rems(0.375))
            .gap(rems(0.375))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .child(Input::new(input).disabled(busy).appearance(false)),
            )
            .when(*input == self.password && !busy, |el| {
                el.child(self.eye(theme, cx))
            })
            .when(setup, |el| {
                el.child(subtle_link(
                    key,
                    text::BROWSE.text(),
                    theme,
                    window,
                    cx,
                    browse,
                ))
            });
        v_flex()
            .w_full()
            .gap(rems(0.25))
            .child(
                div()
                    .pl(rems(0.75))
                    .text_size(rems(0.8125))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme.text_secondary.blend(theme.text_primary.alpha(t)))
                    .child(label),
            )
            .child(
                div().w_full().h(SIGN_IN_FIELD_HEIGHT).child(
                    LiquidGlass::new(glass_id, GlassKind::Pill, theme)
                        .glass_size(SIGN_IN_WIDTH.into(), SIGN_IN_FIELD_HEIGHT.into())
                        .child(row),
                ),
            )
    }

    fn verification(
        &self,
        theme: CortlandTheme,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let mut row = h_flex()
            .w_full()
            .items_center()
            .justify_center()
            .gap(rems(0.5))
            .relative();
        let code = self.code.read(cx);
        let raw = code.value();
        let digits = code_digits(&raw);
        let cursor = code_digits(&raw[..code.cursor().min(raw.len())]).len();
        let focused = code.focus_handle(cx).is_focused(window);
        let selection = code.selected_range();
        let selected =
            code_digits(&raw[..selection.start]).len()..code_digits(&raw[..selection.end]).len();
        let input = self.code.clone();
        row = row.child(
            div()
                .absolute()
                .inset_0()
                .opacity(0.001)
                .overflow_hidden()
                .child(Input::new(&self.code).appearance(false)),
        );
        for i in 0..6 {
            let active = focused
                && (if selected.is_empty() {
                    cursor == i
                } else {
                    selected.contains(&i)
                });
            let t = spring(
                ("code-focus", i.to_string()),
                f32::from(active),
                FOCUS_SPRING.with_travel(!theme.reduce_motion),
                window,
                cx,
            )
            .clamp(0., 1.);
            let input = input.clone();
            let offset = raw
                .char_indices()
                .filter(|(_, c)| c.is_ascii_digit())
                .nth(i)
                .map_or(raw.len(), |(idx, _)| idx);
            row = row.child(
                div()
                    .id(("code-slot", i))
                    .w(rems(2.875))
                    .h(rems(3.25))
                    .rounded(rems(0.875))
                    .bg(theme.settings_control_bg)
                    .border_1()
                    .border_color(theme.settings_card_border.blend(theme.accent_text.alpha(t)))
                    .flex()
                    .items_center()
                    .justify_center()
                    .font(cortland_ui::theme::tabular_sans_font())
                    .text_size(rems(1.375))
                    .cursor_text()
                    .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                        input.update(cx, |field, cx| {
                            let mut position = field.cursor_position();
                            position.character = offset as u32;
                            field.set_cursor_position(position, window, cx);
                        });
                        cx.stop_propagation();
                    })
                    .child(
                        digits
                            .chars()
                            .nth(i)
                            .map(|c| c.to_string())
                            .unwrap_or_default(),
                    ),
            );
        }
        v_flex()
            .w_full()
            .items_center()
            .gap(rems(0.75))
            .child(row)
            .when_some(self.code_deadline, |el, deadline| {
                let secs = deadline.saturating_duration_since(Instant::now()).as_secs();
                el.child(
                    div()
                        .text_size(rems(0.8125))
                        .text_color(theme.text_secondary)
                        .child(format!(
                            "{} {}:{:02}",
                            text::EXPIRES.text(),
                            secs / 60,
                            secs % 60
                        )),
                )
            })
    }
}

impl Render for ConnectWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = theme_for_window(window, cx, &self.appearance);
        let busy = matches!(self.phase, Phase::Waiting(_) | Phase::Canceling);
        let setup = matches!(self.phase, Phase::RuntimeSetup);
        let credentials =
            matches!(self.phase, Phase::Email | Phase::Password) || busy && !self.verifying;
        let password = credentials && !matches!(self.phase, Phase::Email);
        let (title, sub) = match self.phase {
            Phase::Welcome => (text::INTRO.text(), text::LISTEN.text()),
            Phase::Guide => (text::INSTALL.text(), text::GUIDE.text()),
            Phase::RuntimeSetup => (
                text::SETUP.text(),
                self.notice
                    .as_deref()
                    .filter(|_| !self.reauth)
                    .unwrap_or(text::SETUP_HELP.text()),
            ),
            Phase::Connected => (text::CONNECT.text(), text::REOPEN.text()),
            _ if self.verifying => (text::TWO_FACTOR.text(), text::CODE_HELP.text()),
            _ => (
                text::TITLE.text(),
                self.notice
                    .as_deref()
                    .or_else(|| self.reauth.then_some(text::REAUTH.text()))
                    .unwrap_or_default(),
            ),
        };
        let reveal = spring(
            "password-reveal",
            f32::from(password),
            REVEAL_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let phase = spring(
            "auth-transition",
            self.transition as f32,
            REVEAL_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let opacity = 1. - (phase - self.transition as f32).abs().min(1.) * 0.45;
        let error_t = spring(
            "sign-in-error",
            f32::from(self.error.is_some()),
            FOCUS_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        )
        .clamp(0., 1.);
        let mut error = self.error.as_deref();
        let mut body = v_flex().w_full().items_center().gap(rems(0.75));
        if setup {
            for (label, field, missing) in [
                (text::HELPER_PATH, &self.helper_path, text::HELPER_MISSING),
                (
                    text::RUNTIME_PATH,
                    &self.runtime_path,
                    text::RUNTIME_MISSING,
                ),
                (
                    text::PROFILE_PATH,
                    &self.profile_path,
                    text::PROFILE_REQUIRED,
                ),
            ] {
                body = body.child(self.field(field, label.text(), theme, window, cx));
                if error == Some(missing.text()) {
                    body = body.child(message(missing.text(), theme).opacity(error_t));
                    error = None;
                }
            }
        } else if self.verifying {
            body = body.child(self.verification(theme, window, cx));
        } else if credentials {
            body = body.child(self.field(&self.email, text::ACCOUNT.text(), theme, window, cx));
            if error == Some(text::EMAIL_REQUIRED.text()) {
                body = body.child(message(text::EMAIL_REQUIRED.text(), theme).opacity(error_t));
                error = None;
            }
            if password {
                body = body.child(
                    div()
                        .w_full()
                        .opacity(reveal)
                        .when(reveal < 1., |el| {
                            el.max_h((SIGN_IN_FIELD_HEIGHT + window.rem_size() * 1.5) * reveal)
                                .overflow_hidden()
                        })
                        .child(self.field(
                            &self.password,
                            text::PASSWORD.text(),
                            theme,
                            window,
                            cx,
                        )),
                );
            }
        }
        if let Some(error) = error {
            body = body.child(message(error, theme).opacity(error_t));
        }
        if busy {
            let label = match self.phase {
                Phase::Canceling => text::CANCELING,
                Phase::Waiting(AuthStage::VerifyingCode) => text::VERIFYING,
                Phase::Waiting(
                    AuthStage::SecuringSession | AuthStage::FetchingTokens | AuthStage::Finalizing,
                ) => text::FINISH,
                _ => text::SIGNING_IN,
            }
            .text();
            body = body.child(
                h_flex()
                    .id("signing-in")
                    .role(Role::Status)
                    .aria_label(label)
                    .h(rems(2.625))
                    .w_full()
                    .rounded(RADIUS_FULL)
                    .bg(theme.settings_control_bg)
                    .items_center()
                    .justify_center()
                    .gap(rems(0.625))
                    .child(loading_indicator(&theme, theme.text_primary))
                    .child(label),
            );
        } else if !self.verifying {
            let label = match self.phase {
                Phase::Welcome => text::CONNECT,
                Phase::Guide => text::CHOOSE,
                Phase::Password => text::SIGN_IN,
                Phase::Connected => text::RETRY_PLAYER,
                _ => text::CONTINUE,
            };
            let disabled = credentials
                && (self.email.read(cx).value().trim().is_empty()
                    || password && self.password.read(cx).value().is_empty());
            let submit = cx.listener(|this, _, window, cx| this.submit(window, cx));
            body = body.child(
                primary_pill_button(
                    "auth-primary",
                    label.text(),
                    disabled,
                    theme,
                    window,
                    cx,
                    submit,
                )
                .when(!credentials && !setup, |el| {
                    el.track_focus(&self.action_focus)
                }),
            );
        }
        let mut links = h_flex()
            .w_full()
            .justify_center()
            .items_center()
            .flex_wrap()
            .gap(rems(0.375));
        if matches!(self.phase, Phase::Waiting(_)) {
            let cancel = cx.listener(|this, _, window, cx| this.cancel(window, cx));
            links = links.child(subtle_link(
                "auth-cancel",
                text::CANCEL.text(),
                theme,
                window,
                cx,
                cancel,
            ));
        }
        if !busy {
            if !self.fixture && (credentials || matches!(self.phase, Phase::Guide)) {
                let advanced =
                    cx.listener(|this, _, window, cx| this.open_runtime_setup(window, cx));
                links = links.child(subtle_link(
                    "advanced",
                    text::ADVANCED.text(),
                    theme,
                    window,
                    cx,
                    advanced,
                ));
            }
            let link = if matches!(self.phase, Phase::Guide) || setup {
                Some((text::INSTRUCTIONS, GUIDE_URL))
            } else if self.verifying {
                Some((text::NO_CODE, CODE_URL))
            } else if self.error.as_deref() == Some(text::LOCKED.text()) {
                Some((text::HELP, "https://support.apple.com/102640"))
            } else if self.error.as_deref() == Some(text::TERMS.text()) {
                Some((text::HELP, "https://music.apple.com/"))
            } else if password {
                Some((text::FORGOT, RECOVER_URL))
            } else {
                None
            };
            if let Some((label, url)) = link {
                links = links.child(subtle_link(
                    "support",
                    label.text(),
                    theme,
                    window,
                    cx,
                    move |_, _, cx| cx.open_url(url),
                ));
            }
            if self.reauth && credentials {
                let other = cx.listener(|this, _, window, cx| {
                    this.reauth = false;
                    this.notice = None;
                    this.error = None;
                    if this.show_password {
                        this.toggle_password_visibility(window, cx);
                    }
                    for input in [&this.email, &this.password] {
                        input.update(cx, |field, cx| field.set_value("", window, cx));
                    }
                    this.focus_credentials(window, cx);
                });
                links = links.child(subtle_link(
                    "other",
                    text::OTHER.text(),
                    theme,
                    window,
                    cx,
                    other,
                ));
            }
            if matches!(self.phase, Phase::Welcome | Phase::Email) {
                let demo = cx.listener(|this, _, window, cx| this.launch_demo(window, cx));
                links = links.child(subtle_link(
                    "demo",
                    text::DEMO.text(),
                    theme,
                    window,
                    cx,
                    demo,
                ));
            }
        }
        let top = if self.appearance.ambient_backdrop {
            theme.background.blend(theme.accent.alpha(0.18))
        } else {
            theme.background
        };
        let logo = spring(
            "ribbon-size",
            if matches!(self.phase, Phase::Welcome) {
                106_f32
            } else if setup {
                48.
            } else {
                72.
            },
            REVEAL_SPRING.with_travel(!theme.reduce_motion),
            window,
            cx,
        );
        let back = !busy && !matches!(self.phase, Phase::Welcome | Phase::Connected);
        let go_back = cx.listener(|this, _, window, cx| this.cancel(window, cx));
        div()
            .relative()
            .size_full()
            .child(
                div()
                    .id("sign-in")
                    .size_full()
                    .overflow_y_scroll()
                    .font(ui_font())
                    .text_color(theme.text_primary)
                    .bg(linear_gradient(
                        AMBIENT_GRADIENT_ANGLE,
                        linear_color_stop(top, 0.),
                        linear_color_stop(theme.background, 0.82),
                    ))
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                        if event.keystroke.key == "escape"
                            && !event.keystroke.modifiers.modified()
                            && !event.is_held
                            && !matches!(this.phase, Phase::Canceling)
                        {
                            cx.stop_propagation();
                            this.cancel(window, cx);
                        }
                    }))
                    .child(
                        v_flex()
                            .min_h_full()
                            .w_full()
                            .items_center()
                            .justify_center()
                            .pt(rems(2.5))
                            .pb(rems(1.5))
                            .child(
                                v_flex()
                                    .w(SIGN_IN_WIDTH)
                                    .items_center()
                                    .gap(rems(1.))
                                    // Exclude the SVG's transparent margins from the layout.
                                    .child(img(CORTLAND_MARK).size(px(logo * 4. / 3.)).m(px(-logo / 6.)).flex_none())
                                    .child(
                                        v_flex()
                                            .items_center()
                                            .w_full()
                                            .gap(rems(0.5))
                                            .opacity(opacity)
                                            .child(
                                                div()
                                                    .font(display_font())
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_size(rems(1.625))
                                                    .line_height(rems(1.875))
                                                    .text_center()
                                                    .child(heading(title, theme)),
                                            )
                                            .when(!sub.is_empty(), |column| {
                                                column.child(
                                                    div()
                                                        .w_full()
                                                        .text_center()
                                                        .text_size(rems(0.875))
                                                        .line_height(rems(1.1875))
                                                        .text_color(theme.text_secondary)
                                                        .child(sub.to_owned()),
                                                )
                                            }),
                                    )
                                    .child(body.opacity(opacity))
                                    .child(links),
                            ),
                    ),
            )
            .when(back, |el| {
                el.child(
                    div()
                        .id("back-hint")
                        .absolute()
                        .top(rems(2.5))
                        .left(rems(1.125))
                        .tooltip(|window, cx| {
                            gpui_kit::component::tooltip::Tooltip::new(text::BACK.text())
                                .build(window, cx)
                        })
                        .child(
                            SpringIconButton::new(
                                "auth-back",
                                CortlandIcon::ArrowLeft,
                                36.,
                                21.,
                                false,
                                theme.text_primary,
                                theme.accent_soft,
                                theme.row_hover,
                                go_back,
                            )
                            .accessibility_label(text::BACK.text()),
                        ),
                )
            })
    }
}

fn message(label: &str, theme: CortlandTheme) -> Stateful<Div> {
    div()
        .id("auth-error")
        .role(Role::Alert)
        .aria_label(label.to_owned())
        .w_full()
        .text_center()
        .text_size(rems(0.8125))
        .line_height(rems(1.125))
        .text_color(theme.accent_text)
        .child(label.to_owned())
}

fn heading(title: &'static str, theme: CortlandTheme) -> AnyElement {
    let Some((before, after)) = title.split_once("Apple Music") else {
        return div().child(title).into_any_element();
    };
    h_flex()
        .id("connect-heading")
        .role(Role::Heading)
        .aria_label(title)
        .flex_wrap()
        .items_center()
        .justify_center()
        .gap(rems(0.4375))
        .when(!before.is_empty(), |row| row.child(before.trim()))
        .child(
            svg()
                .path(cortland_ui::assets::APPLE_MUSIC_WORDMARK)
                .flex_none()
                .relative()
                .top(rems(-0.25))
                .w(rems(9.))
                .h(rems(1.6875))
                .text_color(theme.text_primary),
        )
        .when(!after.is_empty(), |row| row.child(after.trim()))
        .into_any_element()
}
