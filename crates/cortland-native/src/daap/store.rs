//! Apple Store HTTP transport. The subscriber's Store implementation only
//! needs to authorize a GET for the exact URL supplied to it.
use super::{StoreSession, invalid};
use cortland_core::{CoreError, CoreResult};
use plist::Value;
use std::{io::Cursor, time::Duration};
use ureq::http::{HeaderMap, header};
use url::Url;

const BAG: &str = "https://init.itunes.apple.com/bag.xml?ix=5";
const BAG_LIMIT: usize = 4 << 20;

pub(super) fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .https_only(true)
        .max_redirects(0)
        .http_status_as_error(false)
        .timeout_global(Some(Duration::from_secs(15)))
        .build()
        .into()
}

type ResponseHandler = dyn Fn(&Url, &HeaderMap) -> CoreResult<()> + Send + Sync;

pub struct Store<F> {
    observe: Box<ResponseHandler>,
    base: Url,
    agent: ureq::Agent,
    authorize: F,
}

// Some Store endpoints wrap the XML plist or return a JSON dictionary.
pub(super) fn decode(bytes: &[u8]) -> CoreResult<Value> {
    let bytes = bytes.trim_ascii_start();
    match bytes.first() {
        Some(b'{') => serde_json::from_slice(bytes).map_err(|_| invalid()),
        Some(b'<') => {
            let xml = std::str::from_utf8(bytes).map_err(|_| invalid())?;
            let start = xml.find("<plist").ok_or_else(invalid)?;
            let end = xml[start..].find("</plist>").ok_or_else(invalid)? + start + "</plist>".len();
            Value::from_reader_xml(&bytes[start..end]).map_err(|_| invalid())
        }
        _ => Value::from_reader(Cursor::new(bytes)).map_err(|_| invalid()),
    }
}

pub(super) fn bag(bytes: &[u8]) -> CoreResult<plist::Dictionary> {
    let Value::Dictionary(mut root) = decode(bytes)? else {
        return Err(invalid());
    };
    match root.remove("bag").or_else(|| root.remove("urlBag")) {
        Some(Value::Data(bytes)) => match decode(&bytes)? {
            Value::Dictionary(bag) => Ok(bag),
            _ => Err(invalid()),
        },
        Some(Value::Dictionary(bag)) => Ok(bag),
        None => Ok(root),
        _ => Err(invalid()),
    }
}

pub(super) fn valid_endpoint(url: &Url) -> bool {
    crate::cloud::is_apple_media_url(url)
        && url
            .domain()
            .is_some_and(|host| host.ends_with(".itunes.apple.com"))
        && url.fragment().is_none()
        && url.as_str().len() <= 8192
}

fn routing(bytes: &[u8]) -> CoreResult<Url> {
    let bag = bag(bytes)?;
    let raw = bag
        .get("library-daap/base-url")
        .or_else(|| bag.get("library-daap")?.as_dictionary()?.get("base-url"))
        .and_then(Value::as_string)
        .ok_or(CoreError::Unavailable(
            "Cloud Library routing for this Store session",
        ))?;
    let mut url = Url::parse(raw).map_err(|_| invalid())?;
    if !valid_endpoint(&url) || url.query().is_some() {
        return Err(invalid());
    }
    if !url.path().ends_with('/') {
        url.path_segments_mut().map_err(|_| invalid())?.push("");
    }
    Ok(url)
}

impl<F> Store<F>
where
    F: Fn(&Url) -> CoreResult<HeaderMap> + Send + Sync,
{
    /// Use a per-request Store authorizer for the same account as the
    /// library. Neither Music User Tokens nor the headers are persisted.
    pub fn discover(authorize: F) -> CoreResult<Self> {
        Self::discover_with(authorize, |_, _| Ok(()))
    }

    pub(super) fn discover_with(
        authorize: F,
        observe: impl Fn(&Url, &HeaderMap) -> CoreResult<()> + Send + Sync + 'static,
    ) -> CoreResult<Self> {
        let agent = agent();
        let url = Url::parse(BAG).map_err(|_| invalid())?;
        let bytes = request(&agent, url, &authorize, &[], BAG_LIMIT, &observe)?;
        Ok(Self {
            agent,
            observe: Box::new(observe),
            base: routing(&bytes)?,
            authorize,
        })
    }

    fn endpoint(&self, path: &str) -> CoreResult<Url> {
        let url = self.base.join(path).map_err(|_| invalid())?;
        if path.starts_with('/')
            || path.contains(['\\', '#', ':', '%'])
            || path.split('/').any(|p| matches!(p, "." | ".."))
            || url.origin() != self.base.origin()
            || !url.path().starts_with(self.base.path())
        {
            return Err(invalid());
        }
        Ok(url)
    }
}

impl<F> StoreSession for Store<F>
where
    F: Fn(&Url) -> CoreResult<HeaderMap> + Send + Sync,
{
    fn get(&self, path: &str, headers: &[(&str, &str)], limit: usize) -> CoreResult<Vec<u8>> {
        let url = self.endpoint(path)?;
        request(
            &self.agent,
            url,
            &self.authorize,
            headers,
            limit.min(super::LIMIT),
            &*self.observe,
        )
    }
}

pub(super) fn redirect(from: &Url, location: &str) -> CoreResult<Url> {
    if location.len() > 8192
        || location.contains(['\\', '#', '\r', '\n', '\t'])
        || location.starts_with("//")
        || !(location.starts_with('/') || location.starts_with("https://"))
    {
        return Err(invalid());
    }
    let next = from.join(location).map_err(|_| invalid())?;
    // A redirect cannot extend the original authorization to a new server.
    if next.origin() != from.origin() || !next.username().is_empty() || next.password().is_some() {
        return Err(invalid());
    }
    Ok(next)
}

pub(super) fn request(
    agent: &ureq::Agent,
    mut url: Url,
    authorize: &impl Fn(&Url) -> CoreResult<HeaderMap>,
    headers: &[(&str, &str)],
    limit: usize,
    observe: &ResponseHandler,
) -> CoreResult<Vec<u8>> {
    let mut redirects = 0;
    loop {
        let auth = authorize(&url)?;
        let mut req = agent.get(url.as_str());
        for (name, value) in &auth {
            if matches!(
                *name,
                header::HOST
                    | header::CONTENT_LENGTH
                    | header::TRANSFER_ENCODING
                    | header::ACCEPT_ENCODING
            ) || headers.iter().any(|(k, _)| name == *k)
            {
                continue;
            }
            req = req.header(name, value);
        }
        for &(name, value) in headers {
            if !super::HEADERS.contains(&(name, value)) {
                return Err(invalid());
            }
            req = req.header(name, value);
        }
        let mut response = req
            .call()
            .map_err(|_| CoreError::Network("Apple Store request failed".into()))?;
        if matches!(response.status().as_u16(), 301 | 302 | 303 | 307 | 308) && redirects < 3 {
            let location = response
                .headers()
                .get(header::LOCATION)
                .and_then(|v| v.to_str().ok())
                .ok_or_else(invalid)?;
            let next = redirect(&url, location)?;
            observe(&url, response.headers())?;
            url = next;
            redirects += 1;
            continue;
        }
        if !response.status().is_success() {
            return Err(CoreError::RequestRejected(response.status().as_u16()));
        }
        observe(&url, response.headers())?;
        return response
            .body_mut()
            .with_config()
            .limit(limit as u64)
            .read_to_vec()
            .map_err(|_| invalid());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn bag(url: &str) -> Vec<u8> {
        let mut inner = plist::Dictionary::new();
        inner.insert("library-daap/base-url".into(), url.into());
        let mut raw = vec![];
        Value::Dictionary(inner).to_writer_binary(&mut raw).unwrap();
        let mut outer = plist::Dictionary::new();
        outer.insert("bag".into(), Value::Data(raw));
        let mut encoded = vec![];
        Value::Dictionary(outer)
            .to_writer_xml(&mut encoded)
            .unwrap();
        encoded
    }
    #[test]
    fn redirects_cannot_expand_authorization() {
        let from = Url::parse(BAG).unwrap();
        assert_eq!(redirect(&from, "/v2/bag").unwrap().path(), "/v2/bag");
        for location in [
            "//other.test",
            "https://other.itunes.apple.com/route",
            "https://user@init.itunes.apple.com/bag",
            "http://init.itunes.apple.com/bag",
            "/path#fragment",
            "",
        ] {
            assert!(redirect(&from, location).is_err());
        }
    }

    #[test]
    fn reads_json_and_wrapped_store_bags() {
        let json =
            br#"{"urlBag":{"library-daap":{"base-url":"https://library.itunes.apple.com/daap"}}}"#;
        let wrapped = [
            b"<response>".as_slice(),
            &bag("https://library.itunes.apple.com/daap"),
            b"</response>",
        ]
        .concat();
        assert_eq!(routing(json).unwrap(), routing(&wrapped).unwrap());
        assert!(routing(b"<plist><dict>").is_err());
    }

    #[test]
    fn pins_store_requests_to_the_authenticated_bag() {
        let base = routing(&bag("https://library.itunes.apple.com/daap")).unwrap();
        let store = Store {
            base,
            observe: Box::new(|_, _| Ok(())),
            agent: ureq::Agent::new_with_defaults(),
            authorize: |_: &Url| -> CoreResult<HeaderMap> { panic!("must not sign") },
        };
        assert_eq!(store.endpoint("login").unwrap().path(), "/daap/login");
        for path in [
            "//other.test",
            "https://other.test",
            "../login",
            "%2e%2e/login",
            "/login",
            "login#fragment",
        ] {
            assert!(store.get(path, &[], 1024).is_err());
        }
        for bad in [
            "http://library.itunes.apple.com",
            "https://fake.itunes.apple.com.test",
            "https://user@library.itunes.apple.com",
            "https://library.itunes.apple.com:8080",
        ] {
            assert!(routing(&bag(bad)).is_err());
        }
    }
}
