//! The public Apple Music web client publishes its developer token in its
//! entry module. Fetch only those two static resources, without user headers.
use crate::catalog::map_http_error;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use cortland_core::{CoreError, CoreResult, TokenProvider};
use serde::Deserialize;
use std::{
    sync::Mutex,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const SITE: &str = "https://music.apple.com";
// Every page names the same entry module. The signed-out home shell is about
// 76 KB, while /us/new embeds 2.5 MB of shelves.
const PAGES: [&str; 2] = ["/us/home", "/us/new"];
const SKEW: u64 = 60;
const RECHECK_INTERVAL: u64 = 60;
const FAILURE_BACKOFF: u64 = 5;

pub(crate) struct WebTokens {
    user: Zeroizing<String>,
    developer: WebDeveloperToken,
}

/// Public client configuration only. Never reads subscriber credentials.
#[derive(Default)]
pub struct WebDeveloperToken {
    supplied: Option<Developer>,
    cached: Mutex<Cache>,
}

#[derive(Default)]
struct Cache {
    token: Option<Developer>,
    next_recheck: u64,
    retry_after: u64,
}

struct Developer {
    value: Zeroizing<String>,
    expires: u64,
    // The hashed module filename that published this token.
    module: Option<String>,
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
    /// Maximum encoded size of a browser developer JWT.
    pub const MAX_BYTES: usize = 8192;

    /// Supply an explicitly browser-visible developer token. Never replace
    /// an expired or malformed override with a different developer's token.
    pub fn for_origin(value: String, origin: &str) -> CoreResult<Self> {
        let value = Zeroizing::new(value);
        let supplied = parse_for(&value, unix_time()?, Some(origin)).ok_or_else(unavailable)?;
        Ok(Self {
            supplied: Some(supplied),
            ..Self::default()
        })
    }

    pub fn get(&self) -> CoreResult<String> {
        if let Some(token) = &self.supplied {
            let now = unix_time()?;
            return (token.expires > now.saturating_add(SKEW))
                .then(|| token.value.to_string())
                .ok_or_else(unavailable);
        }
        self.get_or_fetch(unix_time, None, fetch_token)
    }

    /// Recheck a rejected public token subject to the shared refresh interval.
    /// A late rejection cannot evict a newer token or replace an override.
    pub fn recheck(&self, rejected: &str) -> CoreResult<String> {
        if self.supplied.is_some() {
            return self.get();
        }
        self.get_or_fetch(unix_time, Some(rejected), fetch_token)
    }

    fn get_or_fetch(
        &self,
        clock: impl Fn() -> CoreResult<u64>,
        rejected: Option<&str>,
        load: impl FnOnce(Option<&Developer>) -> CoreResult<Developer>,
    ) -> CoreResult<String> {
        // Only one caller downloads the bundle when many views open at once.
        let mut cached = self.cached.lock().map_err(|_| unavailable())?;
        let now = clock()?;
        if let Some(token) = cached.token.as_ref()
            && token.expires > now.saturating_add(SKEW)
            && (rejected != Some(token.value.as_str()) || now < cached.next_recheck)
        {
            return Ok(token.value.to_string());
        }
        // An invalid subscriber grant also yields 401. Avoid refetching the
        // same public bundle for each failed song, even if the reload fails.
        if now < cached.retry_after {
            return Err(unavailable());
        }
        // Waiting on the lock and downloading the bundle can each outlast
        // the failure backoff. Measure freshness again before publication.
        let result = load(cached.token.as_ref());
        let finished = clock()?;
        let token = result
            .and_then(|token| {
                (token.expires > finished.saturating_add(SKEW))
                    .then_some(token)
                    .ok_or_else(unavailable)
            })
            .inspect_err(|_| cached.retry_after = finished.saturating_add(FAILURE_BACKOFF))?;
        cached.retry_after = 0;
        cached.next_recheck = finished
            .saturating_add(RECHECK_INTERVAL)
            .min(token.expires.saturating_sub(SKEW));
        let value = token.value.to_string();
        cached.token = Some(token);
        Ok(value)
    }
}

fn unix_time() -> CoreResult<u64> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| unavailable())
}

impl TokenProvider for WebTokens {
    fn refresh_developer_token(&self, rejected: &str) -> CoreResult<Option<String>> {
        let value = self.developer.recheck(rejected)?;
        Ok((value != rejected).then_some(value))
    }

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

fn fetch_token(current: Option<&Developer>) -> CoreResult<Developer> {
    let agent = crate::http::agent();
    fetch(current, |path| {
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
    })
}

fn fetch(
    current: Option<&Developer>,
    read: impl Fn(&str) -> CoreResult<String>,
) -> CoreResult<Developer> {
    let mut entry = Err(CoreError::Unavailable("Apple Music entry module"));
    for page in PAGES {
        match read(page) {
            Ok(html) => {
                if let Some(path) = entry_path(&html) {
                    entry = Ok(path.to_owned());
                    break;
                }
            }
            // Another page on an unreachable host would only double the wait.
            Err(error @ CoreError::Network(_)) => return Err(error),
            Err(error) => entry = Err(error),
        }
    }
    let path = entry?;
    let now = unix_time()?;
    // Module names are content hashes, so an unchanged name means an unchanged
    // token. Skip the 3.4 MB module when only a recheck was needed.
    if let Some(current) = current
        && current.module.as_ref() == Some(&path)
        && let Some(token) = parse(&current.value, now)
    {
        return Ok(Developer {
            module: Some(path),
            ..token
        });
    }
    let bundle = read(&path)?;
    let token = developer_from_module(&bundle, now).ok_or_else(unavailable)?;
    Ok(Developer {
        module: Some(path),
        ..token
    })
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
    parse_for(value, now, None)
}

fn parse_for(value: &str, now: u64, origin: Option<&str>) -> Option<Developer> {
    #[derive(Deserialize)]
    struct Header {
        alg: String,
        kid: Option<String>,
    }
    #[derive(Deserialize)]
    struct Claims {
        iat: u64,
        exp: u64,
        iss: Option<String>,
        root_https_origin: Option<Vec<String>>,
        origin: Option<Vec<String>>,
    }

    if value.len() > WebDeveloperToken::MAX_BYTES {
        return None;
    }
    let mut parts = value.split('.');
    let mut next = || URL_SAFE_NO_PAD.decode(parts.next()?).ok();
    let header: Header = serde_json::from_slice(&next()?).ok()?;
    let claims: Claims = serde_json::from_slice(&next()?).ok()?;
    if next()?.len() != 64
        || parts.next().is_some()
        || header.alg != "ES256"
        || claims.iat > now.saturating_add(SKEW)
        || claims.exp <= now.saturating_add(SKEW)
    {
        return None;
    }
    match origin {
        None => {
            if claims.root_https_origin? != ["apple.com"] || claims.origin.is_some() {
                return None;
            }
        }
        Some(origin) => {
            let identifier = |s: &str| {
                s.len() == 10
                    && s.bytes()
                        .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            };
            if !identifier(&header.kid?)
                || !identifier(&claims.iss?)
                || claims.root_https_origin.is_some()
                || claims
                    .origin
                    .is_some_and(|allowed| !allowed.iter().any(|v| v == origin))
                || claims.iat >= claims.exp
            {
                return None;
            }
        }
    }
    Some(Developer {
        value: Zeroizing::new(value.into()),
        expires: claims.exp,
        module: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::time::Duration;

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
    fn browser_override_checks_origin_lifetime_and_developer_shape() {
        let origin = "http://127.0.0.1:59387";
        let encode = |value: serde_json::Value| URL_SAFE_NO_PAD.encode(value.to_string());
        let token = format!(
            "{}.{}.{}",
            encode(json!({"alg":"ES256","kid":"ABCD123456"})),
            encode(json!({"iss":"TEAM123456","iat":100,"exp":300,"origin":[origin]})),
            URL_SAFE_NO_PAD.encode([0; 64])
        );
        assert!(parse_for(&token, 100, Some(origin)).is_some());
        assert!(parse_for(&token, 100, Some("http://127.0.0.1:59388")).is_none());
        assert!(parse_for(&token, 240, Some(origin)).is_none());
        assert!(parse_for(&fixture(300), 100, Some(origin)).is_none());
        assert!(parse_for("subscriber", 100, Some(origin)).is_none());
        assert!(parse(&token, 100).is_none());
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
    fn concurrent_rejections_refresh_once_and_never_evict_a_newer_token() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        let cache = WebDeveloperToken::default();
        let count = AtomicUsize::new(0);
        let old = cache
            .get_or_fetch(|| Ok(100), None, |_| Ok(parse(&fixture(500), 100).unwrap()))
            .unwrap();
        let new = fixture(600);
        assert_eq!(
            cache
                .get_or_fetch(|| Ok(110), Some(&old), |_| panic!())
                .unwrap(),
            old
        );
        std::thread::scope(|scope| {
            for _ in 0..8 {
                scope.spawn(|| {
                    let result = cache.get_or_fetch(
                        || Ok(170),
                        Some(&old),
                        |_| {
                            count.fetch_add(1, Ordering::Relaxed);
                            Ok(parse(&new, 170).unwrap())
                        },
                    );
                    assert_eq!(result.unwrap(), new);
                });
            }
        });
        assert_eq!(count.load(Ordering::Relaxed), 1);
        assert_eq!(
            cache
                .get_or_fetch(|| Ok(250), Some(&old), |_| panic!())
                .unwrap(),
            new
        );
        assert!(
            cache
                .get_or_fetch(|| Ok(250), Some(&new), |_| Err(unavailable()))
                .is_err()
        );
        assert!(
            cache
                .get_or_fetch(|| Ok(251), Some(&new), |_| panic!())
                .is_err()
        );
        assert_eq!(
            cache.get_or_fetch(|| Ok(251), None, |_| panic!()).unwrap(),
            new
        );
    }

    #[test]
    fn slow_load_checks_expiry_and_backs_off_from_completion() {
        let cache = WebDeveloperToken::default();
        let now = std::cell::Cell::new(100);
        let clock = || Ok(now.get());
        assert!(
            cache
                .get_or_fetch(clock, None, |_| {
                    now.set(120);
                    Ok(parse(&fixture(180), 100).unwrap())
                })
                .is_err()
        );
        now.set(124);
        assert!(cache.get_or_fetch(clock, None, |_| panic!()).is_err());
        now.set(125);
        let token = cache
            .get_or_fetch(clock, None, |_| {
                now.set(140);
                Ok(parse(&fixture(500), 125).unwrap())
            })
            .unwrap();
        now.set(199);
        assert_eq!(
            cache
                .get_or_fetch(clock, Some(&token), |_| panic!())
                .unwrap(),
            token
        );
    }

    #[test]
    fn failed_initial_load_backs_off_then_recovers() {
        let cache = WebDeveloperToken::default();
        assert!(
            cache
                .get_or_fetch(|| Ok(100), None, |_| Err(unavailable()))
                .is_err()
        );
        assert!(cache.get_or_fetch(|| Ok(101), None, |_| panic!()).is_err());
        let token =
            cache.get_or_fetch(|| Ok(105), None, |_| Ok(parse(&fixture(300), 105).unwrap()));
        assert_eq!(token.unwrap(), fixture(300));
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
                            .get_or_fetch(
                                || Ok(now),
                                None,
                                |_| {
                                    count.fetch_add(1, Ordering::Relaxed);
                                    Ok(parse(&fixture(now + 100), now).unwrap())
                                },
                            )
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
                .get_or_fetch(|| Ok(180), None, |_| Err(unavailable()))
                .is_err()
        );
    }

    #[test]
    fn rechecks_reuse_an_unchanged_module_and_fall_back_to_the_larger_page() {
        use std::cell::RefCell;
        let expires = unix_time().unwrap() + 3600;
        let (old, new) = (fixture(expires), fixture(expires + 60));
        let requests = RefCell::new(Vec::new());
        let page = |hash: &str| format!(r#"<script src="/assets/index~{hash}.js"></script>"#);
        let site = |home: CoreResult<String>, hash: &str, token: &str| {
            let home = RefCell::new(Some(home));
            let (listing, token) = (page(hash), token.to_owned());
            let requests = &requests;
            move |path: &str| {
                requests.borrow_mut().push(path.to_owned());
                match path {
                    "/us/home" => home.borrow_mut().take().unwrap(),
                    "/us/new" => Ok(listing.clone()),
                    _ => Ok(format!(
                        r#"const x="{token}";init({{devToken:x,hostedAppMetadata:{{}}}})"#
                    )),
                }
            }
        };

        let first = fetch(None, site(Ok(page("a")), "a", &old)).unwrap();
        assert_eq!(first.value.as_str(), old);
        assert_eq!(requests.take(), ["/us/home", "/assets/index~a.js"]);

        let same = fetch(Some(&first), site(Ok(page("a")), "a", &new)).unwrap();
        assert_eq!(same.value.as_str(), old);
        assert_eq!(requests.take(), ["/us/home"]);

        let changed = fetch(Some(&same), site(Ok(page("b")), "b", &new)).unwrap();
        assert_eq!(changed.value.as_str(), new);
        assert_eq!(requests.take(), ["/us/home", "/assets/index~b.js"]);

        for home in [Err(unavailable()), Ok(String::new())] {
            let token = fetch(None, site(home, "c", &new)).unwrap();
            assert_eq!(token.value.as_str(), new);
            assert_eq!(
                requests.take(),
                ["/us/home", "/us/new", "/assets/index~c.js"]
            );
        }

        let expired = Developer {
            expires: 0,
            value: Zeroizing::new(fixture(200)),
            module: Some("/assets/index~c.js".into()),
        };
        let renewed = fetch(Some(&expired), site(Ok(page("c")), "c", &new)).unwrap();
        assert_eq!(renewed.value.as_str(), new);
    }
}
