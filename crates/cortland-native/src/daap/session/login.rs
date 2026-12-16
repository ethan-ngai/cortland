//! Interactive Store authentication. The device owns the credential prompt
//! and produces an authorized request for each step. No credentials go on
//! the public JSON-lines service or the command line.
use super::{
    Account, AccountId, Document, LIMIT, SESSION_FILE, SavedSession, StoreProtocol, apply_cookies,
    clean, common_headers, invalid, now, update_cookies,
};
use crate::daap::{LibrarySync, StoreSession, store};
use cortland_core::{CoreError, CoreResult};
use plist::Value;
use std::{io::Write, path::Path};
use ureq::http::{HeaderMap, header};
use url::Url;
use zeroize::Zeroizing;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LoginStep {
    Initial,
    Continue,
    Verification,
}

/// Trusted device runtime for one signed-in subscriber. A redirect repeats
/// the current step with fresh authorization, without prompting again.
pub trait StoreDevice: Send + Sync {
    fn protocol(&self) -> StoreProtocol;
    fn guid(&self) -> &str;
    fn storefront(&self) -> &str;
    fn account_id(&self) -> Option<&str>;
    fn authorize_get(&self, url: &Url) -> CoreResult<HeaderMap>;
    fn authorize_login(
        &self,
        url: &Url,
        step: LoginStep,
    ) -> CoreResult<(HeaderMap, Zeroizing<Vec<u8>>)>;
}

/// Authenticate using the provider's Store routing document. Both the bag
/// and login responses can be binary/XML plists or JSON.
pub struct StoreLogin<'a> {
    device: &'a dyn StoreDevice,
    endpoint: Url,
}

struct Reply {
    status: u16,
    headers: HeaderMap,
    body: Zeroizing<Vec<u8>>,
}

fn rejected() -> CoreError {
    CoreError::AuthRequired("Apple Store sign-in rejected".into())
}

impl<'a> StoreLogin<'a> {
    /// Fetch routing through the same HTTPS transport as Cloud Library.
    pub fn discover(device: &'a dyn StoreDevice, bag_url: Url) -> CoreResult<Self> {
        if !store::valid_endpoint(&bag_url) || bag_url.path() != "/bag.xml" {
            return Err(invalid());
        }
        let bytes = store::request(
            &store::agent(),
            bag_url,
            &|url| device.authorize_get(url),
            &[],
            4 << 20,
            &|_, _| Ok(()),
        )?;
        Self::from_bag(device, &bytes)
    }

    pub fn from_bag(device: &'a dyn StoreDevice, bytes: &[u8]) -> CoreResult<Self> {
        if bytes.len() > 4 << 20
            || device.guid().is_empty()
            || !clean(device.guid())
            || (device.protocol() == StoreProtocol::MacosAccounts && device.account_id().is_none())
        {
            return Err(invalid());
        }
        let bag = store::bag(bytes)?;
        let endpoint = bag
            .get("authenticateAccount")
            .and_then(Value::as_string)
            .ok_or_else(invalid)?;
        let mut endpoint = Url::parse(endpoint).map_err(|_| invalid())?;
        if !store::valid_endpoint(&endpoint) {
            return Err(invalid());
        }
        if device.protocol() == StoreProtocol::Configurator && !endpoint.path().ends_with('/') {
            endpoint
                .path_segments_mut()
                .map_err(|_| invalid())?
                .push("");
        }
        Ok(Self { device, endpoint })
    }

    pub fn sign_in(self) -> CoreResult<SavedSession> {
        let agent = store::agent();
        self.exchange(|url, headers, body| {
            let mut req = agent.post(url.as_str());
            for (key, value) in headers {
                if matches!(
                    *key,
                    header::HOST
                        | header::CONTENT_LENGTH
                        | header::TRANSFER_ENCODING
                        | header::CONNECTION
                ) {
                    return Err(invalid());
                }
                req = req.header(key, value);
            }
            let mut response = req
                .send(body)
                .map_err(|_| CoreError::Network("Apple Store sign-in failed".into()))?;
            let status = response.status().as_u16();
            let headers = response.headers().clone();
            let mut body = Zeroizing::new(Vec::new());
            if status == 200 {
                *body = response
                    .body_mut()
                    .with_config()
                    .limit(LIMIT as u64)
                    .read_to_vec()
                    .map_err(|_| invalid())?;
            }
            Ok(Reply {
                status,
                headers,
                body,
            })
        })
    }

    fn exchange(
        self,
        mut post: impl FnMut(&Url, &HeaderMap, &[u8]) -> CoreResult<Reply>,
    ) -> CoreResult<SavedSession> {
        let Self {
            device,
            mut endpoint,
        } = self;
        let protocol = device.protocol();
        let mut cookies = Vec::new();
        let mut step = LoginStep::Initial;
        let mut redirects = 0;
        loop {
            let (mut headers, body) = device.authorize_login(&endpoint, step)?;
            if body.is_empty() || body.len() > LIMIT {
                return Err(invalid());
            }
            common_headers(&mut headers, protocol, None)?;
            apply_cookies(&cookies, &endpoint, now()?, &mut headers)?;
            for value in headers.values_mut() {
                value.set_sensitive(true);
            }
            let reply = post(&endpoint, &headers, &body)?;
            drop(body);
            update_cookies(&mut cookies, &endpoint, &reply.headers, now()?)?;
            match reply.status {
                302 | 307 if redirects < 3 => {
                    let location = reply
                        .headers
                        .get(header::LOCATION)
                        .and_then(|v| v.to_str().ok())
                        .ok_or_else(invalid)?;
                    endpoint = store::redirect(&endpoint, location)?;
                    redirects += 1;
                    continue;
                }
                200 => {}
                401 | 403 => return Err(rejected()),
                other => return Err(CoreError::RequestRejected(other)),
            }
            let Value::Dictionary(mut result) = store::decode(&reply.body)? else {
                return Err(invalid());
            };
            let allowed = result.get("m-allowed").and_then(Value::as_boolean) == Some(true)
                && result
                    .get("action")
                    .and_then(Value::as_dictionary)
                    .and_then(|a| a.get("kind"))
                    .and_then(Value::as_string)
                    == Some("SetUserAndReset");
            let success = result.get("status").and_then(Value::as_signed_integer) == Some(0);
            let accepted = match protocol {
                StoreProtocol::MacosAccounts => success,
                StoreProtocol::AndroidMusic => allowed,
                StoreProtocol::Configurator => success || allowed,
            };
            if accepted {
                let ds_person_id = match result.remove("dsPersonId") {
                    Some(Value::String(id)) => AccountId::Text(id),
                    Some(Value::Integer(id)) => {
                        AccountId::Numeric(id.as_unsigned().ok_or_else(invalid)?)
                    }
                    _ => return Err(invalid()),
                };
                let Some(Value::String(password_token)) = result.remove("passwordToken") else {
                    return Err(invalid());
                };
                let account = Account {
                    ds_person_id,
                    password_token,
                };
                let storefront = reply
                    .headers
                    .get("x-set-apple-store-front")
                    .or_else(|| reply.headers.get("x-apple-store-front"))
                    .and_then(|v| v.to_str().ok())
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| device.storefront())
                    .to_owned();
                let session = SavedSession::validate(Document {
                    kind: "apple-auth-store".into(),
                    version: 1,
                    protocol,
                    account,
                    guid: device.guid().to_owned(),
                    user_agent: headers
                        .get(header::USER_AGENT)
                        .and_then(|v| v.to_str().ok())
                        .map(str::to_owned),
                    storefront,
                    cookies,
                })?;
                session.check_device(device)?;
                return Ok(session);
            }
            if protocol == StoreProtocol::MacosAccounts {
                return Err(rejected());
            }
            let failure = result
                .get("failureType")
                .and_then(Value::as_string)
                .unwrap_or_default();
            let verification = result.get("errorCode").is_some_and(|v| {
                v.as_signed_integer() == Some(-22947) || v.as_string() == Some("-22947")
            }) || (failure.is_empty()
                && result.get("customerMessage").and_then(Value::as_string)
                    == Some("MZFinance.BadLogin.Configurator_message"));
            step = match step {
                LoginStep::Verification => return Err(rejected()),
                _ if verification => LoginStep::Verification,
                LoginStep::Initial
                    if protocol == StoreProtocol::AndroidMusic && failure == "-5000" =>
                {
                    LoginStep::Continue
                }
                _ => return Err(rejected()),
            };
        }
    }
}

impl SavedSession {
    pub(super) fn check_device(&self, device: &dyn StoreDevice) -> CoreResult<()> {
        if self.document.protocol != device.protocol()
            || self.document.guid != device.guid()
            || device
                .account_id()
                .is_some_and(|id| id != self.account_id())
        {
            return Err(invalid());
        }
        Ok(())
    }

    pub fn connect_device(
        self,
        device: impl StoreDevice + 'static,
    ) -> CoreResult<LibrarySync<impl StoreSession + 'static>> {
        self.check_device(&device)?;
        self.connect(move |url| device.authorize_get(url))
    }

    /// Atomically install this session in the subscriber's existing private
    /// profile. A failed write leaves the previous session untouched.
    pub fn save_to_profile(&self, profile: &Path) -> CoreResult<()> {
        let failure = || CoreError::Settings("Could not save Apple Store session".into());
        if !profile.symlink_metadata().is_ok_and(|meta| meta.is_dir()) {
            return Err(failure());
        }
        let mut bytes = Zeroizing::new(Vec::new());
        plist::to_writer_binary(&mut *bytes, &self.document).map_err(|_| failure())?;
        if bytes.len() > LIMIT {
            return Err(invalid());
        }
        let mut file = tempfile::NamedTempFile::new_in(profile).map_err(|_| failure())?;
        file.write_all(&bytes).map_err(|_| failure())?;
        file.as_file().sync_all().map_err(|_| failure())?;
        file.persist(profile.join(SESSION_FILE))
            .map_err(|_| failure())?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    const BAG: &[u8] = br#"{"urlBag":{"authenticateAccount":"https://buy.itunes.apple.com/auth"}}"#;
    const OK:&[u8]=br#"{"m-allowed":true,"action":{"kind":"SetUserAndReset"},"dsPersonId":42,"passwordToken":"fixture"}"#;
    const CODE: &[u8] = br#"{"errorCode":-22947}"#;

    #[derive(Default)]
    struct Device {
        steps: Mutex<Vec<LoginStep>>,
        protocol: StoreProtocol,
    }
    impl StoreDevice for Device {
        fn protocol(&self) -> StoreProtocol {
            self.protocol
        }
        fn guid(&self) -> &str {
            "test-device"
        }
        fn storefront(&self) -> &str {
            "initial"
        }
        fn account_id(&self) -> Option<&str> {
            Some("42")
        }
        fn authorize_get(&self, _: &Url) -> CoreResult<HeaderMap> {
            panic!("unexpected GET")
        }
        fn authorize_login(
            &self,
            _: &Url,
            step: LoginStep,
        ) -> CoreResult<(HeaderMap, Zeroizing<Vec<u8>>)> {
            self.steps.lock().unwrap().push(step);
            Ok((HeaderMap::new(), Zeroizing::new(vec![1])))
        }
    }

    fn reply(body: &[u8]) -> Reply {
        Reply {
            status: 200,
            headers: HeaderMap::new(),
            body: Zeroizing::new(body.to_vec()),
        }
    }

    #[test]
    fn redirects_refresh_cookies_then_verify_and_persist() {
        let device = Device::default();
        let mut calls = 0;
        let session = StoreLogin::from_bag(&device, BAG)
            .unwrap()
            .exchange(|url, headers, _| {
                calls += 1;
                if calls > 1 {
                    assert_eq!(url.path(), "/next");
                    assert_eq!(headers["cookie"], "test=one");
                }
                Ok(match calls {
                    1 => {
                        let mut r = reply(&[]);
                        r.status = 307;
                        r.headers.insert(header::LOCATION, "/next".parse().unwrap());
                        r.headers.append(
                            header::SET_COOKIE,
                            "test=one; Path=/; Secure".parse().unwrap(),
                        );
                        r
                    }
                    2 => reply(br#"{"failureType":"-5000"}"#),
                    3 => reply(CODE),
                    4 => {
                        let mut r = reply(OK);
                        r.headers
                            .insert("X-Set-Apple-Store-Front", "updated".parse().unwrap());
                        r
                    }
                    _ => panic!(),
                })
            })
            .unwrap();
        assert_eq!(
            *device.steps.lock().unwrap(),
            [
                LoginStep::Initial,
                LoginStep::Initial,
                LoginStep::Continue,
                LoginStep::Verification
            ]
        );
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(SESSION_FILE);
        std::fs::write(&path, b"old").unwrap();
        session.save_to_profile(dir.path()).unwrap();
        let saved = SavedSession::from_plist(&std::fs::read(&path).unwrap()).unwrap();
        assert_eq!(saved.account_id(), "42");
        assert_eq!(saved.storefront(), "updated");
        assert_eq!(saved.document.cookies.len(), 1);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(path.metadata().unwrap().permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn stops_repeated_challenges_redirect_loops_and_wrong_accounts() {
        for (body,expected) in [
            (CODE,2),
            (br#"{"failureType":"-5000"}"#,2),
            (br#"{"m-allowed":true,"action":{"kind":"SetUserAndReset"},"dsPersonId":43,"passwordToken":"wrong"}"#,1),
            (br#"{"status":0,"dsPersonId":42,"passwordToken":"fixture"}"#,1),
        ] {
            let device=Device::default();
            assert!(StoreLogin::from_bag(&device,BAG).unwrap().exchange(|_,_,_|Ok(reply(body))).is_err());
            assert_eq!(device.steps.lock().unwrap().len(),expected);
        }
        for (target, count) in [("/loop", 4), ("https://example.org/login", 1)] {
            let device = Device::default();
            assert!(
                StoreLogin::from_bag(&device, BAG)
                    .unwrap()
                    .exchange(|_, _, _| {
                        let mut response = reply(&[]);
                        response.status = 302;
                        response
                            .headers
                            .insert(header::LOCATION, target.parse().unwrap());
                        Ok(response)
                    })
                    .is_err()
            );
            assert_eq!(device.steps.lock().unwrap().len(), count);
        }
    }

    #[test]
    fn accepts_mac_and_configurator_status_only_for_matching_account() {
        for protocol in [StoreProtocol::MacosAccounts, StoreProtocol::Configurator] {
            let device = Device {
                protocol,
                ..Default::default()
            };
            let session = StoreLogin::from_bag(&device, BAG)
                .unwrap()
                .exchange(|url, _, _| {
                    assert_eq!(
                        url.path().ends_with('/'),
                        protocol == StoreProtocol::Configurator
                    );
                    Ok(reply(
                        br#"{"status":0,"dsPersonId":"42","passwordToken":"fixture"}"#,
                    ))
                })
                .unwrap();
            assert_eq!(session.account_id(), "42");
        }
    }

    #[test]
    fn rejects_untrusted_bags_before_device_call() {
        let device = Device::default();
        assert!(
            StoreLogin::from_bag(
                &device,
                br#"{"authenticateAccount":"https://buy.itunes.apple.com.example.org/auth"}"#
            )
            .is_err()
        );
        assert!(
            StoreLogin::discover(
                &device,
                Url::parse("http://init.itunes.apple.com/bag.xml").unwrap()
            )
            .is_err()
        );
        assert!(device.steps.lock().unwrap().is_empty());
    }
}
