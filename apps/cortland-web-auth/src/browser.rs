use crate::probe::upload::{Page, Scan, Step};
use crate::probe::{Action, Grant};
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

async fn initialize(window: &web_sys::Window) -> Result<MusicKit, JsValue> {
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
    options.set_mode(RequestMode::SameOrigin);
    options.set_redirect(RequestRedirect::Error);
    let response: Response =
        JsFuture::from(window.fetch_with_str_and_init("/music-token", &options))
            .await?
            .dyn_into()?;
    if !response.ok() || response.redirected() {
        return Err(JsValue::NULL);
    }
    let token = JsFuture::from(response.text()?).await?;
    let app = Object::new();
    Reflect::set(&app, &"name".into(), &"Cortland".into())?;
    Reflect::set(&app, &"build".into(), &env!("CARGO_PKG_VERSION").into())?;
    let options = Object::new();
    Reflect::set(&options, &"developerToken".into(), &token)?;
    Reflect::set(&options, &"app".into(), &app)?;
    JsFuture::from(MusicKit::configure(&options)?).await?;
    MusicKit::instance()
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

async fn check_upload(
    kit: &MusicKit,
    grant: &Grant,
    generation: u64,
) -> Result<String, &'static str> {
    let fetch = async |path: String| -> Result<Page, &'static str> {
        let body = request(kit, grant, generation, &path)
            .await
            .map_err(|_| "Apple Music library request failed. Try again.")?;
        let json = js_sys::JSON::stringify(&body)
            .ok()
            .and_then(|v| v.as_string())
            .ok_or("Unreadable response.")?;
        serde_json::from_str(&json).map_err(|_| "Unexpected library response.")
    };
    let mut scan = Scan::default();
    loop {
        let page = fetch(scan.path()).await?;
        match scan.accept(page)? {
            Step::Next => continue,
            Step::Done(message) => return Ok(message.into()),
            Step::Verify(id) => {
                let page = fetch(format!(
                    "/v1/me/library/songs/{id}?include=catalog,albums,artists"
                ))
                .await?;
                return page.report(&id);
            }
        }
    }
}

async fn verify(kit: &MusicKit, grant: &Grant, generation: u64) -> Result<(), Check> {
    for check in [Check::Storefront, Check::Library] {
        let body = request(kit, grant, generation, check.path())
            .await
            .map_err(|_| check)?;
        let data = Reflect::get(&body, &"data".into())
            .and_then(|v| v.dyn_into::<Array>())
            .map_err(|_| check)?;
        if data.length() == 0 && check.accepts(0, "", "") {
            continue;
        }
        let first = data.get(0);
        if !first.is_object() {
            return Err(check);
        }
        let field = |key: &str| {
            Reflect::get(&first, &key.into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        };
        if !check.accepts(data.length() as usize, &field("type"), &field("id")) {
            return Err(check);
        }
    }
    Ok(())
}

// Only report recognized error categories. SDK values may contain credentials.
fn authorization_error(error: &JsValue) -> &'static str {
    for field in ["name", "code", "errorCode"] {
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
}

impl Controls {
    fn show(&self, message: &str, authorized: Option<bool>) {
        self.uploads.set_disabled(true);
        self.status.set_text_content(Some(message));
        self.connect.set_disabled(authorized.is_none());
        self.connect
            .set_text_content(Some(if authorized == Some(true) {
                "Recheck Apple Music access"
            } else {
                "Continue with Apple Music"
            }));
        self.disconnect.set_disabled(authorized != Some(true));
    }

    fn bind_uploads(self: &Rc<Self>, kit: MusicKit) {
        let controls = self.clone();
        let handler = Closure::<dyn FnMut()>::new(move || {
            let controls = controls.clone();
            let kit = kit.clone();
            let generation = controls.grant.generation();
            controls.show("Checking for a personal upload…", Some(true));
            spawn_local(async move {
                let result = check_upload(&kit, &controls.grant, generation).await;
                if !controls.grant.current(generation) {
                    return;
                }
                let authorized = kit.authorized().ok();
                if authorized == Some(true) {
                    controls.show(result.as_deref().unwrap_or_else(|e| e), authorized);
                    controls.uploads.set_disabled(false);
                } else {
                    controls.show(
                        "Apple Music access changed during verification.",
                        authorized,
                    );
                }
            });
        });
        self.uploads
            .set_onclick(Some(handler.into_js_value().unchecked_ref()));
    }

    fn check(self: &Rc<Self>, kit: MusicKit, generation: u64) {
        let controls = self.clone();
        controls.show("Checking your storefront and library…", None);
        spawn_local(async move {
            if !controls.grant.start_check(generation) {
                return;
            }
            let result = verify(&kit, &controls.grant, generation).await;
            let authorized = kit.authorized().ok();
            if !controls.grant.current(generation) {
                return;
            }
            let message = match (authorized, result) {
                (Some(true), Ok(())) => {
                    controls.show(
                        "Storefront and library access verified in this browser.",
                        authorized,
                    );
                    controls.uploads.set_disabled(false);
                    return;
                }
                (Some(true), Err(Check::Storefront)) => {
                    "Signed in, but Apple Music could not verify your storefront. Recheck access."
                }
                (Some(true), Err(Check::Library)) => {
                    "Storefront verified, but the library check failed. Recheck access."
                }
                _ => "Apple Music access changed during verification.",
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
                Action::Verify(generation) => controls.check(current.clone(), generation),
                Action::ShowStatus => controls.show(
                    "Apple Music access changed. Check access again.",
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

    fn bind(self: &Rc<Self>, kit: MusicKit, disconnect: bool) {
        let button = if disconnect {
            &self.disconnect
        } else {
            &self.connect
        };
        let controls = self.clone();
        let handler = Closure::<dyn FnMut()>::new(move || {
            let kit = kit.clone();
            let controls = controls.clone();
            let attempt = controls.grant.begin_change(disconnect);
            controls.show("Waiting for Apple Music…", None);
            // Keep the popup in the caller's activation. A retry with an
            // existing grant must not prompt for credentials a second time.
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
                    Action::Ignore => return,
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
                        Err(error) => authorization_error(&error),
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
    let controls = Rc::new(Controls {
        grant: Grant::default(),
        status: element("status"),
        connect: element("connect").dyn_into().unwrap(),
        uploads: element("uploads").dyn_into().unwrap(),
        disconnect: element("disconnect").dyn_into().unwrap(),
    });
    spawn_local(async move {
        let Ok(kit) = initialize(&window).await else {
            controls.show(
                "MusicKit could not start. Check the local connection and developer token, then reload.",
                None,
            );
            return;
        };
        if controls.watch(&kit).is_err() {
            controls.show("Could not monitor authorization. Reload to retry.", None);
            return;
        }
        controls.bind_uploads(kit.clone());
        controls.bind(kit.clone(), true);
        controls.bind(kit.clone(), false);
        match kit.authorized() {
            Ok(true) => controls.show(
                "Already signed in. Recheck access to verify your storefront and library.",
                Some(true),
            ),
            Ok(false) => controls.show("Ready to sign in.", Some(false)),
            Err(_) => controls.show("Could not check authorization.", None),
        }
    });
}
