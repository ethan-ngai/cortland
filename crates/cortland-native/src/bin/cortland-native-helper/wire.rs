use super::{
    Failure, Result,
    console::{emit, emit_with},
    sdk::Sdk,
};
use base64::{Engine as _, engine::general_purpose::STANDARD};
use cortland_native::protocol::{read_bounded, valid_code, valid_login};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    io::{self, BufRead},
    sync::{
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread,
    time::Duration,
};
use zeroize::{Zeroize, Zeroizing};

const INPUT: usize = 4096;
const VERIFICATION_TIMEOUT: Duration = Duration::from_secs(180);
const SAMPLE: usize = 4 * 1024 * 1024;
static INTERACTIVE: AtomicBool = AtomicBool::new(false);
static CHALLENGE: AtomicU32 = AtomicU32::new(0);

#[derive(Deserialize)]
pub struct Credentials {
    pub username: String,
    pub password: String,
}
impl Drop for Credentials {
    fn drop(&mut self) {
        self.username.zeroize();
        self.password.zeroize();
    }
}

pub fn credentials(mut input: impl BufRead) -> Result<Credentials> {
    let failure = Failure::new("authorization", "credentials_required");
    let mut line = Zeroizing::new(Vec::with_capacity(INPUT));
    if read_bounded(&mut input, &mut line, INPUT).ok() != Some(Some(false)) {
        return Err(failure);
    }
    let c: Credentials = serde_json::from_slice(&line).map_err(|_| failure)?;
    if !valid_login(&c.username, &c.password) {
        return Err(failure);
    }
    Ok(c)
}

pub fn interactive(enabled: bool) {
    INTERACTIVE.store(enabled, Ordering::Release);
}

#[derive(Deserialize)]
struct Verification<'a> {
    method: &'a str,
    challenge: u32,
    code: &'a str,
}

fn read_code(mut input: impl BufRead, challenge: u32, output: &mut [u8]) -> bool {
    let mut line = Zeroizing::new(Vec::with_capacity(INPUT));
    while let Ok(Some(false)) = read_bounded(&mut input, &mut line, INPUT) {
        if let Ok(v) = serde_json::from_slice::<Verification>(&line)
            && v.method == "verify-code"
            && v.challenge == challenge
            && valid_code(v.code)
        {
            output[..6].copy_from_slice(v.code.as_bytes());
            return true;
        }
        line.zeroize();
    }
    false
}

pub fn challenge(output: &mut [u8]) {
    if !INTERACTIVE.load(Ordering::Acquire) || output.len() < 7 {
        return;
    }
    let challenge = CHALLENGE.fetch_add(1, Ordering::Relaxed) + 1;
    if challenge > 3
        || !emit(
            json!({"event":"twoFactorRequired","challenge":challenge,"timeoutSeconds":VERIFICATION_TIMEOUT.as_secs()}),
        )
    {
        return;
    }
    // Never leave the native callback waiting forever if the parent stops
    // responding. After timeout there must be no second reader on stdin.
    let (tx, rx) = mpsc::sync_channel(1);
    let _ = thread::Builder::new()
        .name("store-verification".into())
        .spawn(move || {
            let mut code = Zeroizing::new([0; 6]);
            if read_code(io::stdin().lock(), challenge, code.as_mut_slice()) {
                let _ = tx.send(code);
            }
        });
    match rx.recv_timeout(VERIFICATION_TIMEOUT) {
        Ok(code) => {
            output[..6].copy_from_slice(code.as_slice());
            emit(json!({"event":"twoFactorSubmitted","challenge":challenge}));
        }
        Err(_) => interactive(false),
    }
}

#[derive(Deserialize)]
#[serde(tag = "method", rename_all = "camelCase")]
enum Operation<'a> {
    OpenKey {
        #[serde(rename = "trackID")]
        id: &'a str,
        uri: &'a str,
    },
    Decrypt {
        data: &'a str,
    },
    Close,
}
#[derive(Deserialize)]
struct Request<'a> {
    id: u64,
    #[serde(borrow, flatten)]
    op: Operation<'a>,
}

#[derive(Serialize)]
struct Decrypted<'a> {
    data: &'a str,
    id: u64,
    ok: bool,
}

fn decrypt(
    sdk: &mut Sdk,
    data: &str,
    sample: &mut Vec<u8>,
    encoded: &mut String,
) -> std::result::Result<(), i32> {
    sample.clear();
    STANDARD.decode_vec(data, sample).map_err(|_| -1)?;
    if sample.is_empty() || sample.len() > SAMPLE || !sample.len().is_multiple_of(16) {
        return Err(-1);
    }
    sdk.process(sample)?;
    encoded.clear();
    STANDARD.encode_string(sample, encoded);
    Ok(())
}

pub fn serve(sdk: &mut Sdk) -> Result<()> {
    let mut input = io::stdin().lock();
    let mut line = Vec::new();
    // Consecutive samples have similar sizes, so reuse each stage's buffer.
    let (mut sample, mut encoded, mut reply) = (Vec::new(), String::new(), Vec::new());
    let bad = Failure::new("serve", "invalid_request");
    loop {
        match read_bounded(&mut input, &mut line, 6 * 1024 * 1024 + 1024).map_err(|_| bad)? {
            None => return Ok(()),
            Some(true) => return Err(bad),
            Some(false) => {}
        }
        let Request { id, op } = serde_json::from_slice(&line).map_err(|_| bad)?;
        let result = match op {
            Operation::Close => {
                emit(json!({"id":id,"ok":true}));
                return Ok(());
            }
            Operation::OpenKey { id: track, uri } => sdk
                .open(track, uri)
                .map(|()| emit(json!({"id":id,"ok":true}))),
            Operation::Decrypt { data } => {
                decrypt(sdk, data, &mut sample, &mut encoded).map(|()| {
                    let data = &encoded;
                    emit_with(&mut reply, Decrypted { data, id, ok: true })
                })
            }
        };
        if !result.unwrap_or_else(|code| {
            emit(json!({"id":id,"ok":false,"code":code,"reason":"native_operation_failed"}))
        }) {
            return Err(bad);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ignores_wrong_challenge_and_preserves_leading_zeros() {
        let input = br#"{"method":"verify-code","challenge":1,"code":"999999"}
{"method":"verify-code","challenge":2,"code":"12345x"}
{"method":"verify-code","challenge":2,"code":"001234"}
"#;
        let mut out = [0; 7];
        assert!(read_code(input.as_slice(), 2, &mut out));
        assert_eq!(out, b"001234\0".as_slice());
    }

    #[test]
    fn malformed_credentials_never_reach_the_sdk() {
        for input in [
            br#"{"username":"name","password":"\u0000"}"#.as_slice(),
            br#"{"username":"","password":"value"}"#,
            &vec![b'x'; INPUT + 1],
        ] {
            assert!(credentials(input).is_err());
        }
    }

    #[test]
    fn request_fields_match_the_player() {
        let raw =
            br#"{"method":"openKey","trackID":"123","uri":"skd://itunes.apple.com/test","id":45}"#;
        let request: Request = serde_json::from_slice(raw).unwrap();
        assert_eq!(request.id, 45);
        assert!(matches!(request.op, Operation::OpenKey { id: "123", .. }));
    }
}
