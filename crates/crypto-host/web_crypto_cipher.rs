//! Cipher mode adapters. The primitives and padding are library operations.
use super::{range, Key};
use aes::cipher::{
    block_padding::Pkcs7, BlockModeDecrypt, BlockModeEncrypt, KeyIvInit, StreamCipher,
};
use aes_kw::KeyInit;
#[path = "web_crypto_gcm.rs"]
mod gcm;
use std::ops::Range;

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, i32> {
    Ok(u32::from_le_bytes(
        bytes.get(at..at + 4).ok_or(3)?.try_into().map_err(|_| 3)?,
    ))
}
fn read_range(bytes: &[u8], at: usize, total: usize) -> Result<Range<usize>, i32> {
    range(
        read_u32(bytes, at)? as usize,
        read_u32(bytes, at + 4)? as usize,
        total,
    )
}
fn input<'a>(
    before: &'a [u8],
    after: &'a [u8],
    out: &Range<usize>,
    r: Range<usize>,
) -> Result<&'a [u8], i32> {
    if r.is_empty() {
        return Ok(&[]);
    }
    if r.end <= out.start {
        return before.get(r).ok_or(3);
    }
    if r.start >= out.end {
        return after.get(r.start - out.end..r.end - out.end).ok_or(3);
    }
    Err(3)
}
pub(super) fn operate(
    key: &Key,
    decrypt: bool,
    bytes: &mut [u8],
    header: usize,
) -> Result<(), i32> {
    let h = range(header, 48, bytes.len())?;
    let data = read_range(bytes, header, bytes.len())?;
    let iv = read_range(bytes, header + 8, bytes.len())?;
    let aad = read_range(bytes, header + 16, bytes.len())?;
    let output = read_range(bytes, header + 24, bytes.len())?;
    if output.start < h.end && output.end > h.start {
        return Err(3);
    }
    let requested = read_u32(bytes, header + 32)? as usize;
    let hash_value = read_u32(bytes, header + 44)?;
    if hash_value > 4 {
        return Err(28);
    }
    let hash = hash_value as u8;
    let param = read_u32(bytes, header + 36)?;
    if read_u32(bytes, header + 40)? != key.kind as u32 {
        return Err(29);
    }
    let result = {
        let (before, rest) = bytes.split_at_mut(output.start);
        let (out, after) = rest.split_at_mut(output.len());
        let message = input(before, after, &output, data)?;
        let iv = input(before, after, &output, iv)?;
        let aad = input(before, after, &output, aad)?;
        let r = match key.kind {
            18 if hash == key.hash => {
                if let Some(super::ec::Material::Rsa(k)) = key.material.as_deref() {
                    k.crypt(hash, decrypt, message, iv, out)
                } else {
                    Err(29)
                }
            }
            6 => gcm::crypt(&key.bytes, decrypt, message, iv, aad, param, out),
            7 => cbc(&key.bytes, decrypt, message, iv, out),
            8 => ctr(&key.bytes, message, iv, param, out),
            9 => kw(&key.bytes, decrypt, message, out),
            10 | 11 if !decrypt => super::derive::derive(
                key.kind,
                hash,
                &key.bytes,
                message,
                iv,
                param,
                out.get_mut(..requested).ok_or(3)?,
            ),
            _ => Err(29),
        };
        if r.is_err() {
            out.fill(0)
        }
        r
    }?;
    bytes[header + 32..header + 36].copy_from_slice(&(result as u32).to_le_bytes());
    Ok(())
}
fn cbc(key: &[u8], decrypt: bool, data: &[u8], iv: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    if iv.len() != 16 || decrypt && (data.is_empty() || data.len() % 16 != 0) {
        return Err(3);
    }
    macro_rules! crypt {
        ($aes:ty) => {{
            if decrypt {
                cbc::Decryptor::<$aes>::new_from_slices(key, iv)
                    .map_err(|_| 3)?
                    .decrypt_padded_b2b::<Pkcs7>(data, out)
                    .map(|s| s.len())
                    .map_err(|_| 3)
            } else {
                cbc::Encryptor::<$aes>::new_from_slices(key, iv)
                    .map_err(|_| 3)?
                    .encrypt_padded_b2b::<Pkcs7>(data, out)
                    .map(|s| s.len())
                    .map_err(|_| 3)
            }
        }};
    }
    match key.len() {
        16 => crypt!(aes::Aes128),
        24 => crypt!(aes::Aes192),
        32 => crypt!(aes::Aes256),
        _ => Err(30),
    }
}
fn ctr(key: &[u8], data: &[u8], iv: &[u8], bits: u32, out: &mut [u8]) -> Result<usize, i32> {
    if iv.len() != 16 || bits == 0 || bits > 128 || out.len() < data.len() {
        return Err(3);
    }
    let blocks = data.len().div_ceil(16) as u128;
    let counter = u128::from_be_bytes(iv.try_into().map_err(|_| 3)?);
    // The library handles full-width CTR. Split at the single permitted low-m
    // wrap, preserving the nonce's high bits; no block/keystream is implemented here.
    let (first, reset) = if bits == 128 {
        (data.len(), 0)
    } else {
        let limit = 1u128 << bits;
        if blocks > limit {
            return Err(3);
        }
        let until = limit - (counter & (limit - 1));
        (
            if until >= blocks {
                data.len()
            } else {
                until as usize * 16
            },
            counter & !(limit - 1),
        )
    };
    macro_rules! crypt {
        ($aes:ty) => {{
            let mut cipher = ctr::Ctr128BE::<$aes>::new_from_slices(key, iv).map_err(|_| 3)?;
            cipher
                .try_apply_keystream_b2b(&data[..first], &mut out[..first])
                .map_err(|_| 3)?;
            if first < data.len() {
                let mut cipher = ctr::Ctr128BE::<$aes>::new_from_slices(key, &reset.to_be_bytes())
                    .map_err(|_| 3)?;
                cipher
                    .try_apply_keystream_b2b(&data[first..], &mut out[first..data.len()])
                    .map_err(|_| 3)?;
            }
            Ok(data.len())
        }};
    }
    match key.len() {
        16 => crypt!(aes::Aes128),
        24 => crypt!(aes::Aes192),
        32 => crypt!(aes::Aes256),
        _ => Err(30),
    }
}
fn kw(key: &[u8], decrypt: bool, data: &[u8], out: &mut [u8]) -> Result<usize, i32> {
    if data.len() % 8 != 0 || data.len() < if decrypt { 24 } else { 16 } {
        return Err(3);
    }
    macro_rules! crypt {
        ($kw:ty) => {{
            let k = <$kw>::new_from_slice(key).map_err(|_| 30)?;
            if decrypt {
                k.unwrap_key(data, out).map(|s| s.len()).map_err(|_| 3)
            } else {
                k.wrap_key(data, out).map(|s| s.len()).map_err(|_| 3)
            }
        }};
    }
    match key.len() {
        16 => crypt!(aes_kw::KwAes128),
        24 => crypt!(aes_kw::KwAes192),
        32 => crypt!(aes_kw::KwAes256),
        _ => Err(30),
    }
}
