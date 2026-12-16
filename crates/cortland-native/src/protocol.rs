//! Bounded newline framing for the headless service and audio protocols.
use std::io::{self, BufRead};

/// The parent and helper reject malformed fields before calling the SDK.
#[cfg(any(feature = "legacy-account", feature = "helper"))]
pub fn valid_login(username: &str, password: &str) -> bool {
    !username.trim().is_empty()
        && username.len() <= 319
        && !password.is_empty()
        && password.len() <= 700
        && !username.contains('\0')
        && !password.contains('\0')
}

#[cfg(any(feature = "legacy-account", feature = "helper"))]
pub fn valid_code(code: &str) -> bool {
    code.len() == 6 && code.bytes().all(|byte| byte.is_ascii_digit())
}

pub const MAX_REQUEST_BYTES: usize = 64 * 1024;

/// Returns None at EOF. A true flag means the line exceeded the limit and
/// was drained up to the next request without retaining the excess bytes.
pub fn read_request(input: &mut impl BufRead, line: &mut Vec<u8>) -> io::Result<Option<bool>> {
    read_bounded(input, line, MAX_REQUEST_BYTES)
}

/// A protocol with its own frame limit can share the same draining semantics.
pub fn read_bounded(
    input: &mut impl BufRead,
    line: &mut Vec<u8>,
    limit: usize,
) -> io::Result<Option<bool>> {
    line.clear();
    let mut oversized = false;
    loop {
        let chunk = input.fill_buf()?;
        if chunk.is_empty() {
            return Ok((oversized || !line.is_empty()).then_some(oversized));
        }

        let newline = chunk.iter().position(|byte| *byte == b'\n');
        let end = newline.unwrap_or(chunk.len());
        if !oversized {
            oversized = line.len() + end > limit;
            if !oversized {
                line.extend_from_slice(&chunk[..end]);
            }
        }
        input.consume(end + usize::from(newline.is_some()));
        if newline.is_some() {
            return Ok(Some(oversized));
        }
    }
}

#[cfg(all(test, any(feature = "legacy-account", feature = "helper")))]
mod tests {
    use super::*;

    #[test]
    fn validates_sdk_input_by_byte_length() {
        assert!(valid_login(&"a".repeat(319), &"b".repeat(700)));
        assert!(!valid_login(&"é".repeat(160), "pw"));
        assert!(!valid_login(" ", "pw"));
        assert!(!valid_login("user", "a\0b"));
        assert!(valid_code("001234"));
        assert!(!valid_code("12345x"));
        assert!(!valid_code("12345"));
    }
}
