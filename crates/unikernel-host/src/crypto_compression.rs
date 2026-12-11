//! `#![no_std]` Web Crypto (`offscript.crypto.host`) and Web Compression
//! (`offscript:compression`) guest bridges.
//!
//! - **Web Crypto:** Symmetric `CryptoKey` material lives inside guest-side
//!   `ExternRef`s in Slot 3. `getRandomValues`/`randomUUID`/`generateKey` use
//!   `RDRAND`; digest, HMAC, HKDF and PBKDF2 run in Ring 0 (`SHA-NI` SHA-256);
//!   AES-GCM/CBC/CTR/KW use `AES-NI` + `PCLMULQDQ` ([`crate::hw_crypto`]), so
//!   Web Crypto takes 0 VMEXITs. Only when `CPUID` lacks `RDRAND` or `AES-NI`
//!   do those operations fall back to the stateless `HC_HOST_CALL` RPCs, so
//!   keys still survive `L2` snapshot hibernation either way.
//! - **Web Compression:** `deflate`, `deflate-raw` and `gzip` streams run in
//!   Ring 0 ([`crate::deflate`], at most [`deflate::MAX_GUEST_CODECS`] live
//!   per store); `brotli` and streams past the cap step chunks (`<= 64 KiB`)
//!   through host `flate2`/`brotli` over `HC_HOST_CALL`.

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use offscript_unikernel_abi::{
    HOST_CAP_COMPRESSION, HOST_CAP_CRYPTO, HOST_OP_COMPRESS_CREATE, HOST_OP_COMPRESS_DROP,
    HOST_OP_COMPRESS_STEP, HOST_OP_CRYPTO_CIPHER, HOST_OP_CRYPTO_RANDOM, HostCallRequest,
};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, Caller, Extern, ExternRef, I31, Instance, Linker, Memory,
    Result, Rooted, Store, Val,
};

use crate::UnikernelHostState;
use crate::deflate::{self, GuestCodec};
use crate::hw_crypto::{self, F_AES};
use crate::tz::HostCallFn;

// ---------------------------------------------------------------------------
// Minimal #![no_std] SpinMutex for Compression Handle interior mutability
// ---------------------------------------------------------------------------

struct SpinMutex<T> {
    locked: AtomicBool,
    val: UnsafeCell<T>,
}

unsafe impl<T: Send> Sync for SpinMutex<T> {}
unsafe impl<T: Send> Send for SpinMutex<T> {}

impl<T> SpinMutex<T> {
    const fn new(val: T) -> Self {
        Self {
            locked: AtomicBool::new(false),
            val: UnsafeCell::new(val),
        }
    }

    #[inline]
    fn with<R>(&self, f: impl FnOnce(&mut T) -> R) -> R {
        while self
            .locked
            .compare_exchange_weak(false, true, Ordering::Acquire, Ordering::Relaxed)
            .is_err()
        {
            core::hint::spin_loop();
        }
        let r = f(unsafe { &mut *self.val.get() });
        self.locked.store(false, Ordering::Release);
        r
    }
}

// ---------------------------------------------------------------------------
// Web Crypto (`offscript.crypto.host` global funcref)
// ---------------------------------------------------------------------------

const MAX_KEY_BYTES: usize = 64 << 20;

struct CryptoKeyHandle {
    bytes: Vec<u8>,
    hash: u8,
    kind: u8,
    extractable: bool,
    store_token: u64,
}

impl Drop for CryptoKeyHandle {
    fn drop(&mut self) {
        for b in &mut self.bytes {
            unsafe { core::ptr::write_volatile(b, 0) };
        }
    }
}

fn check_range(addr: usize, len: usize, total: usize) -> core::result::Result<core::ops::Range<usize>, i32> {
    let end = addr.checked_add(len).filter(|&n| n <= total).ok_or(3)?;
    Ok(addr..end)
}

fn check_packed(v: i64, total: usize) -> core::result::Result<core::ops::Range<usize>, i32> {
    check_range(v as u32 as usize, ((v as u64) >> 32) as usize, total)
}

fn read_u32_le(bytes: &[u8], at: usize) -> core::result::Result<u32, i32> {
    Ok(u32::from_le_bytes(
        bytes.get(at..at + 4).ok_or(3)?.try_into().map_err(|_| 3)?,
    ))
}

fn read_range_hdr(
    bytes: &[u8],
    at: usize,
    total: usize,
) -> core::result::Result<core::ops::Range<usize>, i32> {
    check_range(read_u32_le(bytes, at)? as usize, read_u32_le(bytes, at + 4)? as usize, total)
}

/// Install the Web Crypto host callback into `offscript.crypto.host` if exported
/// and enabled in `ControlPage::host_cap_flags`.
pub fn enable_web_crypto(
    store: &mut Store<UnikernelHostState>,
    instance: &Instance,
) -> Result<()> {
    if (store.data().host_cap_flags & HOST_CAP_CRYPTO) == 0 {
        return Ok(());
    }
    let Some(global) = instance.get_global(&mut *store, "offscript.crypto.host") else {
        return Ok(());
    };
    if matches!(global.get(&mut *store), Val::FuncRef(Some(_))) {
        return Ok(());
    }
    let Some(memory) = instance.get_memory(&mut *store, "memory") else {
        return Ok(());
    };
    let store_token = store.data().crypto_store_token();
    let func = wasmtime::Func::wrap(
        &mut *store,
        move |caller: Caller<'_, UnikernelHostState>,
              op: i32,
              handle: Option<Rooted<AnyRef>>,
              a: i64,
              b: i64,
              c: f64| {
            crypto_callback(caller, memory, store_token, op, handle, a, b, c)
        },
    );
    global.set(&mut *store, Val::FuncRef(Some(func)))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn crypto_callback(
    mut caller: Caller<'_, UnikernelHostState>,
    memory: Memory,
    store_token: u64,
    op: i32,
    handle: Option<Rooted<AnyRef>>,
    a: i64,
    b: i64,
    c: f64,
) -> Result<Option<Rooted<AnyRef>>> {
    // Re-detect CPU features after a snapshot restore (possibly on another host).
    caller.data_mut().sync_resume_generation();
    let host_call = caller.data().callbacks.host_call;
    let outcome = (|| -> core::result::Result<Option<Arc<CryptoKeyHandle>>, i32> {
        // op 1: crypto.getRandomValues / randomUUID
        if op == 1 {
            if a < 0 || !(0..=65536).contains(&b) {
                return Err(3);
            }
            let len = b as usize;
            let data_len = memory.data_size(&caller);
            let r = check_range(a as usize, len, data_len)?;
            if len == 0 {
                return Ok(None);
            }
            // Ring-0 `RDRAND` (bulk: RDRAND-keyed AES-CTR), 0 VMEXITs; host CSPRNG
            // only if unsupported/failed.
            if hw_crypto::random_fill(&mut memory.data_mut(&mut caller)[r.clone()]) {
                return Ok(None);
            }
            let req = HostCallRequest {
                op: HOST_OP_CRYPTO_RANDOM,
                arg0: len as u64,
                ..Default::default()
            };
            let (resp, payload) = (host_call)(&req);
            if resp.status < 0 || payload.len() != len {
                return Err(if resp.status < 0 { -resp.status } else { 3 });
            }
            memory.data_mut(&mut caller)[r].copy_from_slice(payload);
            return Ok(None);
        }

        // op 2: crypto.subtle.digest(hash_id, input)
        if op == 2 {
            let hash_id = c as u8;
            if !(1..=4).contains(&hash_id) {
                return Err(28);
            }
            let data = memory.data(&caller);
            let input_range = check_packed(a, data.len())?;
            // Ring-0 FIPS 180-4 straight from linear memory (`SHA-NI` SHA-256).
            let mut digest = [0u8; 64];
            let out_len = hw_crypto::digest(hash_id, &data[input_range], &mut digest).ok_or(28)?;
            let out_range = check_range(b as usize, out_len, data.len())?;
            memory.data_mut(&mut caller)[out_range].copy_from_slice(&digest[..out_len]);
            return Ok(None);
        }

        // op 3: importKey (symmetric) / op 4: generateKey (symmetric)
        if op == 3 || op == 4 {
            let c_is_int = c.is_finite() && (c - libm::trunc(c)) == 0.0;
            if b < 0
                || b > (MAX_KEY_BYTES as i64) * 8
                || c < 0.0
                || c > 4_294_967_295.0
                || !c_is_int
            {
                return Err(3);
            }
            let flags = c as u32;
            let kind = if (flags >> 16) == 0 {
                5u8
            } else {
                (flags >> 16) as u8
            };
            if (flags >> 16) > 11 || (flags & 0xfe00) != 0 || !(5..=11).contains(&kind) {
                return Err(28);
            }
            if (6..=9).contains(&kind) && !matches!(b, 128 | 192 | 256) {
                return Err(if op == 3 { 30 } else { 3 });
            }
            if kind == 5 && (b == 0 || !(1..=4).contains(&(flags & 255))) {
                return Err(3);
            }
            if kind >= 10 && (op == 4 || (flags & 511) != 0) {
                return Err(28);
            }
            let byte_len = ((b + 7) / 8) as usize;
            let mut key_bytes = vec![0u8; byte_len];
            if op == 3 {
                let data = memory.data(&caller);
                let input_range = check_packed(a, data.len())?;
                if input_range.len() != byte_len {
                    return Err(30);
                }
                key_bytes.copy_from_slice(&data[input_range]);
            } else if byte_len > 0 && !hw_crypto::rdrand_fill(&mut key_bytes) {
                // `RDRAND` unavailable: generate via the host OS CSPRNG.
                let mut filled = 0usize;
                while filled < byte_len {
                    let take = (byte_len - filled).min(65536);
                    let req = HostCallRequest {
                        op: HOST_OP_CRYPTO_RANDOM,
                        arg0: take as u64,
                        ..Default::default()
                    };
                    let (resp, payload) = (host_call)(&req);
                    if resp.status < 0 || payload.len() != take {
                        return Err(3);
                    }
                    key_bytes[filled..filled + take].copy_from_slice(payload);
                    filled += take;
                }
            }
            if (b & 7) != 0 {
                let last = key_bytes.last_mut().ok_or(3)?;
                *last &= 255u8 << (8 - (b & 7));
            }
            return Ok(Some(Arc::new(CryptoKeyHandle {
                bytes: key_bytes,
                hash: (flags & 255) as u8,
                kind,
                extractable: (flags & 256) != 0,
                store_token,
            })));
        }

        // Asymmetric ops (10, 11, 13): cleanly return NotSupportedError (28) if invoked.
        if matches!(op, 10 | 11 | 13) {
            return Err(28);
        }

        // Key-bound ops require a valid CryptoKeyHandle owned by this Store.
        let handle = handle.ok_or(29)?;
        let external = ExternRef::convert_any(&mut caller, handle).map_err(|_| 29)?;
        let key = external
            .data(&caller)
            .map_err(|_| 29)?
            .and_then(|v| v.downcast_ref::<Arc<CryptoKeyHandle>>())
            .ok_or(29)?
            .clone();
        if key.store_token != store_token {
            return Err(29);
        }

        // op 5: exportKey (symmetric raw — 0 VMEXITs!)
        if op == 5 {
            if !key.extractable {
                return Err(29);
            }
            if b < 0 || (b as usize) != key.bytes.len() {
                return Err(3);
            }
            let out_range = check_range(a as usize, b as usize, memory.data_size(&caller))?;
            memory.data_mut(&mut caller)[out_range].copy_from_slice(&key.bytes);
            return Ok(None);
        }

        // op 8 (encrypt/derive) | op 9 (decrypt) for AES-GCM/CBC/CTR/KW & HKDF/PBKDF2
        if op == 8 || op == 9 {
            if a < 0 || b != 48 || c != 0.0 {
                return Err(3);
            }
            let header = a as usize;
            let data_slice = memory.data(&caller);
            let total = data_slice.len();
            let h = check_range(header, 48, total)?;
            let msg_r = read_range_hdr(data_slice, header, total)?;
            let iv_r = read_range_hdr(data_slice, header + 8, total)?;
            let aad_r = read_range_hdr(data_slice, header + 16, total)?;
            let out_r = read_range_hdr(data_slice, header + 24, total)?;
            if out_r.start < h.end && out_r.end > h.start {
                return Err(3);
            }
            // Reject overlapping inputs with output (matching web_crypto_cipher.rs).
            for r in [&msg_r, &iv_r, &aad_r] {
                if !r.is_empty() && r.start < out_r.end && r.end > out_r.start {
                    return Err(3);
                }
            }
            let requested = read_u32_le(data_slice, header + 32)?;
            let param = read_u32_le(data_slice, header + 36)?;
            let expected_kind = read_u32_le(data_slice, header + 40)?;
            let hash_value = read_u32_le(data_slice, header + 44)?;
            if hash_value > 4 {
                return Err(28);
            }
            if expected_kind != u32::from(key.kind) {
                return Err(29);
            }
            let decrypt = op == 9;
            let kind = key.kind;
            if !matches!(kind, 6..=11) || (kind >= 10 && decrypt) {
                return Err(29);
            }
            if kind >= 10 || hw_crypto::features() & F_AES != 0 {
                let mem = memory.data_mut(&mut caller);
                let base = mem.as_mut_ptr();
                // SAFETY: every range was bounds-checked against this memory
                // above, and no input range overlaps `out_r` (nor the header).
                let (msg, iv, aad, out) = unsafe {
                    (
                        core::slice::from_raw_parts(base.add(msg_r.start), msg_r.len()),
                        core::slice::from_raw_parts(base.add(iv_r.start), iv_r.len()),
                        core::slice::from_raw_parts(base.add(aad_r.start), aad_r.len()),
                        core::slice::from_raw_parts_mut(base.add(out_r.start), out_r.len()),
                    )
                };
                let res = ring0_cipher(
                    &key,
                    kind,
                    hash_value as u8,
                    decrypt,
                    param,
                    requested,
                    msg,
                    iv,
                    aad,
                    out,
                );
                let mem = memory.data_mut(&mut caller);
                return match res {
                    Ok(n) => {
                        mem[header + 32..header + 36].copy_from_slice(&(n as u32).to_le_bytes());
                        Ok(None)
                    }
                    Err(code) => {
                        mem[out_r].fill(0);
                        Err(code)
                    }
                };
            }

            // No AES-NI: pack [key || iv || aad || message] for the host RPC.
            let total_in = key
                .bytes
                .len()
                .checked_add(iv_r.len())
                .and_then(|n| n.checked_add(aad_r.len()))
                .and_then(|n| n.checked_add(msg_r.len()))
                .ok_or(3)?;
            let mut req_buf = Vec::with_capacity(total_in);
            req_buf.extend_from_slice(&key.bytes);
            req_buf.extend_from_slice(&data_slice[iv_r.clone()]);
            req_buf.extend_from_slice(&data_slice[aad_r.clone()]);
            req_buf.extend_from_slice(&data_slice[msg_r.clone()]);

            let req = HostCallRequest {
                op: HOST_OP_CRYPTO_CIPHER,
                arg0: u64::from(key.kind)
                    | (u64::from(hash_value as u8) << 8)
                    | (u64::from(u8::from(decrypt)) << 16)
                    | (u64::from(param) << 32),
                arg1: (key.bytes.len() as u64) | ((iv_r.len() as u64) << 32),
                arg2: (aad_r.len() as u64) | (u64::from(requested) << 32),
                req_gpa: if req_buf.is_empty() {
                    0
                } else {
                    req_buf.as_ptr() as u64
                },
                req_len: req_buf.len() as u32,
                ..Default::default()
            };
            let (resp, payload) = (host_call)(&req);
            // Zeroize transient key copy in req_buf immediately.
            for byte in &mut req_buf[..key.bytes.len()] {
                unsafe { core::ptr::write_volatile(byte, 0) };
            }
            if resp.status < 0 || payload.len() > out_r.len() {
                memory.data_mut(&mut caller)[out_r].fill(0);
                return Err(if resp.status < 0 { -resp.status } else { 3 });
            }
            let res_len = payload.len();
            let mem_mut = memory.data_mut(&mut caller);
            mem_mut[out_r.start..out_r.start + res_len].copy_from_slice(payload);
            mem_mut[header + 32..header + 36].copy_from_slice(&(res_len as u32).to_le_bytes());
            return Ok(None);
        }

        // op 6 (sign) / op 7 (verify) for HMAC (`kind == 5`)
        if key.kind != 5 {
            return Err(29);
        }
        let data = memory.data(&caller);
        let input_range = check_packed(a, data.len())?;
        if op == 6 {
            let mut sig = [0u8; 64];
            let n = hw_crypto::hmac_sign(key.hash, &key.bytes, &data[input_range], &mut sig)
                .ok_or(28)?;
            let out_r = check_range(b as usize, n + 4, data.len())?;
            let dst = &mut memory.data_mut(&mut caller)[out_r];
            dst[..4].copy_from_slice(&(n as u32).to_le_bytes());
            dst[4..].copy_from_slice(&sig[..n]);
            return Ok(None);
        }
        if op == 7 {
            let c_is_int = c.is_finite() && (c - libm::trunc(c)) == 0.0;
            if c < 0.0 || c > 64.0 || !c_is_int {
                return Err(3);
            }
            let sig_len = c as usize;
            let sig_r = check_range(b as usize, sig_len, data.len())?;
            let out_r = check_range(b as usize, 4, data.len())?;
            let valid =
                hw_crypto::hmac_verify(key.hash, &key.bytes, &data[input_range], &data[sig_r])
                    .ok_or(28)?;
            memory.data_mut(&mut caller)[out_r].copy_from_slice(&u32::from(valid).to_le_bytes());
            return Ok(None);
        }

        Err(28)
    })();

    match outcome {
        Ok(None) => Ok(None),
        Ok(Some(key)) => {
            let ext = ExternRef::new(&mut caller, key)?;
            Ok(Some(AnyRef::convert_extern(&mut caller, ext)?))
        }
        Err(code) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(code)))),
    }
}

/// Ring-0 AES-GCM/CBC/CTR/KW (`kind` 6..=9, `AES-NI` checked by the caller)
/// and HKDF/PBKDF2 derivation (`kind` 10/11), with the host RPC's semantics:
/// KDFs read the salt from the message and the HKDF info from the IV slot.
#[allow(clippy::too_many_arguments)]
fn ring0_cipher(
    key: &CryptoKeyHandle,
    kind: u8,
    hash: u8,
    decrypt: bool,
    param: u32,
    requested: u32,
    msg: &[u8],
    iv: &[u8],
    aad: &[u8],
    out: &mut [u8],
) -> core::result::Result<usize, i32> {
    let k = key.bytes.as_slice();
    match kind {
        6 => hw_crypto::aes_gcm(k, decrypt, msg, iv, aad, param, out),
        7 => hw_crypto::aes_cbc(k, decrypt, msg, iv, out),
        8 => hw_crypto::aes_ctr(k, msg, iv, param, out),
        9 => hw_crypto::aes_kw(k, decrypt, msg, out),
        10 | 11 => {
            // Same error precedence as the host's `crypto_kdf`.
            if kind == 11 && param == 0 {
                return Err(3);
            }
            if hw_crypto::digest_len(hash) == 0 {
                return Err(28);
            }
            let n = requested as usize;
            let dst = out.get_mut(..n).ok_or(3)?;
            if kind == 10 {
                hw_crypto::hkdf(hash, k, msg, iv, dst)?;
            } else {
                hw_crypto::pbkdf2(hash, k, msg, param, dst)?;
            }
            Ok(n)
        }
        _ => Err(29),
    }
}

// ---------------------------------------------------------------------------
// Web Compression (`offscript:compression::{create, process}`)
// ---------------------------------------------------------------------------

const COMP_CHUNK: usize = deflate::CHUNK;

/// Per-store Ring-0 codec budget and the shared 64 KiB output scratch (held
/// only while in-guest streams are live).
#[derive(Default)]
pub struct CompressionState {
    live: Arc<AtomicUsize>,
    scratch: Vec<u8>,
}

impl CompressionState {
    /// Live in-guest codecs (bounded by [`deflate::MAX_GUEST_CODECS`]).
    pub fn live_guest_codecs(&self) -> usize {
        self.live.load(Ordering::Relaxed)
    }
}

enum Backend {
    /// Host `flate2`/`brotli` context stepped over `HC_HOST_CALL`.
    Host {
        ctx_id: u32,
        closed: bool,
        host_call: HostCallFn,
    },
    /// Ring-0 `miniz_oxide` codec counted against the store's budget.
    Guest {
        codec: GuestCodec,
        live: Arc<AtomicUsize>,
    },
}

struct CompressionCtx {
    backend: Backend,
    allocator: Option<Arc<ArrayRefPre>>,
}

impl Drop for CompressionCtx {
    fn drop(&mut self) {
        match &mut self.backend {
            Backend::Host {
                ctx_id,
                closed,
                host_call,
            } => {
                if !*closed {
                    let req = HostCallRequest {
                        op: HOST_OP_COMPRESS_DROP,
                        arg0: u64::from(*ctx_id),
                        ..Default::default()
                    };
                    let _ = (host_call)(&req);
                    *closed = true;
                }
            }
            Backend::Guest { live, .. } => {
                live.fetch_sub(1, Ordering::Relaxed);
            }
        }
    }
}

type CompressionHandle = Arc<SpinMutex<Option<CompressionCtx>>>;

/// Outcome of one `process` step: `(status, bytes_read)` plus the output.
enum StepOutput<'a> {
    Host(&'a [u8]),
    Guest(usize),
}

pub fn link_compression(
    linker: &mut Linker<UnikernelHostState>,
    wanted: &mut impl FnMut(&str, &str) -> bool,
) -> Result<()> {
    if wanted("offscript:compression", "create") {
        linker.func_wrap(
            "offscript:compression",
            "create",
            |mut caller: Caller<'_, UnikernelHostState>,
             format: i32,
             mode: i32|
             -> Result<Option<Rooted<AnyRef>>> {
                if (caller.data().host_cap_flags & HOST_CAP_COMPRESSION) == 0 {
                    return Ok(None);
                }
                if format == -1 {
                    return Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_u32(1))));
                }
                if !(0..=3).contains(&format) || !(0..=1).contains(&mode) {
                    return Ok(None);
                }
                // `deflate`/`deflate-raw`/`gzip` run in Ring 0 while under budget.
                let live = &caller.data().compression.live;
                let backend =
                    if format <= 2 && live.load(Ordering::Relaxed) < deflate::MAX_GUEST_CODECS {
                        live.fetch_add(1, Ordering::Relaxed);
                        Backend::Guest {
                            codec: GuestCodec::new(format as u8, mode == 1),
                            live: live.clone(),
                        }
                    } else {
                        let host_call = caller.data().callbacks.host_call;
                        let req = HostCallRequest {
                            op: HOST_OP_COMPRESS_CREATE,
                            arg0: format as u32 as u64,
                            arg1: mode as u32 as u64,
                            ..Default::default()
                        };
                        let (resp, _) = (host_call)(&req);
                        if resp.status < 0 {
                            return Ok(None);
                        }
                        Backend::Host {
                            ctx_id: resp.out0 as u32,
                            closed: false,
                            host_call,
                        }
                    };
                let ctx = CompressionCtx {
                    backend,
                    allocator: None,
                };
                let handle: CompressionHandle = Arc::new(SpinMutex::new(Some(ctx)));
                let ext = ExternRef::new(&mut caller, handle)?;
                Ok(Some(AnyRef::convert_extern(&mut caller, ext)?))
            },
        )?;
    }

    if wanted("offscript:compression", "process") {
        linker.func_wrap(
            "offscript:compression",
            "process",
            |mut caller: Caller<'_, UnikernelHostState>,
             op: i32,
             handle: Option<Rooted<AnyRef>>,
             bytes: Option<Rooted<AnyRef>>,
             offset: i32,
             length: i32,
             result: i32|
             -> Result<Option<Rooted<AnyRef>>> {
                let Some(handle) = handle else {
                    return Ok(None);
                };
                let external = ExternRef::convert_any(&mut caller, handle)?;
                let handle = external
                    .data(&caller)?
                    .and_then(|d| d.downcast_ref::<CompressionHandle>())
                    .cloned();
                let Some(handle) = handle else {
                    return Ok(None);
                };
                if op == 2 {
                    handle.with(|slot| *slot = None);
                    return Ok(None);
                }
                if !matches!(op, 0 | 1) {
                    return Ok(None);
                }
                let Some(array) = bytes.and_then(|a| a.as_array(&caller).ok().flatten()) else {
                    return Ok(None);
                };
                let size = if length < 0 {
                    (-1_i64 - i64::from(length)) as usize
                } else {
                    length as usize
                };
                if size > COMP_CHUNK {
                    return Ok(None);
                }
                let Some(memory) = caller.get_export("memory").and_then(Extern::into_memory) else {
                    return Ok(None);
                };
                let start = offset as u32 as usize;
                let finish = op == 1;
                let Some((is_guest, host_ctx, cached_alloc)) = handle.with(|slot| {
                    let c = slot.as_ref()?;
                    Some(match &c.backend {
                        Backend::Host {
                            ctx_id, host_call, ..
                        } => (false, Some((*ctx_id, *host_call)), c.allocator.clone()),
                        Backend::Guest { .. } => (true, None, c.allocator.clone()),
                    })
                }) else {
                    return Ok(None);
                };

                // GC byte arrays are copied out; linear-memory chunks are read in place.
                let array_input: Option<Vec<u8>> = if length < 0 {
                    if memory.data_size(&caller) < start.saturating_add(size) {
                        return Ok(None);
                    }
                    None
                } else {
                    Some(array.to_i8_vec_range(&mut caller, start as u32..(start + size) as u32)?)
                };

                let mut scratch = Vec::new();
                let (status_code, bytes_read, out, over) = if is_guest {
                    scratch = core::mem::take(&mut caller.data_mut().compression.scratch);
                    if scratch.len() < COMP_CHUNK {
                        scratch.resize(COMP_CHUNK, 0);
                    }
                    let mem = memory.data(&caller);
                    let input = match &array_input {
                        Some(v) => v.as_slice(),
                        None => &mem[start..start + size],
                    };
                    let stepped = handle.with(|slot| match slot.as_mut().map(|c| &mut c.backend) {
                        Some(Backend::Guest { codec, .. }) => {
                            Some(codec.step(input, &mut scratch[..COMP_CHUNK], finish))
                        }
                        _ => None,
                    });
                    let Some((status, read, written, over)) = stepped else {
                        caller.data_mut().compression.scratch = scratch;
                        return Ok(None);
                    };
                    (status, read as u32, StepOutput::Guest(written), over)
                } else {
                    let Some((ctx_id, host_call)) = host_ctx else {
                        return Ok(None);
                    };
                    // Stage the chunk in a Slot 3 buffer for `HC_HOST_CALL`.
                    let input_buf = match array_input {
                        Some(v) => v,
                        None => memory.data(&caller)[start..start + size].to_vec(),
                    };
                    let req = HostCallRequest {
                        op: HOST_OP_COMPRESS_STEP,
                        arg0: u64::from(ctx_id),
                        arg1: op as u32 as u64,
                        req_gpa: if input_buf.is_empty() {
                            0
                        } else {
                            input_buf.as_ptr() as u64
                        },
                        req_len: input_buf.len() as u32,
                        ..Default::default()
                    };
                    let (resp, out_slice) = (host_call)(&req);
                    // 0 = ok, 1 = more, -1 = error, -2 = deferred error; the host
                    // releases its context on error or a finished flush.
                    let over = resp.status < 0 || (finish && resp.status == 0);
                    (
                        resp.status,
                        resp.out0 as u32,
                        StepOutput::Host(out_slice),
                        over,
                    )
                };

                let mut status_bytes = [0u8; 8];
                status_bytes[..4].copy_from_slice(&bytes_read.to_le_bytes());
                status_bytes[4..].copy_from_slice(&status_code.to_le_bytes());
                memory.write(&mut caller, result as u32 as usize, &status_bytes)?;

                let out_slice: &[u8] = match out {
                    StepOutput::Host(s) => s,
                    StepOutput::Guest(n) => &scratch[..n],
                };
                let output = if out_slice.is_empty() {
                    AnyRef::from_i31(&mut caller, I31::wrapping_u32(0))
                } else {
                    let alloc = match cached_alloc {
                        Some(a) => a,
                        None => {
                            let ty = array.ty(&caller)?;
                            let pre = Arc::new(ArrayRefPre::new(&mut caller, ty));
                            handle.with(|slot| {
                                if let Some(c) = slot.as_mut() {
                                    c.allocator = Some(pre.clone());
                                }
                            });
                            pre
                        }
                    };
                    ArrayRef::new_from_i8_slice(&mut caller, &alloc, out_slice)?.to_anyref()
                };

                if over {
                    handle.with(|slot| {
                        if let Some(CompressionCtx {
                            backend: Backend::Host { closed, .. },
                            ..
                        }) = slot.as_mut()
                        {
                            *closed = true;
                        }
                        *slot = None;
                    });
                }
                if is_guest {
                    // Keep the scratch only while some Ring-0 stream is still live.
                    let state = &mut caller.data_mut().compression;
                    if state.live.load(Ordering::Relaxed) > 0 {
                        state.scratch = scratch;
                    }
                }

                Ok(Some(output))
            },
        )?;
    }

    Ok(())
}
