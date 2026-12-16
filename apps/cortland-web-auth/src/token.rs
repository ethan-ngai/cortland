//! Only explicitly browser-visible developer tokens belong in this endpoint.
//! Never fall back to native profile credentials, including after rotation.
use cortland_apple::WebDeveloperToken;
use std::{
    ffi::OsString,
    fs::File,
    io::Read,
    path::{Path, PathBuf},
};

pub(super) enum Override {
    Inline(String),
    File(PathBuf),
}

pub(super) fn configured() -> Result<Option<Override>, &'static str> {
    select(
        std::env::var_os("CORTLAND_WEB_DEVELOPER_TOKEN"),
        std::env::var_os("CORTLAND_WEB_DEVELOPER_TOKEN_FILE"),
    )
}

fn select(
    value: Option<OsString>,
    path: Option<OsString>,
) -> Result<Option<Override>, &'static str> {
    match (value, path) {
        (Some(_), Some(_)) => {
            Err("Choose either CORTLAND_WEB_DEVELOPER_TOKEN or CORTLAND_WEB_DEVELOPER_TOKEN_FILE")
        }
        (Some(value), None) => Ok(Some(Override::Inline(
            value
                .into_string()
                .map_err(|_| "Invalid web developer token")?,
        ))),
        (None, Some(path)) => Ok(Some(Override::File(path.into()))),
        (None, None) => Ok(None),
    }
}

pub(super) enum Source {
    Cached(WebDeveloperToken),
    File { origin: String, path: PathBuf },
}

const INVALID: &str = "Invalid or expired web developer token for this origin";

impl Source {
    pub fn new(origin: &str, supplied: Option<Override>) -> Result<Self, &'static str> {
        match supplied {
            Some(Override::Inline(value)) => WebDeveloperToken::for_origin(value, origin)
                .map(Self::Cached)
                .map_err(|_| INVALID),
            Some(Override::File(path)) => {
                // Fail before launching a browser. Reopen by name on each request
                // so an atomic replacement works without changing the origin.
                read_file(&path, origin)?;
                Ok(Self::File {
                    origin: origin.to_owned(),
                    path,
                })
            }
            None => Ok(Self::Cached(WebDeveloperToken::default())),
        }
    }

    pub fn get(&self, rejected: Option<&str>) -> Result<String, &'static str> {
        match (self, rejected) {
            // A browser may still be authorized when the native comparison
            // fails. Keep a fresh cached token usable during an outage.
            (Self::Cached(token), Some(value)) => token.recheck(value).or_else(|_| token.get()),
            (Self::Cached(token), None) => token.get(),
            (Self::File { origin, path }, _) => read_file(path, origin)?.get(),
        }
        .map_err(|_| INVALID)
    }
}

fn read_file(path: &Path, origin: &str) -> Result<WebDeveloperToken, &'static str> {
    const UNREADABLE: &str = "Expected a readable web developer token file";
    // Allow a single trailing LF or CRLF. Bound the read even if the file
    // grows or is replaced after the initial regular-file check.
    const LIMIT: u64 = WebDeveloperToken::MAX_BYTES as u64 + 2;
    if !path
        .symlink_metadata()
        .is_ok_and(|m| m.is_file() && m.len() <= LIMIT)
    {
        return Err(UNREADABLE);
    }
    let mut value = String::new();
    File::open(path)
        .and_then(|file| file.take(LIMIT + 1).read_to_string(&mut value))
        .map_err(|_| UNREADABLE)?;
    if value.ends_with('\n') {
        value.pop();
        if value.ends_with('\r') {
            value.pop();
        }
    }
    WebDeveloperToken::for_origin(value, origin).map_err(|_| INVALID)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overrides_are_explicit_and_mutually_exclusive() {
        assert!(select(None, None).unwrap().is_none());
        assert!(select(Some("one".into()), Some("two".into())).is_err());
        for supplied in [select(Some("".into()), None), select(None, Some("".into()))] {
            assert!(Source::new("https://example.org", supplied.unwrap()).is_err());
        }
    }
}
