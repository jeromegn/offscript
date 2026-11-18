//! Local Fetch responses are immutable Blob ranges. Hash only the strongest
//! supported algorithm, irrespective of the number of candidate digests.
use super::{Host, visit_parts};
use sha2::{Digest, Sha256, Sha384, Sha512};
use wasmtime::{AnyRef, Caller, Rooted};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Algorithm {
    Sha256,
    Sha384,
    Sha512,
}

fn metadata(bytes: &[u8]) -> impl Iterator<Item = (Algorithm, &[u8])> {
    bytes.split(u8::is_ascii_whitespace).filter_map(|token| {
        if !token.iter().all(u8::is_ascii_graphic) {
            return None;
        }
        let expression = token.split(|&b| b == b'?').next()?;
        let dash = expression.iter().position(|&b| b == b'-')?;
        let alg = &expression[..dash];
        let algorithm = if alg.eq_ignore_ascii_case(b"sha256") {
            Algorithm::Sha256
        } else if alg.eq_ignore_ascii_case(b"sha384") {
            Algorithm::Sha384
        } else if alg.eq_ignore_ascii_case(b"sha512") {
            Algorithm::Sha512
        } else {
            return None;
        };
        // CSP base64-value permits both alphabets and up to two trailing '='.
        let value = &expression[dash + 1..];
        let end = value.iter().position(|&b| b == b'=').unwrap_or(value.len());
        if end == 0
            || value.len() - end > 2
            || !value[end..].iter().all(|&b| b == b'=')
            || !value[..end]
                .iter()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'-' | b'_'))
        {
            return None;
        }
        Some((algorithm, value))
    })
}

// SHA-512 is the largest result (88 padded base64 characters). A fixed
// buffer avoids allocating or decoding untrusted strings for each candidate.
fn encode_digest(digest: &[u8], out: &mut [u8; 88]) -> usize {
    const ABC: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut n = 0;
    for part in digest.chunks(3) {
        let bits = (u32::from(part[0]) << 16)
            | (u32::from(*part.get(1).unwrap_or(&0)) << 8)
            | u32::from(*part.get(2).unwrap_or(&0));
        for i in 0..4 {
            out[n] = if i > part.len() {
                b'='
            } else {
                ABC[((bits >> (18 - 6 * i)) & 63) as usize]
            };
            n += 1;
        }
    }
    n
}

fn matches_digest(expected: &[u8], encoded: &[u8]) -> bool {
    let actual = if expected.ends_with(b"=") {
        encoded
    } else {
        encoded
            .strip_suffix(b"==")
            .or_else(|| encoded.strip_suffix(b"="))
            .unwrap_or(encoded)
    };
    expected.len() == actual.len()
        && expected.iter().zip(actual).all(|(&e, &a)| {
            (match e {
                b'-' => b'+',
                b'_' => b'/',
                _ => e,
            }) == a
        })
}

pub(super) fn verify<T: Host>(
    mut c: Caller<'_, T>,
    metadata_bytes: Option<Rooted<AnyRef>>,
    parts: Option<Rooted<AnyRef>>,
    count: u32,
    size: f64,
) -> wasmtime::Result<i32> {
    let text = metadata_bytes
        .ok_or_else(|| wasmtime::format_err!("missing integrity metadata"))?
        .unwrap_array(&c)?;
    let n = text.len(&c)?;
    c.data_mut().runtime_charge(n as usize)?;
    let Some(strongest) =
        text.with_i8_range(&mut c, 0..n, |b| metadata(b).map(|(a, _)| a).max())?
    else {
        return Ok(1);
    };
    let parts = parts
        .ok_or_else(|| wasmtime::format_err!("missing integrity body"))?
        .unwrap_array(&c)?;
    c.data_mut().runtime_charge(size as usize)?;
    let mut encoded = [0; 88];
    macro_rules! hash {
        ($alg:ty) => {{
            let mut hash = <$alg>::new();
            visit_parts(&mut c, parts, count, |bytes| hash.update(bytes))?;
            encode_digest(&hash.finalize(), &mut encoded)
        }};
    }
    let len = match strongest {
        Algorithm::Sha256 => hash!(Sha256),
        Algorithm::Sha384 => hash!(Sha384),
        Algorithm::Sha512 => hash!(Sha512),
    };
    text.with_i8_range(&mut c, 0..n, |b| {
        i32::from(metadata(b).any(|(a, v)| a == strongest && matches_digest(v, &encoded[..len])))
    })
}
