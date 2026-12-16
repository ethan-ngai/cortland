//! Saved Store sessions, adapted from apple-auth's client/store.cpp (see LICENSE).
//! A Music User Token and a Store password token are distinct credentials.
use super::{LibrarySync, Reader, Store};

use cortland_core::{CoreError, CoreResult};
use serde::{Deserialize, Serialize};

mod login;
pub use login::{LoginStep, StoreDevice, StoreLogin};
use sha2::{Digest, Sha256};
use std::{
    cmp::Reverse,
    io::{ErrorKind, Read},
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::{SystemTime, UNIX_EPOCH},
};
use ureq::http::{HeaderMap, HeaderValue, header};
use url::Url;
use zeroize::{Zeroize, Zeroizing};

pub(crate) const SESSION_FILE: &str = "STORE_SESSION.plist";
const LIMIT: usize = 1 << 20;
fn invalid() -> CoreError {
    CoreError::AuthRequired("Invalid Apple Store session".into())
}

#[derive(Default, Deserialize, Serialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "kebab-case")]
pub enum StoreProtocol {
    #[default]
    AndroidMusic,
    MacosAccounts,
    Configurator,
}

#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum AccountId {
    Numeric(u64),
    Text(String),
}

#[derive(Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
struct Account {
    ds_person_id: AccountId,
    password_token: String,
}

impl Drop for Account {
    fn drop(&mut self) {
        self.password_token.zeroize();
    }
}

#[derive(Deserialize, Serialize)]
struct Cookie {
    name: String,
    value: String,
    domain: String,
    path: String,
    expires: i64,
    host_only: bool,
}

impl Drop for Cookie {
    fn drop(&mut self) {
        self.value.zeroize();
    }
}

fn clean(value: &str) -> bool {
    value.len() <= 32 * 1024 && value.bytes().all(|b| b == b' ' || b.is_ascii_graphic())
}

fn now() -> CoreResult<i64> {
    Ok(SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| invalid())?
        .as_secs() as i64)
}

impl Cookie {
    fn from_response(line: &str, url: &Url, now: i64) -> Option<Self> {
        if line.len() > 16 * 1024 {
            return None;
        }
        let cookie = cookie::Cookie::parse(line).ok()?;
        let host = url.domain()?;
        let domain = cookie.domain().unwrap_or(host).to_ascii_lowercase();
        if host != domain
            && !host
                .strip_suffix(&domain)
                .is_some_and(|prefix| prefix.ends_with('.'))
        {
            return None;
        }
        let path = cookie
            .path()
            .filter(|p| p.starts_with('/'))
            .unwrap_or_else(|| {
                let path = url.path();
                &path[..=path.rfind('/').unwrap_or(0)]
            });
        let expires = match cookie.max_age() {
            Some(age) => now.saturating_add(age.whole_seconds().clamp(0, 10 * 366 * 86400)),
            None => cookie
                .expires_datetime()
                .map_or(0, |t| t.unix_timestamp().max(1)),
        };
        let result = Self {
            name: cookie.name().into(),
            value: cookie.value().into(),
            domain,
            path: path.into(),
            expires,
            host_only: cookie.domain().is_none(),
        };
        result.valid().then_some(result)
    }

    fn valid(&self) -> bool {
        !self.name.is_empty()
            && !self.name.contains(['=', ';', ' ', ','])
            && !self.value.contains(';')
            && (self.domain == "apple.com" || self.domain.ends_with(".apple.com"))
            && self.path.starts_with('/')
            && [&self.name, &self.value, &self.domain, &self.path]
                .iter()
                .all(|s| clean(s))
    }

    fn matches(&self, host: &str, path: &str, now: i64) -> bool {
        (self.expires == 0 || self.expires > now)
            && (host == self.domain
                || (!self.host_only
                    && host
                        .strip_suffix(&self.domain)
                        .is_some_and(|prefix| prefix.ends_with('.'))))
            && path.strip_prefix(&self.path).is_some_and(|tail| {
                tail.is_empty() || self.path.ends_with('/') || tail.starts_with('/')
            })
    }
}

#[derive(Deserialize, Serialize)]
struct Document {
    kind: String,
    version: u32,
    #[serde(default)]
    protocol: StoreProtocol,
    account: Account,
    guid: String,
    storefront: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    user_agent: Option<String>,
    cookies: Vec<Cookie>,
}

/// Validated version-one apple-auth session. Never log or serialize its headers.
pub struct SavedSession {
    document: Document,
    id: String,
}

fn sensitive(value: &str) -> CoreResult<HeaderValue> {
    let mut header = HeaderValue::from_str(value).map_err(|_| invalid())?;
    header.set_sensitive(true);
    Ok(header)
}

impl SavedSession {
    pub fn from_plist(bytes: &[u8]) -> CoreResult<Self> {
        if bytes.len() > LIMIT {
            return Err(invalid());
        }
        let doc: Document = plist::from_bytes(bytes).map_err(|_| invalid())?;
        Self::validate(doc)
    }

    fn validate(mut doc: Document) -> CoreResult<Self> {
        let id = match &doc.account.ds_person_id {
            AccountId::Numeric(id) => id.to_string(),
            AccountId::Text(id) => id.clone(),
        };
        if doc.kind != "apple-auth-store"
            || doc.version != 1
            || !(1..=32).contains(&id.len())
            || !id.bytes().all(|b| b.is_ascii_digit())
            || [&doc.account.password_token, &doc.guid, &doc.storefront]
                .iter()
                .any(|s| s.is_empty() || !clean(s))
            || doc.user_agent.as_deref().is_some_and(|s| !clean(s))
            || doc.cookies.len() > 256
            || !doc.cookies.iter().all(Cookie::valid)
        {
            return Err(invalid());
        }
        doc.cookies.sort_by_key(|cookie| Reverse(cookie.path.len()));
        Ok(Self { document: doc, id })
    }

    pub fn account_id(&self) -> &str {
        &self.id
    }
    pub fn storefront(&self) -> &str {
        &self.document.storefront
    }

    /// Bind to the device that issued the session. Obtain new device headers
    /// for each bag and DAAP request, including the signature for an empty GET.
    pub fn connect_with(
        self,
        protocol: StoreProtocol,
        guid: &str,
        device: impl Fn(&Url) -> CoreResult<HeaderMap> + Send + Sync + 'static,
    ) -> CoreResult<LibrarySync<impl super::StoreSession + 'static>> {
        if self.document.protocol != protocol || self.document.guid != guid {
            return Err(invalid());
        }
        self.connect(device)
    }

    fn connect(
        self,
        device: impl Fn(&Url) -> CoreResult<HeaderMap> + Send + Sync + 'static,
    ) -> CoreResult<LibrarySync<impl super::StoreSession + 'static>> {
        let session = Arc::new(Mutex::new(self));
        let updates = session.clone();
        LibrarySync::connect(Store::discover_with(
            move |url: &Url| {
                let base = device(url)?;
                session
                    .lock()
                    .map_err(|_| invalid())?
                    .headers(url, now()?, base)
            },
            move |url, headers| {
                updates
                    .lock()
                    .map_err(|_| invalid())?
                    .update(url, headers, now()?)
            },
        )?)
    }

    fn update(&mut self, url: &Url, headers: &HeaderMap, now: i64) -> CoreResult<()> {
        update_cookies(&mut self.document.cookies, url, headers, now)
    }

    fn headers(&self, url: &Url, now: i64, mut headers: HeaderMap) -> CoreResult<HeaderMap> {
        if !super::store::valid_endpoint(url) {
            return Err(invalid());
        }
        let doc = &self.document;
        common_headers(&mut headers, doc.protocol, doc.user_agent.as_deref())?;
        headers.insert("x-dsid", sensitive(&self.id)?);
        headers.insert("x-token", sensitive(&doc.account.password_token)?);
        headers.insert("x-apple-store-front", sensitive(&doc.storefront)?);
        apply_cookies(&doc.cookies, url, now, &mut headers)?;
        Ok(headers)
    }
}

fn update_cookies(
    cookies: &mut Vec<Cookie>,
    url: &Url,
    headers: &HeaderMap,
    now: i64,
) -> CoreResult<()> {
    cookies.retain(|c| c.expires == 0 || c.expires > now);
    for line in headers.get_all(header::SET_COOKIE) {
        let Some(next) = line
            .to_str()
            .ok()
            .and_then(|line| Cookie::from_response(line, url, now))
        else {
            continue;
        };
        cookies.retain(|c| c.name != next.name || c.domain != next.domain || c.path != next.path);
        if next.expires == 0 || next.expires > now {
            if cookies.len() >= 256 {
                return Err(invalid());
            }
            cookies.push(next);
        }
    }
    cookies.sort_by_key(|cookie| Reverse(cookie.path.len()));
    Ok(())
}

fn common_headers(
    headers: &mut HeaderMap,
    protocol: StoreProtocol,
    agent: Option<&str>,
) -> CoreResult<()> {
    let configurator = protocol == StoreProtocol::Configurator;
    headers
        .entry(header::CONTENT_TYPE)
        .or_insert(HeaderValue::from_static(if configurator {
            "application/x-www-form-urlencoded; charset=utf-8"
        } else {
            "application/x-apple-plist"
        }));
    headers
        .entry(header::ACCEPT_LANGUAGE)
        .or_insert(HeaderValue::from_static(if configurator {
            "en"
        } else {
            "en-US"
        }));
    if let Some(agent) = agent {
        headers.insert(
            header::USER_AGENT,
            HeaderValue::from_str(agent).map_err(|_| invalid())?,
        );
    } else {
        headers
            .entry(header::USER_AGENT)
            .or_insert(HeaderValue::from_static(concat!(
                "Cortland/",
                env!("CARGO_PKG_VERSION")
            )));
    }
    Ok(())
}

fn apply_cookies(jar: &[Cookie], url: &Url, now: i64, headers: &mut HeaderMap) -> CoreResult<()> {
    let host = url.domain().ok_or_else(invalid)?;
    headers.remove(header::COOKIE);
    let mut cookies = Zeroizing::new(String::new());
    for cookie in jar.iter().filter(|c| c.matches(host, url.path(), now)) {
        if !cookies.is_empty() {
            cookies.push_str("; ");
        }
        cookies.push_str(&cookie.name);
        cookies.push('=');
        cookies.push_str(&cookie.value);
    }
    if !cookies.is_empty() {
        headers.insert(header::COOKIE, sensitive(&cookies)?);
    }
    Ok(())
}

struct Cached {
    digest: [u8; 32],
    read: Arc<Reader>,
}

/// Only open the subscriber's session for explicit sync requests.
/// A replaced profile must not retain the old subscriber's DAAP connection.
pub(crate) struct ProfileSync {
    path: PathBuf,
    device: Option<Arc<dyn StoreDevice>>,
    cached: Mutex<Option<Cached>>,
}

/// Load and invalidate account-bound readers without requiring a saved profile
/// in clients that only use in-memory authorization.
pub(crate) trait ReaderProvider: Send + Sync {
    fn reader(&self) -> CoreResult<Option<Arc<Reader>>>;
    fn invalidate(&self, reader: &Arc<Reader>);
}

impl ProfileSync {
    pub(crate) fn new(profile: &Path, device: Option<Arc<dyn StoreDevice>>) -> Self {
        Self {
            path: profile.join(SESSION_FILE),
            device,
            cached: Mutex::default(),
        }
    }
}

impl ReaderProvider for ProfileSync {
    fn invalidate(&self, reader: &Arc<Reader>) {
        if let Ok(mut cached) = self.cached.lock()
            && cached
                .as_ref()
                .is_some_and(|entry| Arc::ptr_eq(reader, &entry.read))
        {
            *cached = None;
        }
    }

    fn reader(&self) -> CoreResult<Option<Arc<Reader>>> {
        let mut slot = self.cached.lock().map_err(|_| invalid())?;
        let file = match crate::profile::open_profile_file(&self.path) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                *slot = None;
                return Ok(None);
            }
            Err(_) => return Err(invalid()),
        };
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if file.metadata().map_err(|_| invalid())?.permissions().mode() & 0o077 != 0 {
                return Err(invalid());
            }
        }
        let mut bytes = Zeroizing::new(Vec::new());
        file.take(LIMIT as u64 + 1)
            .read_to_end(&mut bytes)
            .map_err(|_| invalid())?;
        let digest = Sha256::digest(&bytes).into();
        if let Some(cached) = slot.as_ref()
            && cached.digest == digest
        {
            return Ok(Some(cached.read.clone()));
        }
        *slot = None;
        let session = SavedSession::from_plist(&bytes)?;
        let device = self.device.clone();
        if let Some(device) = device.as_deref() {
            session.check_device(device)?;
        }
        let sync = session.connect(move |url| match &device {
            Some(provider) => provider.authorize_get(url),
            None => Ok(HeaderMap::new()),
        })?;
        let read = Arc::new(sync.boxed());
        *slot = Some(Cached {
            digest,
            read: read.clone(),
        });
        Ok(Some(read))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    fn fixture() -> Value {
        json!({
            "kind":"apple-auth-store","version":1,"guid":"fixture",
            "account":{"dsPersonId":123,"passwordToken":"private-test-value"},
            "storefront":"123-1","user_agent":"fixture-agent",
            "cookies":[
                {"name":"root","value":"a","domain":"apple.com","path":"/","expires":0,"host_only":false},
                {"name":"first","value":"b","domain":"library.itunes.apple.com","path":"/sync","expires":101,"host_only":true},
                {"name":"second","value":"c","domain":"itunes.apple.com","path":"/sync","expires":0,"host_only":false}
            ]
        })
    }

    fn parse(doc: &Value) -> CoreResult<SavedSession> {
        let mut bytes = vec![];
        plist::to_writer_binary(&mut bytes, doc).unwrap();
        SavedSession::from_plist(&bytes)
    }

    fn url() -> Url {
        Url::parse("https://library.itunes.apple.com/sync/login").unwrap()
    }

    #[test]
    fn scopes_orders_and_redacts_credentials() {
        let session = parse(&fixture()).unwrap();
        let mut base = HeaderMap::new();
        base.insert("X-Token", "wrong".parse().unwrap());
        base.insert("Cookie", "unrelated".parse().unwrap());
        base.insert("X-Test", "preserved".parse().unwrap());
        let headers = session.headers(&url(), 100, base).unwrap();
        assert_eq!(headers["cookie"], "first=b; second=c; root=a");
        assert_eq!(headers["x-token"], "private-test-value");
        assert_eq!(headers["x-dsid"], "123");
        assert_eq!(headers["x-test"], "preserved");
        assert!(!format!("{headers:?}").contains("private-test-value"));
        assert!(headers["cookie"].is_sensitive());
        let check = |mut target: Url, host: &str, path: &str, time| {
            target.set_host(Some(host)).unwrap();
            target.set_path(path);
            session.headers(&target, time, HeaderMap::new()).unwrap()["cookie"].clone()
        };
        assert_eq!(
            check(url(), "library.itunes.apple.com", "/sync", 101),
            "second=c; root=a"
        );
        assert_eq!(
            check(url(), "other.itunes.apple.com", "/sync", 100),
            "second=c; root=a"
        );
        assert_eq!(
            check(url(), "library.itunes.apple.com", "/syncing", 100),
            "root=a"
        );
        for bad in [
            "http://library.itunes.apple.com",
            "https://library.itunes.apple.com.example.org",
            "https://user@library.itunes.apple.com",
            "https://library.itunes.apple.com:8081",
        ] {
            assert!(
                session
                    .headers(&Url::parse(bad).unwrap(), 100, HeaderMap::new())
                    .is_err()
            );
        }
    }

    #[test]
    fn receives_replacements_and_deletions_only_from_matching_domains() {
        let mut session = parse(&fixture()).unwrap();
        let mut response = HeaderMap::new();
        for line in [
            "root=d; Domain=.apple.com; Path=/; Max-Age=3",
            "first=delete; Path=/sync; Max-Age=0",
            "other=e; Domain=other.itunes.apple.com",
            "local=f; Secure",
        ] {
            response.append(header::SET_COOKIE, line.parse().unwrap());
        }
        session.update(&url(), &response, 100).unwrap();
        let cookies =
            |now| session.headers(&url(), now, HeaderMap::new()).unwrap()["cookie"].clone();
        assert_eq!(cookies(102), "local=f; second=c; root=d");
        assert_eq!(cookies(103), "local=f; second=c");
    }

    #[test]
    fn xml_preserves_text_ids_and_checks_device_before_network() {
        let mut doc = fixture();
        doc["account"]["dsPersonId"] = json!("00123");
        let mut bytes = vec![];
        plist::to_writer_xml(&mut bytes, &doc).unwrap();
        let session = SavedSession::from_plist(&bytes).unwrap();
        assert_eq!(session.account_id(), "00123");
        assert!(
            session
                .connect_with(StoreProtocol::AndroidMusic, "different", |_| panic!())
                .is_err()
        );
        assert!(
            parse(&doc)
                .unwrap()
                .connect_with(StoreProtocol::Configurator, "fixture", |_| panic!())
                .is_err()
        );
    }

    #[test]
    fn rejects_bad_state_without_echoing_secrets() {
        for (pointer, value) in [
            ("/version", json!(2)),
            ("/kind", json!("unknown")),
            ("/guid", json!("")),
            ("/account/dsPersonId", json!("123e4")),
            (
                "/account/passwordToken",
                json!("private-test-value\r\nX: y"),
            ),
            ("/cookies/0/name", json!("bad=")),
            ("/cookies/0/value", json!("a;b")),
            ("/cookies/0/domain", json!("notapple.com")),
            ("/cookies/0/path", json!("relative")),
            (
                "/cookies",
                json!(vec![fixture()["cookies"][0].clone(); 257]),
            ),
        ] {
            let mut doc = fixture();
            *doc.pointer_mut(pointer).unwrap() = value;
            let err = parse(&doc).err().expect(pointer);
            assert!(!err.to_string().contains("private-test-value"));
        }
        assert!(SavedSession::from_plist(&vec![0; LIMIT + 1]).is_err());
    }

    #[test]
    fn profile_removal_and_replacement_discard_cached_reader() {
        let dir = tempfile::tempdir().unwrap();
        let sync = ProfileSync::new(dir.path(), None);
        struct Unused;
        impl crate::daap::StoreSession for Unused {
            fn get(&self, _: &str, _: &[(&str, &str)], _: usize) -> CoreResult<Vec<u8>> {
                panic!()
            }
        }
        let seed = || {
            *sync.cached.lock().unwrap() = Some(Cached {
                digest: Sha256::digest(b"fixture").into(),
                read: Arc::new(Reader {
                    store: Box::new(Unused),
                    session: 1,
                    database: 2,
                    revision: 3,
                }),
            })
        };
        seed();
        assert!(sync.reader().unwrap().is_none());
        assert!(sync.cached.lock().unwrap().is_none());
        let mut f = tempfile::NamedTempFile::new_in(dir.path()).unwrap();
        use std::io::Write;
        f.write_all(b"fixture").unwrap();
        f.persist(&sync.path).unwrap();
        seed();
        let first = sync.reader().unwrap().unwrap();
        sync.invalidate(&first);
        assert!(sync.cached.lock().unwrap().is_none());
        seed();
        sync.invalidate(&first);
        assert!(sync.reader().unwrap().is_some());
        std::fs::write(&sync.path, b"replacement").unwrap();
        assert!(sync.reader().is_err());
        assert!(sync.cached.lock().unwrap().is_none());
    }
}
