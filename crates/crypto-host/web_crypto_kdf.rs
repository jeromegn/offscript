//! Library key-derivation adapters, writing one caller-owned output span.
pub(super) fn derive(
    kind: u8,
    hash: u8,
    key: &[u8],
    salt: &[u8],
    info: &[u8],
    iterations: u32,
    out: &mut [u8],
) -> Result<usize, i32> {
    if kind == 11 && iterations == 0 {
        return Err(3);
    }
    macro_rules! run {
        ($hash:ty) => {{
            if kind == 10 {
                hkdf::Hkdf::<$hash>::new(Some(salt), key)
                    .expand(info, out)
                    .map_err(|_| 3)?;
            } else if kind == 11 {
                if !out.is_empty() {
                    pbkdf2::pbkdf2_hmac::<$hash>(key, salt, iterations, out)
                }
            } else {
                return Err(28);
            }
            Ok(out.len())
        }};
    }
    match hash {
        1 => run!(sha1::Sha1),
        2 => run!(sha2::Sha256),
        3 => run!(sha2::Sha384),
        4 => run!(sha2::Sha512),
        _ => Err(28),
    }
}
