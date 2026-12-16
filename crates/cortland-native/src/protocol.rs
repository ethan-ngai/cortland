//! Bounded newline framing for the headless service and audio protocols.
use std::io::{self, BufRead};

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
