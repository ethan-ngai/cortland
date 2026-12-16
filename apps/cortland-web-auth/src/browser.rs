use crate::probe::upload::{Page, Scan, Step};
use crate::probe::{Action, Grant, Intent};
use cortland_core::MusicAccessCheck as Check;
use js_sys::{Array, Object, Promise, Reflect};
use std::rc::Rc;
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{
    Element, HtmlButtonElement, RequestCache, RequestCredentials, RequestInit, RequestMode,
    RequestRedirect, Response,
};

#[wasm_bindgen]
extern "C" {
    #[derive(Clone)]
    type MusicKit;

    #[wasm_bindgen(static_method_of = MusicKit, catch)]
    fn configure(options: &Object) -> Result<Promise, JsValue>;

    #[wasm_bindgen(static_method_of = MusicKit, js_name = getInstance, catch)]
    fn instance() -> Result<MusicKit, JsValue>;

    #[wasm_bindgen(method, getter, js_name = isAuthorized, catch)]
    fn authorized(this: &MusicKit) -> Result<bool, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn authorize(this: &MusicKit) -> Result<Promise, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn unauthorize(this: &MusicKit) -> Result<JsValue, JsValue>;

    #[wasm_bindgen(method, js_name = addEventListener, catch)]
    fn listen(this: &MusicKit, name: &str, callback: &js_sys::Function) -> Result<(), JsValue>;

    type Api;

    #[wasm_bindgen(method, getter, catch)]
    fn api(this: &MusicKit) -> Result<Api, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn music(this: &Api, path: &str) -> Result<Promise, JsValue>;
}

// A public storefront lookup can succeed with a developer token that
// Apple rejects on catalog endpoints. Check the actual browser origin,
// without cookies, a subscriber grant, or a user-provided search term.
async fn check_developer(window: &web_sys::Window, token: &JsValue) -> Result<u16, JsValue> {
    let headers = Object::new();
    let token = token.as_string().ok_or(JsValue::NULL)?;
    Reflect::set(
        &headers,
        &"Authorization".into(),
        &format!("Bearer {token}").into(),
    )?;
    let options = RequestInit::new();
    options.set_headers_record_from_str_to_str(&headers);
    options.set_credentials(RequestCredentials::Omit);
    options.set_cache(RequestCache::NoStore);
    options.set_signal(Some(&web_sys::AbortSignal::timeout_with_u32(8000)));
    options.set_mode(RequestMode::Cors);
    options.set_redirect(RequestRedirect::Error);
    let response: Response =
        JsFuture::from(window.fetch_with_str_and_init(Check::DEVELOPER_URL, &options))
            .await?
            .dyn_into()?;
    Ok(response.status())
}

async fn developer_token(window: &web_sys::Window, refresh: bool) -> Result<JsValue, JsValue> {
    let location = window.location();
    if location.protocol()? != "https:"
        && !(location.protocol()? == "http:"
            && location.hostname()? == "127.0.0.1"
            && window.is_secure_context())
    {
        return Err(JsValue::NULL);
    }
    let options = RequestInit::new();
    options.set_credentials(RequestCredentials::Omit);
    options.set_cache(RequestCache::NoStore);
    if refresh {
        let headers = Object::new();
        Reflect::set(&headers, &"X-Cortland-Recheck".into(), &"1".into())?;
        options.set_headers_record_from_str_to_str(&headers);
        options.set_signal(Some(&web_sys::AbortSignal::timeout_with_u32(8000)));
    }
    options.set_mode(RequestMode::SameOrigin);
    options.set_redirect(RequestRedirect::Error);
    let response: Response =
        JsFuture::from(window.fetch_with_str_and_init("/music-token", &options))
            .await?
            .dyn_into()?;
    if !response.ok() || response.redirected() {
        return Err(JsValue::NULL);
    }
    JsFuture::from(response.text()?).await
}

async fn initialize(token: &JsValue) -> Result<MusicKit, JsValue> {
    let app = Object::new();
    Reflect::set(&app, &"name".into(), &"Cortland".into())?;
    Reflect::set(&app, &"build".into(), &env!("CARGO_PKG_VERSION").into())?;
    let options = Object::new();
    Reflect::set(&options, &"developerToken".into(), token)?;
    Reflect::set(&options, &"app".into(), &app)?;
    JsFuture::from(MusicKit::configure(&options)?).await?;
    MusicKit::instance()
}

// A catalog failure is independent evidence, not a definitive test of
// personalized access. Leave consent, recheck and disconnect available.
fn show_developer_status(result: Result<u16, JsValue>, status: Element) {
    let message = match result {
        Ok(200) => "Developer token accepted for catalog access.",
        Ok(401) => {
            "Apple rejected the developer token here (HTTP 401). Signing in again won’t fix this catalog check. Configure a developer token valid for this site, then reload."
        }
        Ok(403) => {
            "Apple denied catalog access (HTTP 403). Check the web developer token’s allowed origins."
        }
        Ok(429) => "Apple is rate limiting catalog checks. Try again later.",
        _ => "Could not verify the developer token. Check your connection and reload.",
    };
    status.set_text_content(Some(message));
}

async fn request(
    kit: &MusicKit,
    grant: &Grant,
    generation: u64,
    path: &str,
) -> Result<JsValue, JsValue> {
    let check = || {
        if grant.current(generation) && kit.authorized()? {
            Ok(())
        } else {
            Err(JsValue::NULL)
        }
    };
    check()?;
    let response = JsFuture::from(kit.api()?.music(path)?).await?;
    check()?;
    let body = Reflect::get(&response, &"data".into())?;
    let errors = Reflect::get(&body, &"errors".into())?;
    if !errors.is_undefined() && errors.dyn_into::<Array>()?.length() != 0 {
        return Err(JsValue::NULL);
    }
    Ok(body)
}

// MusicKit can retain a grant after a personalized request fails. Use only
// its numeric response status. Error messages may contain account details.
fn request_error(error: &JsValue, fallback: &'static str) -> &'static str {
    let status = Reflect::get(error, &"data".into())
        .and_then(|data| Reflect::get(&data, &"status".into()))
        .ok()
        .and_then(|value| value.as_f64());
    match status {
        Some(401.) => {
            "Apple rejected this request (HTTP 401). Check developer access before signing in again."
        }
        Some(403.) => {
            "Apple denied this request (HTTP 403). Check subscription and app permissions."
        }
        Some(429.) => "Apple is rate limiting requests (HTTP 429). Try again later.",
        _ => fallback,
    }
}

async fn check_upload(
    kit: &MusicKit,
    status: &Element,
    grant: &Grant,
    generation: u64,
) -> Result<String, &'static str> {
    let fetch = async |path: String| -> Result<Page, &'static str> {
        let body = request(kit, grant, generation, &path)
            .await
            .map_err(|error| {
                request_error(&error, "Apple Music library request failed. Try again.")
            })?;
        let json = js_sys::JSON::stringify(&body)
            .ok()
            .and_then(|v| v.as_string())
            .ok_or("Unreadable response.")?;
        serde_json::from_str(&json).map_err(|_| "Unexpected library response.")
    };
    let mut scan = Scan::default();
    loop {
        let number = scan.next_page_number();
        status.set_text_content(Some(&format!(
            "Checking personal uploads on page {number}…"
        )));
        let page = fetch(scan.path()).await?;
        match scan.accept(page)? {
            Step::Next => continue,
            Step::Done(message) => return Ok(message.into()),
            Step::Verify(id) => {
                status.set_text_content(Some("Verifying the upload in your library…"));
                let page = fetch(format!(
                    "/v1/me/library/songs/{id}?include=catalog,albums,artists&extend=inFavorites"
                ))
                .await?;
                return page.report(&id);
            }
        }
    }
}

async fn verify(kit: &MusicKit, grant: &Grant, generation: u64) -> Result<(), &'static str> {
    for (check, fallback) in [
        (
            Check::Storefront,
            "Signed in, but Apple Music could not verify your storefront. Try again.",
        ),
        (
            Check::Library,
            "Storefront verified, but the library check failed. Try again.",
        ),
    ] {
        let body = request(kit, grant, generation, check.path())
            .await
            .map_err(|error| request_error(&error, fallback))?;
        let data = Reflect::get(&body, &"data".into())
            .and_then(|v| v.dyn_into::<Array>())
            .map_err(|_| fallback)?;
        if data.length() == 0 && check.accepts(0, "", "") {
            continue;
        }
        let first = data.get(0);
        if !first.is_object() {
            return Err(fallback);
        }
        let field = |key: &str| {
            Reflect::get(&first, &key.into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        };
        if !check.accepts(data.length() as usize, &field("type"), &field("id")) {
            return Err(fallback);
        }
    }
    Ok(())
}

// MusicKit uses the same error for missing country data and failed HTTP
// requests. Inspect only this attempt's exact storefront URL, when exposed.
// No observer, request interception or access to headers or response bodies.
fn storefront_status(started: Option<f64>) -> Option<u16> {
    let started = started?;
    let performance = web_sys::window()?.performance()?;
    let url = format!("https://api.music.apple.com{}", Check::Storefront.path());
    let entries = performance.get_entries_by_name_with_entry_type(&url, "resource");
    let number = |entry: &JsValue, key: &str| Reflect::get(entry, &key.into()).ok()?.as_f64();
    let mut matches = entries
        .iter()
        .filter(|entry| number(entry, "startTime").is_some_and(|time| time > started));
    let status = number(&matches.next()?, "responseStatus")?;
    (matches.next().is_none() && (100.0..600.0).contains(&status) && status.fract() == 0.)
        .then_some(status as u16)
}

// Only report recognized error categories. SDK values may contain credentials.
fn authorization_error(error: &JsValue, started: Option<f64>) -> &'static str {
    if error.as_string().as_deref() == Some("Storefront Country Code error.") {
        return match storefront_status(started) {
            Some(401) => {
                "Apple rejected MusicKit’s storefront request (HTTP 401). Check developer access before signing in again."
            }
            Some(403) => {
                "Apple denied MusicKit’s storefront request (HTTP 403). No browser grant was retained."
            }
            Some(429) => "Apple rate limited the storefront request (HTTP 429). Try again later.",
            Some(500..=599) => "Apple’s storefront service failed. Try again later.",
            _ => {
                "Apple returned from sign-in but MusicKit could not validate the storefront. No browser grant was retained."
            }
        };
    }
    for field in ["name", "code", "errorCode", "reason"] {
        let value = Reflect::get(error, &field.into())
            .ok()
            .and_then(|value| value.as_string());
        match value.as_deref() {
            Some("NotAllowedError" | "POPUP_BLOCKED") => {
                return "The browser blocked sign-in. Allow pop-ups for this site and retry.";
            }
            Some("AbortError" | "AUTHORIZATION_CANCELLED") => {
                return "The sign-in window closed before Apple returned access. Try again.";
            }
            Some("AUTHORIZATION_ERROR") => {
                return "MusicKit reported an authorization error. Apple did not return access to this page.";
            }
            _ => {}
        }
    }
    "MusicKit did not return access. Check that pop-ups are allowed and retry."
}

struct Controls {
    grant: Grant,
    status: Element,
    connect: HtmlButtonElement,
    disconnect: HtmlButtonElement,
    uploads: HtmlButtonElement,
    cancel: HtmlButtonElement,
}

impl Controls {
    fn show(&self, message: &str, authorized: Option<bool>) {
        self.cancel.set_hidden(true);
        let disabled = authorized.is_none();
        self.uploads.set_disabled(disabled);
        self.status.set_text_content(Some(message));
        self.connect.set_disabled(disabled);
        self.connect
            .set_text_content(Some(if authorized == Some(true) {
                "Recheck Apple Music access"
            } else {
                "Continue with Apple Music"
            }));
        self.disconnect.set_disabled(authorized != Some(true));
    }

    fn waiting(&self, message: &str) {
        self.show(message, None);
        self.cancel.set_hidden(false);
    }

    fn bind_cancel(self: &Rc<Self>, kit: MusicKit) {
        let controls = self.clone();
        let handler = Closure::<dyn FnMut()>::new(move || {
            controls.grant.cancel();
            let authorized = kit.authorized().ok();
            controls.show(
                match authorized {
                    Some(true) => "Check stopped. This browser is still signed in.",
                    Some(false) => {
                        "Stopped waiting. Close the Apple sign-in window if it’s still open."
                    }
                    None => "Stopped waiting. Reload to check your sign-in status.",
                },
                authorized,
            );
        });
        self.cancel
            .set_onclick(Some(handler.into_js_value().unchecked_ref()));
    }

    fn check(self: &Rc<Self>, kit: MusicKit, generation: u64) {
        let controls = self.clone();
        controls.waiting("Checking your storefront and library…");
        controls.disconnect.set_disabled(false);
        spawn_local(async move {
            let Some(intent) = controls.grant.start_check(generation) else {
                return;
            };
            let verification = verify(&kit, &controls.grant, generation).await;
            if !controls.grant.current(generation) {
                return;
            }
            let result = match verification {
                Ok(()) if intent == Intent::Uploads => {
                    check_upload(&kit, &controls.status, &controls.grant, generation).await
                }
                Ok(()) => Ok("Storefront and library access verified in this browser.".to_owned()),
                Err(message) => Err(message),
            };
            let authorized = kit.authorized().ok();
            if !controls.grant.finish_check(generation) {
                return;
            }
            let message = if authorized == Some(true) {
                result.as_deref().unwrap_or_else(|e| e)
            } else {
                "Apple Music disconnected. Sign in to try again."
            };
            controls.show(message, authorized);
        });
    }

    fn watch(self: &Rc<Self>, kit: &MusicKit) -> Result<(), JsValue> {
        let controls = self.clone();
        let current = kit.clone();
        let listener = Closure::<dyn FnMut()>::new(move || {
            let authorized = current.authorized().ok();
            match controls.grant.changed(authorized, js_sys::Date::now()) {
                Action::Ignore => {}
                Action::Confirming => controls.waiting("Apple returned access. Waiting for MusicKit to confirm your storefront…"),
                Action::Verify(generation) => controls.check(current.clone(), generation),
                Action::ShowStatus => controls.show(
                    match authorized {
                        Some(true) => "Signed in. Choose Check personal uploads to verify access and scan your library.",
                        Some(false) => "Signed out. Choose Check personal uploads to sign in and scan your library.",
                        None => "Could not read Apple Music authorization. Reload this page.",
                    },
                    authorized,
                ),
            }
        })
        .into_js_value();
        for event in ["authorizationStatusDidChange", "userTokenDidChange"] {
            kit.listen(event, listener.unchecked_ref())?;
        }
        Ok(())
    }

    fn bind(self: &Rc<Self>, kit: MusicKit, intent: Intent) {
        let button = match intent {
            Intent::Disconnect => &self.disconnect,
            Intent::Connect => &self.connect,
            Intent::Uploads => &self.uploads,
        };
        let disconnect = intent == Intent::Disconnect;
        let controls = self.clone();
        let handler = Closure::<dyn FnMut()>::new(move || {
            let kit = kit.clone();
            let controls = controls.clone();
            let attempt = controls.grant.begin_change(intent);
            if disconnect {
                controls.show("Disconnecting this browser…", None);
            } else {
                controls.waiting("Waiting for Apple Music…");
            }
            // Keep the popup in the caller's activation. A retry with an
            // existing grant must not prompt for credentials a second time.
            let started = web_sys::window()
                .and_then(|w| w.performance())
                .map(|p| p.now());
            let pending = if disconnect {
                kit.unauthorize().map(|value| Promise::resolve(&value))
            } else if kit.authorized() == Ok(true) {
                Ok(Promise::resolve(&JsValue::UNDEFINED))
            } else {
                kit.authorize()
            };
            spawn_local(async move {
                let result = match pending {
                    Ok(promise) => JsFuture::from(promise).await.map(|_| ()),
                    Err(error) => Err(error),
                };
                let authorized = kit.authorized().ok();
                match controls
                    .grant
                    .settled(attempt, authorized, js_sys::Date::now())
                {
                    Action::Ignore | Action::Confirming => return,
                    Action::Verify(generation) => return controls.check(kit, generation),
                    Action::ShowStatus => {}
                }
                let message = match (disconnect, authorized) {
                    (true, Some(false)) => "Disconnected.",
                    (true, _) => "Could not confirm disconnection.",
                    (false, Some(true)) => "Already signed in. Recheck access.",
                    (false, None) => "Could not read Apple Music authorization. Reload this page.",
                    (false, Some(false)) => match result {
                        Ok(()) => {
                            "Apple returned without an active grant. Retry when the sign-in window closes."
                        }
                        Err(error) => authorization_error(&error, started),
                    },
                };
                controls.show(message, authorized);
            });
        });
        button.set_onclick(Some(handler.into_js_value().unchecked_ref()));
    }
}

pub fn start() {
    let window = web_sys::window().unwrap();
    let document = window.document().unwrap();
    let element = |id| document.get_element_by_id(id).unwrap();
    let developer_status = element("developer-status");
    let controls = Rc::new(Controls {
        grant: Grant::default(),
        cancel: element("cancel").dyn_into().unwrap(),
        status: element("status"),
        connect: element("connect").dyn_into().unwrap(),
        uploads: element("uploads").dyn_into().unwrap(),
        disconnect: element("disconnect").dyn_into().unwrap(),
    });
    spawn_local(async move {
        let Ok(token) = developer_token(&window, false).await else {
            developer_status
                .set_text_content(Some("Could not load a developer token from this server."));
            controls.show("Check the server and reload.", None);
            return;
        };
        let (token, result) = crate::probe::preflight(
            token,
            async |value: &JsValue| check_developer(&window, value).await,
            async || developer_token(&window, true).await,
        )
        .await;
        show_developer_status(result, developer_status);
        let Ok(kit) = initialize(&token).await else {
            controls.show(
                "MusicKit could not start. Check developer access and reload.",
                None,
            );
            return;
        };
        controls.bind_cancel(kit.clone());
        if controls.watch(&kit).is_err() {
            controls.show("Could not monitor authorization. Reload to retry.", None);
            return;
        }
        for intent in [Intent::Connect, Intent::Uploads, Intent::Disconnect] {
            controls.bind(kit.clone(), intent);
        }
        match kit.authorized() {
            Ok(true) => controls.show(
                "Signed in. You can check personal uploads directly.",
                Some(true),
            ),
            Ok(false) => controls.show("This browser is signed out.", Some(false)),
            Err(_) => controls.show("Could not check authorization.", None),
        }
    });
}
