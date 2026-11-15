//! RustCrypto-only AES-GCM adapter. No local counter mode or authenticator.
use aes::cipher::{BlockCipherEncrypt, BlockSizeUser, array::ArraySize, consts::U16};
use aes_gcm::{AeadInOut, AesGcm, KeyInit, Nonce, Tag, TagSize, aead::inout::InOutBuf};

// Bounds code generation and matches the pinned WPT's 12- and 32-byte IVs.
// Each size 1..=MAX_IV_BYTES is dispatched to the crate's own nonce derivation.
include!(concat!(env!("OUT_DIR"), "/web_crypto_gcm_limit.rs"));

pub(super) fn crypt(
    key: &[u8],
    decrypt: bool,
    data: &[u8],
    iv: &[u8],
    aad: &[u8],
    tag_bits: u32,
    out: &mut [u8],
) -> Result<usize, i32> {
    if iv.is_empty()
        || iv.len() > MAX_IV_BYTES
        || !matches!(tag_bits, 32 | 64 | 96 | 104 | 112 | 120 | 128)
    {
        return Err(3);
    }
    let tag_len = tag_bits as usize / 8;
    let length = if decrypt {
        data.len().checked_sub(tag_len).ok_or(3)?
    } else {
        data.len()
    };
    let result_len = if decrypt {
        length
    } else {
        length.checked_add(tag_len).ok_or(3)?
    };
    if out.len() < result_len {
        return Err(3);
    }
    // The generated dispatch enumerates public parameter types only. The crate
    // performs all GCM encryption, nonce GHASH, tag truncation and verification.
    include!(concat!(env!("OUT_DIR"), "/web_crypto_gcm_dispatch.rs"))
}

#[inline(never)]
fn crypt_typed<A, N, T>(
    key: &[u8],
    decrypt: bool,
    data: &[u8],
    iv: &[u8],
    aad: &[u8],
    out: &mut [u8],
    length: usize,
    result_len: usize,
) -> Result<usize, i32>
where
    A: BlockCipherEncrypt + BlockSizeUser<BlockSize = U16> + KeyInit,
    N: ArraySize,
    T: TagSize,
{
    let cipher = AesGcm::<A, N, T>::new_from_slice(key).map_err(|_| 30)?;
    let nonce = Nonce::<N>::try_from(iv).map_err(|_| 3)?;
    if decrypt {
        let tag = Tag::<T>::try_from(&data[length..]).map_err(|_| 3)?;
        // aes-gcm 0.11's public hazmat feature admits U4/U8 as well as U12..U16.
        // Its constant-time comparison precedes CTR, including for short tags.
        let bytes = InOutBuf::new(&data[..length], &mut out[..length]).map_err(|_| 3)?;
        cipher
            .decrypt_inout_detached(&nonce, aad, bytes, &tag)
            .map_err(|_| 3)?;
    } else {
        let bytes = InOutBuf::new(data, &mut out[..length]).map_err(|_| 3)?;
        let tag = cipher
            .encrypt_inout_detached(&nonce, aad, bytes)
            .map_err(|_| 3)?;
        out[length..result_len].copy_from_slice(&tag);
    }
    Ok(result_len)
}
