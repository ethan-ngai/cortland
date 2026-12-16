use js_sys::{Array, Object, Promise, Reflect};
use wasm_bindgen::prelude::*;
use wasm_bindgen_futures::{JsFuture, spawn_local};
use web_sys::{Element, HtmlButtonElement, Response};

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

    type Api;

    #[wasm_bindgen(method, getter, catch)]
    fn api(this: &MusicKit) -> Result<Api, JsValue>;

    #[wasm_bindgen(method, catch)]
    fn music(this: &Api, path: &str) -> Result<Promise, JsValue>;
}

async fn initialize(window: &web_sys::Window) -> Result<MusicKit, JsValue> {
    if window.location().protocol()? != "https:" {
        return Err(JsValue::NULL);
    }
    let response: Response = JsFuture::from(window.fetch_with_str("/music-token"))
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

async fn verify(kit: &MusicKit) -> Result<(), JsValue> {
    let api = kit.api()?;
    for (path, required) in [
        ("/v1/me/storefront", true),
        ("/v1/me/library/songs?limit=1", false),
    ] {
        let response = JsFuture::from(api.music(path)?).await?;
        let body = Reflect::get(&response, &"data".into())?;
        let data = Reflect::get(&body, &"data".into())?.dyn_into::<Array>()?;
        if required && data.length() != 1 {
            return Err(JsValue::NULL);
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Controls {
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

    fn bind(&self, kit: MusicKit, disconnect: bool) {
        let button = if disconnect {
            &self.disconnect
        } else {
            &self.connect
        };
        let controls = self.clone();
        let handler = Closure::<dyn FnMut()>::new(move || {
            let kit = kit.clone();
            let controls = controls.clone();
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
                let authorized = kit.authorized().ok();
                let message = match (disconnect, completed, authorized) {
                    (true, true, Some(false)) => "Disconnected.",
                    (true, _, _) => "Could not confirm disconnection.",
                    (false, true, Some(true)) => {
                        controls.show("Checking your storefront and library…", None);
                        if verify(&kit).await.is_ok() {
                            "Storefront and library access verified in this browser."
                        } else {
                            "Signed in, but the library check failed."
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
    let controls = Controls {
        status: element("status"),
        connect: element("connect").dyn_into().unwrap(),
        disconnect: element("disconnect").dyn_into().unwrap(),
    };
    spawn_local(async move {
        let Ok(kit) = initialize(&window).await else {
            controls.show(
                "MusicKit could not start. Check HTTPS and the developer token, then reload.",
                None,
            );
            return;
        };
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
