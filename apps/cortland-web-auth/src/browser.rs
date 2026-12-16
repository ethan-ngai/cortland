use crate::probe::{Check, Grant};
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

async fn verify(kit: &MusicKit, grant: &Grant, generation: u64) -> Result<(), JsValue> {
    let api = kit.api()?;
    for check in [Check::Storefront, Check::Library] {
        let response = JsFuture::from(api.music(check.path())?).await?;
        if !grant.current(generation) || !kit.authorized()? {
            return Err(JsValue::NULL);
        }
        let body = Reflect::get(&response, &"data".into())?;
        let errors = Reflect::get(&body, &"errors".into())?;
        if !errors.is_undefined() && errors.dyn_into::<Array>()?.length() != 0 {
            return Err(JsValue::NULL);
        }
        let data = Reflect::get(&body, &"data".into())?.dyn_into::<Array>()?;
        if data.length() == 0 && matches!(check, Check::Library) {
            continue;
        }
        let first = data.get(0);
        if !first.is_object() {
            return Err(JsValue::NULL);
        }
        let field = |key: &str| {
            Reflect::get(&first, &key.into())
                .ok()
                .and_then(|v| v.as_string())
                .unwrap_or_default()
        };
        if !check.accepts(data.length(), &field("type"), &field("id")) {
            return Err(JsValue::NULL);
        }
    }
    Ok(())
}

struct Controls {
    grant: Grant,
    status: Element,
    connect: HtmlButtonElement,
    disconnect: HtmlButtonElement,
}

impl Controls {
    fn show(&self, message: &str, authorized: Option<bool>) {
        self.status.set_text_content(Some(message));
        self.connect.set_disabled(authorized != Some(false));
        self.disconnect.set_disabled(authorized != Some(true));
    }

    fn watch(self: &Rc<Self>, kit: &MusicKit) -> Result<(), JsValue> {
        let controls = self.clone();
        let current = kit.clone();
        let listener = Closure::<dyn FnMut()>::new(move || {
            if controls.grant.changed() {
                controls.show(
                    "Apple Music authorization changed. Start a fresh check.",
                    current.authorized().ok(),
                );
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
            controls.grant.begin_change();
            controls.show("Waiting for Apple Music…", None);
            // Open Apple consent during the button's user activation.
            let pending = if disconnect {
                kit.unauthorize().map(|value| Promise::resolve(&value))
            } else {
                kit.authorize()
            };
            spawn_local(async move {
                let completed = match pending {
                    Ok(promise) => JsFuture::from(promise).await.is_ok(),
                    Err(_) => false,
                };
                let generation = controls.grant.finish_change();
                let authorized = kit.authorized().ok();
                let message = match (disconnect, completed, authorized) {
                    (true, true, Some(false)) => "Disconnected.",
                    (true, _, _) => "Could not confirm disconnection.",
                    (false, true, Some(true)) => {
                        controls.show("Checking your storefront and library…", None);
                        let result = verify(&kit, &controls.grant, generation).await;
                        if !controls.grant.current(generation) {
                            return;
                        }
                        if kit.authorized() != Ok(true) {
                            "Apple Music access changed during verification."
                        } else if result.is_ok() {
                            "Storefront and library access verified in this browser."
                        } else {
                            "Signed in, but the storefront or library check failed."
                        }
                    }
                    _ => "Sign-in was cancelled or could not finish.",
                };
                controls.show(message, kit.authorized().ok());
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
        controls.bind(kit.clone(), true);
        controls.bind(kit.clone(), false);
        match kit.authorized() {
            Ok(true) => controls.show(
                "An existing grant was found. Disconnect before testing fresh sign-in.",
                Some(true),
            ),
            Ok(false) => controls.show("Ready to sign in.", Some(false)),
            Err(_) => controls.show("Could not check authorization.", None),
        }
    });
}
