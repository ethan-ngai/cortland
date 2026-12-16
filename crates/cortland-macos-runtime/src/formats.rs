//! Classify arguments before touching the variadic register save areas.
//! Each value consumes one Darwin stack slot. Linux AArch64 has separate
//! general and floating-point register banks before arguments spill.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(super) enum Slot {
    Word,
    Float,
}

pub(super) const MAX: usize = 128;
pub(super) struct Layout {
    slots: [Slot; MAX],
    count: usize,
}
impl Layout {
    fn push(&mut self, kind: Slot) -> Option<()> {
        *self.slots.get_mut(self.count)? = kind;
        self.count += 1;
        Some(())
    }
    pub(super) fn slots(&self) -> &[Slot] {
        &self.slots[..self.count]
    }

    pub(super) fn parse(mut input: &[u8], scan: bool) -> Option<Self> {
        let mut layout = Self {
            slots: [Slot::Word; MAX],
            count: 0,
        };
        while let Some(i) = input.iter().position(|&b| b == b'%') {
            input = &input[i + 1..];
            if consume(&mut input, b'%') {
                continue;
            }
            if scan {
                let suppress = consume(&mut input, b'*');
                digits(&mut input);
                length(&mut input, true)?;
                let conversion = next(&mut input)?;
                if conversion == b'[' {
                    consume(&mut input, b'^');
                    consume(&mut input, b']');
                    let end = input.iter().position(|&b| b == b']')?;
                    input = &input[end + 1..];
                } else if !b"diouxXaAeEfFgGcspn".contains(&conversion) {
                    return None;
                }
                if !suppress {
                    layout.push(Slot::Word)?;
                }
            } else {
                while input.first().is_some_and(|b| b"-+ #0'".contains(b)) {
                    input = &input[1..];
                }
                layout.width(&mut input)?;
                if consume(&mut input, b'.') {
                    layout.width(&mut input)?;
                }
                length(&mut input, false)?;
                match next(&mut input)? {
                    b'a' | b'A' | b'e' | b'E' | b'f' | b'F' | b'g' | b'G' => {
                        layout.push(Slot::Float)?
                    }
                    b'm' => {}
                    c if b"diouxXcspn".contains(&c) => layout.push(Slot::Word)?,
                    _ => return None,
                }
            }
        }
        Some(layout)
    }

    fn width(&mut self, input: &mut &[u8]) -> Option<()> {
        if consume(input, b'*') {
            self.push(Slot::Word)?;
        } else {
            digits(input);
        }
        Some(())
    }
}
fn digits(input: &mut &[u8]) {
    while input.first().is_some_and(u8::is_ascii_digit) {
        *input = &input[1..];
    }
}
fn next(input: &mut &[u8]) -> Option<u8> {
    let (&first, rest) = input.split_first()?;
    *input = rest;
    Some(first)
}
fn consume(input: &mut &[u8], ch: u8) -> bool {
    if input.first() == Some(&ch) {
        *input = &input[1..];
        true
    } else {
        false
    }
}
fn length(input: &mut &[u8], scan: bool) -> Option<()> {
    if scan {
        consume(input, b'm');
    }
    if let Some(&ch) = input.first() {
        match ch {
            b'h' | b'l' => {
                next(input)?;
                consume(input, ch);
            }
            b'j' | b'z' | b't' | b'q' => {
                next(input)?;
            }
            b'L' if scan => {
                next(input)?;
            }
            _ => {}
        }
    }
    Some(())
}

#[cfg(test)]
mod tests {
    use super::{Layout, Slot::*};
    #[test]
    fn width_precision_and_promoted_floats() {
        assert_eq!(
            Layout::parse(b"%% %*.*f %hhd %zu %p %s %g", false)
                .unwrap()
                .slots(),
            [Word, Word, Float, Word, Word, Word, Word, Float]
        );
        assert!(
            Layout::parse(b"no arguments", false)
                .unwrap()
                .slots()
                .is_empty()
        );
    }
    #[test]
    fn scanning_counts_destinations_only() {
        assert_eq!(
            Layout::parse(b"%d %*4s %[^]%] %lf %% %n", true)
                .unwrap()
                .slots(),
            [Word; 4]
        );
    }
    #[test]
    fn refuses_unknown_or_oversized_frames() {
        for s in ["%", "%1$d", "%*3$d", "%Lf", "%q", "%y"] {
            assert!(Layout::parse(s.as_bytes(), false).is_none());
        }
        assert!(Layout::parse(b"%[abc", true).is_none());
        assert!(Layout::parse(&b"%d".repeat(128), false).is_some());
        assert!(Layout::parse(&b"%d".repeat(129), false).is_none());
    }
}
