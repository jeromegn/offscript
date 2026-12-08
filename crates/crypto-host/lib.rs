//! Store-local WebCrypto capability. No key registry or numeric handles.
#[path = "web_crypto_cipher.rs"]
mod cipher;
#[path = "web_crypto_kdf.rs"]
mod derive;
#[path = "web_crypto_ec.rs"]
mod ec;
pub mod node_crypto;
use hmac::Mac;
use sha2::Digest;
use std::sync::{
    atomic::{AtomicUsize, Ordering},
    Arc, OnceLock,
};
use wasmtime::{AnyRef, Caller, ExternRef, Rooted, I31};
use zeroize::Zeroizing;

const MAX_BYTES: usize = 256 << 20;
/// Fixed-base curve table byte estimate used by engine memory probes.
pub const CURVE_TABLE_BYTES: usize = 33 * 8 * std::mem::size_of::<p256::ProjectivePoint>()
    + 49 * 8 * std::mem::size_of::<p384::ProjectivePoint>()
    + 67 * 8 * std::mem::size_of::<p521::ProjectivePoint>();
#[doc(hidden)]
pub const KEY_MATERIAL_ALLOCATION_BYTES: usize = std::mem::size_of::<ec::Material>();
const MAX_KEYS: usize = 16_384;
const MAX_KEY: usize = 64 << 20;
#[derive(Default)]
pub struct Budget {
    bytes: AtomicUsize,
    keys: AtomicUsize,
}
impl Budget {
    /// Live host key bytes and capabilities, for embedding diagnostics.
    pub fn usage(&self) -> (usize, usize) {
        (self.bytes.load(Ordering::Relaxed), self.keys.load(Ordering::Relaxed))
    }
}
struct Key {
    bytes: Zeroizing<Vec<u8>>,
    material: Option<Box<ec::Material>>,
    charge: usize,
    hash: u8,
    kind: u8,
    extractable: bool,
    budget: Arc<Budget>,
}
impl Drop for Key {
    fn drop(&mut self) {
        self.budget.bytes.fetch_sub(self.charge, Ordering::Relaxed);
        self.budget.keys.fetch_sub(1, Ordering::Relaxed);
    }
}
impl Key {
    fn new(
        budget: Arc<Budget>,
        len: usize,
        hash: u8,
        extractable: bool,
        kind: u8,
    ) -> Result<Self, i32> {
        if len > MAX_KEY {
            return Err(3);
        }
        if budget
            .keys
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                (n < MAX_KEYS).then_some(n + 1)
            })
            .is_err()
        {
            return Err(3);
        }
        if budget
            .bytes
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                n.checked_add(len).filter(|n| *n <= MAX_BYTES)
            })
            .is_err()
        {
            budget.keys.fetch_sub(1, Ordering::Relaxed);
            return Err(3);
        }
        Ok(Self {
            bytes: Zeroizing::new(vec![0; len]),
            material: None,
            charge: len,
            hash,
            kind,
            extractable,
            budget,
        })
    }
}
fn range(address: usize, length: usize, total: usize) -> Result<std::ops::Range<usize>, i32> {
    let end = address
        .checked_add(length)
        .filter(|n| *n <= total)
        .ok_or(3)?;
    Ok(address..end)
}
fn packed(v: i64, total: usize) -> Result<std::ops::Range<usize>, i32> {
    range(v as u32 as usize, (v as u64 >> 32) as usize, total)
}
fn hash(id: u8, data: &[u8], out: &mut [u8; 64]) -> Result<usize, i32> {
    macro_rules! digest {
        ($t:ty) => {{
            let d = <$t>::digest(data);
            out[..d.len()].copy_from_slice(&d);
            Ok(d.len())
        }};
    }
    match id {
        1 => digest!(sha1::Sha1),
        2 => digest!(sha2::Sha256),
        3 => digest!(sha2::Sha384),
        4 => digest!(sha2::Sha512),
        _ => Err(28),
    }
}
fn sign(key: &Key, data: &[u8], out: &mut [u8; 64]) -> Result<usize, i32> {
    macro_rules! mac {
        ($t:ty) => {{
            let mut h = hmac::Hmac::<$t>::new_from_slice(&key.bytes).map_err(|_| 3)?;
            h.update(data);
            let d = h.finalize().into_bytes();
            out[..d.len()].copy_from_slice(&d);
            Ok(d.len())
        }};
    }
    match key.hash {
        1 => mac!(sha1::Sha1),
        2 => mac!(sha2::Sha256),
        3 => mac!(sha2::Sha384),
        4 => mac!(sha2::Sha512),
        _ => Err(28),
    }
}
fn verify(key: &Key, data: &[u8], signature: &[u8]) -> Result<bool, i32> {
    macro_rules! mac {
        ($t:ty) => {{
            let mut h = hmac::Hmac::<$t>::new_from_slice(&key.bytes).map_err(|_| 3)?;
            h.update(data);
            Ok(h.verify_slice(signature).is_ok())
        }};
    }
    match key.hash {
        1 => mac!(sha1::Sha1),
        2 => mac!(sha2::Sha256),
        3 => mac!(sha2::Sha384),
        4 => mac!(sha2::Sha512),
        _ => Err(28),
    }
}
pub fn callback<T: 'static>(
    mut caller: Caller<'_, T>,
    memory: wasmtime::Memory,
    op: i32,
    handle: Option<Rooted<AnyRef>>,
    a: i64,
    b: i64,
    c: f64,
    budget: &OnceLock<Arc<Budget>>,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let result = (|| -> Result<Option<Arc<Key>>, i32> {
        if op == 1 {
            if a < 0 || !(0..=65536).contains(&b) {
                return Err(3);
            }
            let data = memory.data_mut(&mut caller);
            let r = range(a as usize, b as usize, data.len())?;
            getrandom::fill(&mut data[r]).map_err(|_| 3)?;
            return Ok(None);
        }
        if op == 2 {
            let data = memory.data_mut(&mut caller);
            let input = packed(a, data.len())?;
            let mut output = [0; 64];
            let length = hash(c as u8, &data[input], &mut output)?;
            let out = range(b as usize, length, data.len())?;
            data[out].copy_from_slice(&output[..length]);
            return Ok(None);
        }
        if op == 3 || op == 4 {
            if b < 0 || b > MAX_KEY as i64 * 8 || c < 0.0 || c > 4294967295.0 || c.fract() != 0.0 {
                return Err(3);
            }
            let flags = c as u32;
            let kind = if flags >> 16 == 0 {
                5
            } else {
                (flags >> 16) as u8
            };
            if flags >> 16 > 11 || flags & 0xfe00 != 0 || !matches!(kind, 5..=11) {
                return Err(28);
            }
            if matches!(kind, 6..=9) && !matches!(b, 128 | 192 | 256) {
                return Err(if op == 3 { 30 } else { 3 });
            }
            if kind == 5 && (b == 0 || !(1..=4).contains(&(flags & 255))) {
                return Err(3);
            }
            if kind >= 10 && (op == 4 || flags & 511 != 0) {
                return Err(28);
            }
            let mut key = Key::new(
                budget.get_or_init(Default::default).clone(),
                ((b + 7) / 8) as usize,
                (flags & 255) as u8,
                flags & 256 != 0,
                kind,
            )?;
            if op == 3 {
                let data = memory.data(&caller);
                let input = packed(a, data.len())?;
                if input.len() != key.bytes.len() {
                    return Err(30);
                }
                key.bytes.copy_from_slice(&data[input]);
            } else {
                getrandom::fill(&mut key.bytes).map_err(|_| 3)?;
            }
            if b & 7 != 0 {
                let last = key.bytes.last_mut().ok_or(3)?;
                *last &= 255u8 << (8 - (b & 7));
            }
            return Ok(Some(Arc::new(key)));
        }
        if op == 10 || op == 11 {
            let flags = c as u32;
            let kind = (flags >> 16) as u8;
            let curve = ((flags >> 9) & 7) as u8;
            if kind >= 16 && !(1..=4).contains(&(flags & 255)) {
                return Err(28);
            }
            if !matches!(kind, 12..=18)
                || !(if kind <= 13 {
                    matches!(curve, 1..=3)
                } else {
                    curve == 0
                })
                || !(if op == 10 {
                    (0..=3).contains(&b)
                } else if kind >= 16 {
                    (0..=4294967295i64).contains(&b)
                } else {
                    b == 0
                })
            {
                return Err(28);
            }
            let material = {
                let data = memory.data(&caller);
                let bytes = if op == 10 || kind >= 16 {
                    &data[packed(a, data.len())?]
                } else {
                    &[]
                };
                ec::Material::create(curve, kind, b as u32, bytes, op == 11)?
            };
            let public = if op == 11 {
                Some(material.public_copy())
            } else {
                None
            };
            let array = handle
                .ok_or(3)?
                .as_array(&caller)
                .map_err(|_| 3)?
                .ok_or(3)?;
            if let ec::Material::Rsa(k) = &material {
                let address = array
                    .get(&mut caller, 2)
                    .map_err(|_| 3)?
                    .unwrap_anyref()
                    .copied()
                    .ok_or(3)?
                    .as_i31(&caller)
                    .map_err(|_| 3)?
                    .ok_or(3)?
                    .get_u32() as usize;
                let e = k.exponent();
                let out = range(address, e.len() + 8, memory.data_size(&caller))?;
                let dst = &mut memory.data_mut(&mut caller)[out];
                dst[..4].copy_from_slice(&k.bits().to_le_bytes());
                dst[4..8].copy_from_slice(&(e.len() as u32).to_le_bytes());
                dst[8..].copy_from_slice(&e);
            }
            for (i, m) in std::iter::once(material).chain(public).enumerate() {
                let mut k = Key::new(
                    budget.get_or_init(Default::default).clone(),
                    0,
                    0,
                    if i == 1 { true } else { flags & 256 != 0 },
                    kind,
                )?;
                // Charge parsed keys without a second secret-byte representation.
                let charge = std::mem::size_of::<ec::Material>() + m.extra_charge();
                k.budget
                    .bytes
                    .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |n| {
                        n.checked_add(charge).filter(|n| *n <= MAX_BYTES)
                    })
                    .map_err(|_| 3)?;
                k.charge = charge;
                k.hash = (flags & 255) as u8;
                k.material = Some(Box::new(m));
                let ext = ExternRef::new(&mut caller, Arc::new(k)).map_err(|_| 3)?;
                let h = AnyRef::convert_extern(&mut caller, ext).map_err(|_| 3)?;
                array
                    .set(&mut caller, i as u32, wasmtime::Val::AnyRef(Some(h)))
                    .map_err(|_| 3)?;
            }
            return Ok(None);
        }
        if op == 13 {
            let array = handle
                .ok_or(29)?
                .as_array(&caller)
                .map_err(|_| 29)?
                .ok_or(29)?;
            let mut keys: [Option<Arc<Key>>; 2] = [None, None];
            for i in 0..2 {
                let h = array
                    .get(&mut caller, i)
                    .map_err(|_| 29)?
                    .unwrap_anyref()
                    .copied()
                    .ok_or(29)?;
                let ext = ExternRef::convert_any(&mut caller, h).map_err(|_| 29)?;
                let k = ext
                    .data(&caller)
                    .map_err(|_| 29)?
                    .and_then(|v| v.downcast_ref::<Arc<Key>>())
                    .ok_or(29)?
                    .clone();
                if !matches!(k.kind, 13 | 15)
                    || !budget.get().is_some_and(|b| Arc::ptr_eq(b, &k.budget))
                {
                    return Err(29);
                }
                keys[i as usize] = Some(k)
            }
            let bytes = keys[0]
                .as_ref()
                .ok_or(29)?
                .material
                .as_ref()
                .ok_or(29)?
                .derive(keys[1].as_ref().ok_or(29)?.material.as_ref().ok_or(29)?)?;
            let bits = if c < 0.0 { bytes.len() * 8 } else { c as usize };
            if bits > bytes.len() * 8 {
                return Err(3);
            }
            let n = (bits + 7) / 8;
            let out = range(a as usize, n + 4, memory.data_size(&caller))?;
            let dst = &mut memory.data_mut(&mut caller)[out];
            dst[..4].copy_from_slice(&(n as u32).to_le_bytes());
            dst[4..].copy_from_slice(&bytes[..n]);
            if bits % 8 != 0 && n > 0 {
                dst[n + 3] &= 255u8 << (8 - bits % 8)
            }
            return Ok(None);
        }
        let handle = handle.ok_or(29)?;
        let external = ExternRef::convert_any(&mut caller, handle).map_err(|_| 29)?;
        let key = external
            .data(&caller)
            .map_err(|_| 29)?
            .and_then(|v| v.downcast_ref::<Arc<Key>>())
            .ok_or(29)?
            .clone();
        if !budget.get().is_some_and(|b| Arc::ptr_eq(b, &key.budget)) {
            return Err(29);
        }
        if key.kind == 18 && (op == 8 || op == 9) {
            if a < 0 || b != 48 || c != 0.0 {
                return Err(3);
            }
            cipher::operate(&key, op == 9, memory.data_mut(&mut caller), a as usize)?;
            return Ok(None);
        }
        if let Some(material) = &key.material {
            if op == 15 || op == 16 {
                if !matches!(key.kind, 16 | 17) || c < 0.0 || c > 4294967295.0 || c.fract() != 0.0 {
                    return Err(29);
                }
                let ec::Material::Rsa(k) = material.as_ref() else {
                    return Err(29);
                };
                let data = memory.data(&caller);
                let message = packed(a, data.len())?;
                if op == 15 {
                    let sig = k.sign(key.kind, key.hash, c as u32, &data[message])?;
                    let out = range(b as usize, sig.len() + 4, data.len())?;
                    let dst = &mut memory.data_mut(&mut caller)[out];
                    dst[..4].copy_from_slice(&(sig.len() as u32).to_le_bytes());
                    dst[4..].copy_from_slice(&sig);
                    return Ok(None);
                }
                let h = range(b as usize, 12, data.len())?;
                let addr = u32::from_le_bytes(data[h.start..h.start + 4].try_into().map_err(|_| 3)?)
                    as usize;
                let n =
                    u32::from_le_bytes(data[h.start + 4..h.start + 8].try_into().map_err(|_| 3)?)
                        as usize;
                let sig = range(addr, n, data.len())?;
                let valid = k.verify(key.kind, key.hash, c as u32, &data[message], &data[sig])?;
                memory.data_mut(&mut caller)[h.start + 8..h.start + 12]
                    .copy_from_slice(&(valid as u32).to_le_bytes());
                return Ok(None);
            }
            if op == 12 {
                if !key.extractable {
                    return Err(29);
                }
                let bytes = material.export(c as u8)?;
                if bytes.len() + 4 > b as usize {
                    return Err(3);
                }
                let out = range(a as usize, bytes.len() + 4, memory.data_size(&caller))?;
                let dst = &mut memory.data_mut(&mut caller)[out];
                dst[..4].copy_from_slice(&(bytes.len() as u32).to_le_bytes());
                dst[4..].copy_from_slice(&bytes);
                return Ok(None);
            }
            if !matches!(key.kind, 12 | 14) {
                return Err(29);
            }
            let data = memory.data(&caller);
            let input = packed(a, data.len())?;
            if op == 6 {
                let mut sig = [0; 132];
                let n = material.sign(c as u8, &data[input], &mut sig)?;
                let out = range(b as usize, n + 4, data.len())?;
                let dst = &mut memory.data_mut(&mut caller)[out];
                dst[..4].copy_from_slice(&(n as u32).to_le_bytes());
                dst[4..].copy_from_slice(&sig[..n]);
                return Ok(None);
            }
            if op == 7 {
                let flags = c as u64;
                let signature = range(b as usize, flags as u32 as usize, data.len())?;
                let valid = material.verify((flags >> 32) as u8, &data[input], &data[signature])?;
                let out = range(b as usize, 4, data.len())?;
                memory.data_mut(&mut caller)[out].copy_from_slice(&(valid as u32).to_le_bytes());
                return Ok(None);
            }
            return Err(28);
        }
        // Clone only the externref root; never copy the secret out of its owner.
        if op == 5 {
            if !key.extractable {
                return Err(29);
            }
            if b < 0 || b as usize != key.bytes.len() {
                return Err(3);
            }
            let out = range(a as usize, b as usize, memory.data_size(&caller))?;
            memory.data_mut(&mut caller)[out].copy_from_slice(&key.bytes);
            return Ok(None);
        }
        if op == 8 || op == 9 {
            if a < 0 || b != 48 || c != 0.0 {
                return Err(3);
            }
            cipher::operate(&key, op == 9, memory.data_mut(&mut caller), a as usize)?;
            return Ok(None);
        }
        if key.kind != 5 {
            return Err(29);
        }
        let data = memory.data(&caller);
        let input = packed(a, data.len())?;
        if op == 6 {
            let mut output = [0; 64];
            let n = sign(&key, &data[input], &mut output)?;
            let out = range(b as usize, n + 4, data.len())?;
            let dst = &mut memory.data_mut(&mut caller)[out];
            dst[..4].copy_from_slice(&(n as u32).to_le_bytes());
            dst[4..].copy_from_slice(&output[..n]);
            return Ok(None);
        }
        if op == 7 {
            if c < 0.0 || c > 64.0 || c.fract() != 0.0 {
                return Err(3);
            }
            let sig = range(b as usize, c as usize, data.len())?;
            let out = range(b as usize, 4, data.len())?;
            let valid = verify(&key, &data[input], &data[sig])?;
            memory.data_mut(&mut caller)[out].copy_from_slice(&(valid as u32).to_le_bytes());
            return Ok(None);
        }
        Err(28)
    })();
    match result {
        Ok(None) => Ok(None),
        Ok(Some(key)) => {
            let r = ExternRef::new(&mut caller, key)?;
            Ok(Some(AnyRef::convert_extern(&mut caller, r)?))
        }
        Err(code) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(code)))),
    }
}

