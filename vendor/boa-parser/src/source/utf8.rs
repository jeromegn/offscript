use super::ReadChar;
use std::io::{self, Read};

/// Input for UTF-8 encoded sources.
///
/// FerroScript: reads the input a block at a time instead of through
/// `Read::bytes`, which made a `read` call for every byte of a script.
#[derive(Debug)]
pub struct UTF8Input<R> {
    input: R,
    buffer: Box<[u8]>,
    position: usize,
    filled: usize,
}

impl<R: Read> UTF8Input<R> {
    /// Creates a new `UTF8Input` from a UTF-8 encoded source.
    pub(crate) fn new(iter: R) -> Self {
        Self {
            input: iter,
            buffer: vec![0; 8192].into_boxed_slice(),
            position: 0,
            filled: 0,
        }
    }
}

impl<R: Read> UTF8Input<R> {
    /// Retrieves the next byte
    #[inline]
    fn next_byte(&mut self) -> io::Result<Option<u8>> {
        if self.position == self.filled && !self.fill()? {
            return Ok(None);
        }
        let byte = self.buffer[self.position];
        self.position += 1;
        Ok(Some(byte))
    }

    /// Reads the next block; `false` at the end of the input. Like
    /// `Read::bytes`, an interrupted read is retried.
    #[cold]
    fn fill(&mut self) -> io::Result<bool> {
        loop {
            match self.input.read(&mut self.buffer) {
                Ok(filled) => {
                    self.position = 0;
                    self.filled = filled;
                    return Ok(filled != 0);
                }
                Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                Err(error) => return Err(error),
            }
        }
    }
}

impl<R: Read> ReadChar for UTF8Input<R> {
    fn take_ascii_run(&mut self, stop: u8, out: &mut Vec<u16>) -> io::Result<usize> {
        let mut taken = 0;
        loop {
            if self.position == self.filled && !self.fill()? {
                return Ok(taken);
            }
            let block = &self.buffer[self.position..self.filled];
            let run = plain_ascii_run(block, stop);
            out.extend(block[..run].iter().map(|&byte| u16::from(byte)));
            self.position += run;
            taken += run;
            if self.position < self.filled {
                return Ok(taken);
            }
        }
    }

    fn take_simple_escape(&mut self) -> io::Result<Option<(u16, usize)>> {
        let rest = &self.buffer[self.position..self.filled];
        let escape = simple_escape(rest);
        if let Some((_, length)) = escape {
            self.position += length;
        }
        Ok(escape)
    }

    /// Retrieves the next unchecked char in u32 code point.
    fn next_char(&mut self) -> io::Result<Option<u32>> {
        // Decode UTF-8
        let x = match self.next_byte()? {
            Some(b) if b >= 128 => b,         // UTF-8 codepoint
            b => return Ok(b.map(u32::from)), // ASCII or None
        };

        // Multibyte case follows
        // Decode from a byte combination out of: [[[x y] z] w]
        // NOTE: Performance is sensitive to the exact formulation here
        let init = utf8_first_byte(x, 2);
        let y = self.next_byte()?.unwrap_or(0);
        let mut ch = utf8_acc_cont_byte(init, y);
        if x >= 0xE0 {
            // [[x y z] w] case
            // 5th bit in 0xE0 .. 0xEF is always clear, so `init` is still valid
            let z = self.next_byte()?.unwrap_or(0);
            let y_z = utf8_acc_cont_byte(u32::from(y & CONT_MASK), z);
            ch = init << 12 | y_z;
            if x >= 0xF0 {
                // [x y z w] case
                // use only the lower 3 bits of `init`
                let w = self.next_byte()?.unwrap_or(0);
                ch = (init & 7) << 18 | utf8_acc_cont_byte(y_z, w);
            }
        };

        Ok(Some(ch))
    }
}

/// FerroScript: the length of the prefix of `block` without a byte that is
/// `stop`, a backslash, `\n`, `\r` or not ASCII; eight bytes a step.
fn plain_ascii_run(block: &[u8], stop: u8) -> usize {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    // A lane's high bit is set where the lane's byte equals `byte` (or is
    // not ASCII, which `special` also catches).
    let equal = |word: u64, byte: u8| {
        let zero = word ^ (ONES * u64::from(byte));
        zero.wrapping_sub(ONES) & !zero
    };
    let mut at = 0;
    while let Some(chunk) = block.get(at..at + 8) {
        let word = u64::from_le_bytes(chunk.try_into().unwrap());
        let special = (word | equal(word, stop) | equal(word, b'\\') | equal(word, b'\n') | equal(word, b'\r')) & HIGH;
        if special != 0 {
            return at + (special.trailing_zeros() / 8) as usize;
        }
        at += 8;
    }
    at + block[at..]
        .iter()
        .position(|&byte| byte >= 0x80 || byte == stop || byte == b'\\' || byte == b'\n' || byte == b'\r')
        .unwrap_or(block.len() - at)
}

/// FerroScript: the code unit of the escape sequence at the start of
/// `bytes` and its length, for the escapes `take_simple_escape` takes.
fn simple_escape(bytes: &[u8]) -> Option<(u16, usize)> {
    let hex = |digits: &[u8]| {
        digits.iter().try_fold(0_u16, |value, &digit| {
            Some(value << 4 | char::from(digit).to_digit(16)? as u16)
        })
    };
    let [b'\\', kind, ..] = *bytes else {
        return None;
    };
    Some(match kind {
        b'u' => (hex(bytes.get(2..6)?)?, 6),
        b'x' => (hex(bytes.get(2..4)?)?, 4),
        b'b' => (0x08, 2),
        b't' => (0x09, 2),
        b'n' => (0x0A, 2),
        b'v' => (0x0B, 2),
        b'f' => (0x0C, 2),
        b'r' => (0x0D, 2),
        // \0 is NUL unless a digit follows (a legacy octal escape).
        b'0' if !bytes.get(2)?.is_ascii_digit() => (0, 2),
        // Octal and non-octal decimal escapes, line continuations and
        // non-ASCII characters take the general path.
        b'0'..=b'9' | b'\n' | b'\r' | 0x80.. => return None,
        _ => (u16::from(kind), 2),
    })
}

/// Mask of the value bits of a continuation byte.
const CONT_MASK: u8 = 0b0011_1111;

/// Returns the initial codepoint accumulator for the first byte.
/// The first byte is special, only want bottom 5 bits for width 2, 4 bits
/// for width 3, and 3 bits for width 4.
fn utf8_first_byte(byte: u8, width: u32) -> u32 {
    u32::from(byte & (0x7F >> width))
}

/// Returns the value of `ch` updated with continuation byte `byte`.
fn utf8_acc_cont_byte(ch: u32, byte: u8) -> u32 {
    (ch << 6) | u32::from(byte & CONT_MASK)
}
