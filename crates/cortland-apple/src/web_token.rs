//! The public Apple Music web client publishes its developer token in its
//! entry module. Fetch only those two static resources, without user headers.
use crate::catalog::map_http_error;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cortland_core::{CoreError, CoreResult, TokenProvider};
use serde::Deserialize;
use std::{
    sync::Mutex,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const SITE: &str = "https://music.apple.com";
const SKEW: u64 = 60;

pub(crate) struct WebTokens {
    user: Zeroizing<String>,
    developer: WebDeveloperToken,
}

/// Public client configuration only. Never reads subscriber credentials.
#[derive(Default)]
pub struct WebDeveloperToken {
    cached: Mutex<Option<Developer>>,
}

struct Developer {
    value: Zeroizing<String>,
    expires: u64,
}

impl WebTokens {
    pub(crate) fn new(user: Zeroizing<String>) -> Self {
        Self {
            user,
            developer: WebDeveloperToken::default(),
        }
    }
}

impl WebDeveloperToken {
    pub fn get(&self) -> CoreResult<String> {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| unavailable())?
            .as_secs();
        self.get_or_fetch(now, || fetch(now))
    }

    fn get_or_fetch(
        &self,
        now: u64,
        load: impl FnOnce() -> CoreResult<Developer>,
    ) -> CoreResult<String> {
        // Only one caller downloads the bundle when many views open at once.
        let mut cached = self.cached.lock().map_err(|_| unavailable())?;
        if let Some(token) = cached.as_ref()
            && token.expires > now.saturating_add(SKEW)
        {
            return Ok(token.value.to_string());
        }
        let token = load()?;
        let value = token.value.to_string();
        *cached = Some(token);
        Ok(value)
    }
}

impl TokenProvider for WebTokens {
    fn developer_or_web_token(&self) -> CoreResult<String> {
        self.developer.get()
    }

    fn media_user_token(&self) -> CoreResult<Option<String>> {
        Ok(Some(self.user.to_string()))
    }
}

fn unavailable() -> CoreError {
    CoreError::Unavailable("Apple Music web developer token")
}

fn fetch(now: u64) -> CoreResult<Developer> {
    let agent = ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .new_agent();
    let read = |path: &str| {
        let response = agent
            .get(format!("{SITE}{path}"))
            .call()
            .map_err(map_http_error)?;
        if response.status() != 200 {
            return Err(unavailable());
        }
        response
            .into_body()
            .into_with_config()
            .limit(8 * 1024 * 1024)
            .read_to_string()
            .map_err(map_http_error)
    };
    let page = read("/us/new")?;
    let bundle =
        read(entry_path(&page).ok_or(CoreError::Unavailable("Apple Music entry module"))?)?;
    developer_from_module(&bundle, now).ok_or_else(unavailable)
}

// Restrict the asset to a single generated filename on the original host.
fn entry_path(html: &str) -> Option<&str> {
    html.split("<script ").skip(1).find_map(|tag| {
        let attrs = tag.split_once('>')?.0;
        let src = attrs.split_once("src=\"")?.1.split_once('"')?.0;
        let path = src.strip_prefix(SITE).unwrap_or(src);
        let hash = path.strip_prefix("/assets/index~")?.strip_suffix(".js")?;
        ((1..=128).contains(&hash.len())
            && hash
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')))
        .then_some(path)
    })
}

// Resolve the actual devToken binding. The bundle also contains unrelated
// tokens for Maps and other services. Never pick a JWT by position.
fn developer_from_module(js: &str, now: u64) -> Option<Developer> {
    let name = js.split("devToken:").skip(1).find_map(|s| {
        let (name, rest) = s.split_once(',')?;
        rest.starts_with("hostedAppMetadata:").then_some(name)
    })?;
    if !(1..=64).contains(&name.len())
        || !name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'$'))
    {
        return None;
    }
    let assignment = format!("{name}=\"");
    let mut candidates = js.match_indices(&assignment).filter_map(|(index, _)| {
        if !js[..index].ends_with([',', ' ', ';']) {
            return None;
        }
        let value = js[index + assignment.len()..].split_once('"')?.0;
        parse(value, now)
    });
    let token = candidates.next()?;
    candidates.next().is_none().then_some(token)
}

// Structural and freshness checks only. Apple validates the signature.
fn parse(value: &str, now: u64) -> Option<Developer> {
    #[derive(Deserialize)]
    struct Header {
        alg: String,
    }
    #[derive(Deserialize)]
    struct Claims {
        iat: u64,
        exp: u64,
        root_https_origin: Vec<String>,
        origin: Option<serde_json::Value>,
    }

    if value.len() > 8192 {
        return None;
    }
    let mut parts = value.split('.');
    let mut next = || URL_SAFE_NO_PAD.decode(parts.next()?).ok();
    let header: Header = serde_json::from_slice(&next()?).ok()?;
    let claims: Claims = serde_json::from_slice(&next()?).ok()?;
    if next()?.len() != 64
        || parts.next().is_some()
        || header.alg != "ES256"
        || claims.root_https_origin != ["apple.com"]
        || claims.origin.is_some()
        || claims.iat > now.saturating_add(SKEW)
        || claims.exp <= now.saturating_add(SKEW)
    {
        return None;
    }
    Some(Developer {
        value: Zeroizing::new(value.into()),
        expires: claims.exp,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    #[ignore = "requires the live public Apple Music site and storefront API"]
    fn live_public_developer_token() -> CoreResult<()> {
        let token = WebDeveloperToken::default().get()?;
        let data: serde_json::Value = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_secs(15)))
            .build()
            .new_agent()
            .get("https://api.music.apple.com/v1/storefronts/us")
            .header("Authorization", format!("Bearer {token}"))
            .call()
            .map_err(map_http_error)?
            .into_body()
            .into_with_config()
            .limit(1024 * 1024)
            .read_json()
            .map_err(map_http_error)?;
        assert!(data["data"][0]["id"] == "us");
        Ok(())
    }

    fn fixture(exp: u64) -> String {
        let encode = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        format!(
            "{}.{}.{}",
            encode(json!({"alg":"ES256"})),
            encode(json!({"iat":100,"exp":exp,"root_https_origin":["apple.com"]})),
            URL_SAFE_NO_PAD.encode([0; 64])
        )
    }

    #[test]
    fn only_the_music_client_binding_is_eligible() {
        let other = fixture(300);
        let music = fixture(400);
        let module = format!(
            r#"const m="{other}",x="{music}";initialize({{devToken:x,hostedAppMetadata:{{}}}})"#
        );
        assert!(developer_from_module(&module, 100).unwrap().value.as_str() == music);
        assert!(developer_from_module(&module, 340).is_none());
        assert!(developer_from_module(&module, 0).is_none());
        assert!(developer_from_module(&module.replace("devToken:x", "devToken:y"), 100).is_none());
        assert!(developer_from_module(&format!("{module};x=\"{other}\""), 100).is_none());
        assert!(developer_from_module(&module.replace(&music, "bad"), 100).is_none());
    }

    #[test]
    fn only_local_entry_modules_are_fetched() {
        for prefix in ["", SITE] {
            let html = format!(
                r#"<script type="module" crossorigin src="{prefix}/assets/index~ab-c_0.js"></script>"#
            );
            assert_eq!(entry_path(&html), Some("/assets/index~ab-c_0.js"));
        }
        for path in [
            "//other/assets/index~x.js",
            "https://music.apple.com.other/assets/index~x.js",
            "/assets/index~../x.js",
            "/assets/index~x.js?x=1",
            "/assets/index~x%2Fy.js",
        ] {
            assert!(entry_path(&format!(r#"<script src="{path}">"#)).is_none());
        }
    }

    #[test]
    fn concurrent_reads_share_renewal_without_replacing_the_grant() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let tokens = WebTokens::new(Zeroizing::new("user".into()));
        let count = AtomicUsize::new(0);
        for now in [100, 139, 140] {
            std::thread::scope(|scope| {
                for _ in 0..8 {
                    scope.spawn(|| {
                        tokens
                            .developer
                            .get_or_fetch(now, || {
                                count.fetch_add(1, Ordering::Relaxed);
                                Ok(parse(&fixture(now + 100), now).unwrap())
                            })
                            .unwrap();
                    });
                }
            });
        }
        assert_eq!(count.load(Ordering::Relaxed), 2);
        assert_eq!(tokens.media_user_token().unwrap().as_deref(), Some("user"));
        assert!(
            tokens
                .developer
                .get_or_fetch(180, || Err(unavailable()))
                .is_err()
        );
    }
}
