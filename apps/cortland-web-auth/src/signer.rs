use crate::{parse_port, validate_origin};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use hyper::{StatusCode, body::Bytes};
use p256::{
    ecdsa::{Signature, SigningKey, signature::Signer},
    pkcs8::DecodePrivateKey,
};
use serde_json::json;
use std::sync::Mutex;
use std::{
    fs::{self, File},
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};
use zeroize::Zeroizing;

const USAGE: &str = "Expected local DIST_DIRECTORY, serve-web HTTPS_ORIGIN PORT, TEAM_ID KEY_ID HTTPS_ORIGIN PRIVATE_KEY_PATH NEW_OUTPUT_PATH or serve TEAM_ID KEY_ID HTTPS_ORIGIN PRIVATE_KEY_PATH PORT";

pub fn run(args: &[std::ffi::OsString]) -> Result<(), &'static str> {
    let (serve, args) = match args {
        [command, rest @ ..] if command == "serve" => (true, rest),
        args => (false, args),
    };
    let [team, kid, origin, key_file, target] = args else {
        return Err(USAGE);
    };
    let pem = Zeroizing::new(fs::read_to_string(key_file).map_err(|_| "Cannot read signing key")?);
    let key = SigningKey::from_pkcs8_pem(&pem).map_err(|_| "Expected a P-256 PKCS#8 key")?;
    drop(pem);
    let issuer = Issuer::new(
        key,
        team.to_str().ok_or(USAGE)?,
        kid.to_str().ok_or(USAGE)?,
        origin.to_str().ok_or(USAGE)?,
    )?;
    if serve {
        let port = parse_port(target)?;
        return crate::service::serve(issuer, port);
    }
    let token = issuer.issue(now()?);
    File::create_new(target)
        .and_then(|mut file| file.write_all(token.as_bytes()))
        .map_err(|_| "Cannot write token to a new file")
}

pub(super) fn now() -> Result<u64, &'static str> {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .map_err(|_| "Invalid system clock")
}

/// Only deployment configuration supplies signing inputs. Requests cannot
/// override the origin, team, signing algorithm or lifetime.
pub(super) struct Issuer {
    key: SigningKey,
    header: String,
    team: String,
    origin: String,
    recent: Mutex<Option<(u64, Bytes)>>,
}

impl Issuer {
    pub(super) fn new(
        key: SigningKey,
        team: &str,
        kid: &str,
        origin: &str,
    ) -> Result<Self, &'static str> {
        for id in [team, kid] {
            if id.len() != 10
                || !id
                    .bytes()
                    .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
            {
                return Err("Expected a ten-character Apple identifier");
            }
        }
        validate_origin(origin)?;
        Ok(Self {
            key,
            header: BASE64.encode(json!({"alg":"ES256","kid":kid}).to_string()),
            team: team.to_owned(),
            origin: origin.to_owned(),
            recent: Mutex::default(),
        })
    }

    pub(super) fn origin(&self) -> &str {
        &self.origin
    }

    // Share one signature across a burst. Invalidate on a clock rollback.
    pub(super) fn token(&self, now: u64) -> Result<Bytes, StatusCode> {
        let mut recent = self
            .recent
            .lock()
            .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
        if let Some((issued, token)) = &*recent
            && now.checked_sub(*issued).is_some_and(|age| age < 60)
        {
            return Ok(token.clone());
        }
        let token = Bytes::from(self.issue(now));
        *recent = Some((now, token.clone()));
        Ok(token)
    }

    pub(super) fn issue(&self, now: u64) -> String {
        let claims = json!({"iss":self.team,"iat":now,"exp":now + 900,"origin":[self.origin]});
        let message = format!("{}.{}", self.header, BASE64.encode(claims.to_string()));
        let signature: Signature = self.key.sign(message.as_bytes());
        format!("{message}.{}", BASE64.encode(signature.to_bytes()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;

    #[test]
    fn rotates_tokens_and_discards_future_issues() {
        let endpoint = Issuer::new(
            SigningKey::from_slice(&[1; 32]).unwrap(),
            "TEAM123456",
            "KEY1234567",
            "https://music.example:8443",
        )
        .unwrap();
        let first = endpoint.token(100).unwrap();
        assert_eq!(first, endpoint.token(159).unwrap());
        let rotated = endpoint.token(160).unwrap();
        assert_ne!(first, rotated);
        assert_ne!(rotated, endpoint.token(159).unwrap());
    }

    #[test]
    fn signs_only_for_the_requested_origin_and_fifteen_minutes() {
        let key = SigningKey::from_slice(&[1; 32]).unwrap();
        let sign = |origin| Issuer::new(key.clone(), "TEAM123456", "KEY1234567", origin);
        for invalid in [
            "http://example.org",
            "https://example.org/path",
            "https://user@example.org",
            "https://example.org?x",
            "*",
        ] {
            assert!(sign(invalid).is_err());
        }
        let token = sign("https://example.org").unwrap().issue(100);
        let (message, encoded) = token.rsplit_once('.').unwrap();
        let signature = Signature::from_slice(&BASE64.decode(encoded).unwrap()).unwrap();
        key.verifying_key()
            .verify(message.as_bytes(), &signature)
            .unwrap();
        let (header, claims) = message.split_once('.').unwrap();
        let parse = |text: &str| {
            serde_json::from_slice::<serde_json::Value>(&BASE64.decode(text).unwrap()).unwrap()
        };
        assert_eq!(parse(header), json!({"alg":"ES256","kid":"KEY1234567"}));
        assert_eq!(
            parse(claims),
            json!({"iss":"TEAM123456","iat":100,"exp":1000,"origin":["https://example.org"]})
        );
    }
}
