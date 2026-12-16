use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD as BASE64};
use p256::{
    ecdsa::{Signature, SigningKey, signature::Signer},
    pkcs8::DecodePrivateKey,
};
use serde_json::json;
use std::{
    fs::{self, File},
    io::Write,
    time::{SystemTime, UNIX_EPOCH},
};
use url::Url;
use zeroize::Zeroizing;

const USAGE: &str = "Expected TEAM_ID KEY_ID HTTPS_ORIGIN PRIVATE_KEY_PATH NEW_OUTPUT_PATH";

pub fn run() -> Result<(), &'static str> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [team, kid, origin, key_file, output] = args.as_slice() else {
        return Err(USAGE);
    };
    let pem = Zeroizing::new(fs::read_to_string(key_file).map_err(|_| "Cannot read signing key")?);
    let key = SigningKey::from_pkcs8_pem(&pem).map_err(|_| "Expected a P-256 PKCS#8 key")?;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|_| "Invalid system clock")?
        .as_secs();
    let token = issue(
        &key,
        team.to_str().ok_or(USAGE)?,
        kid.to_str().ok_or(USAGE)?,
        origin.to_str().ok_or(USAGE)?,
        now,
    )?;
    File::create_new(output)
        .and_then(|mut file| file.write_all(token.as_bytes()))
        .map_err(|_| "Cannot write token to a new file")
}

fn issue(
    key: &SigningKey,
    team: &str,
    kid: &str,
    origin: &str,
    now: u64,
) -> Result<String, &'static str> {
    for id in [team, kid] {
        if id.len() != 10
            || !id
                .bytes()
                .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit())
        {
            return Err("Expected a ten-character Apple identifier");
        }
    }
    if !Url::parse(origin)
        .is_ok_and(|url| url.scheme() == "https" && url.origin().ascii_serialization() == origin)
    {
        return Err("Expected a single canonical HTTPS origin without a trailing slash");
    }
    let header = json!({"alg":"ES256","kid":kid});
    let claims = json!({"iss":team,"iat":now,"exp":now + 900,"origin":[origin]});
    let message = format!(
        "{}.{}",
        BASE64.encode(header.to_string()),
        BASE64.encode(claims.to_string())
    );
    let signature: Signature = key.sign(message.as_bytes());
    Ok(format!("{message}.{}", BASE64.encode(signature.to_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;
    use p256::ecdsa::signature::Verifier;

    #[test]
    fn signs_only_for_the_requested_origin_and_fifteen_minutes() {
        let key = SigningKey::from_slice(&[1; 32]).unwrap();
        let sign = |origin| issue(&key, "TEAM123456", "KEY1234567", origin, 100);
        for invalid in [
            "http://example.org",
            "https://example.org/path",
            "https://user@example.org",
            "https://example.org?x",
            "*",
        ] {
            assert!(sign(invalid).is_err());
        }
        let token = sign("https://example.org").unwrap();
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
