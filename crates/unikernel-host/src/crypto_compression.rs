//! `#![no_std]` Web Crypto (`offscript.crypto.host`) and Web Compression
//! (`offscript:compression`) guest bridges over synchronous `HC_HOST_CALL`.
//!
//! - **Web Crypto:** Symmetric `CryptoKey` material lives inside guest-side
//!   `ExternRef`s in Slot 3 and all host crypto RPCs are **stateless**, so keys
//!   survive `L2` snapshot hibernation and restore into brand-new `WarmVm`s!
//! - **Web Compression:** Streams `deflate`, `deflate-raw`, `gzip`, and `brotli`
//!   chunks (`<= 64 KiB`) through host `flate2`/`brotli` with zero codec bloat
//!   in the guest ELF.

use alloc::sync::Arc;
use alloc::vec;
use alloc::vec::Vec;
use core::cell::UnsafeCell;
use core::sync::atomic::{AtomicBool, Ordering};
use offscript_unikernel_abi::{
    HOST_CAP_COMPRESSION, HOST_CAP_CRYPTO, HOST_OP_COMPRESS_CREATE, HOST_OP_COMPRESS_DROP,
    HOST_OP_COMPRESS_STEP, HOST_OP_CRYPTO_CIPHER, HOST_OP_CRYPTO_DIGEST, HOST_OP_CRYPTO_HMAC_SIGN,
    HOST_OP_CRYPTO_HMAC_VERIFY, HOST_OP_CRYPTO_RANDOM, HostCallRequest,
};
use wasmtime::{
    AnyRef, ArrayRef, ArrayRefPre, Caller, Extern, ExternRef, I31, Instance, Linker, Memory,
    Result, Rooted, Store, Val,
};

use crate::UnikernelHostState;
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
            // Copy input to Slot 3 heap buffer because Wasm linear memory lives in the
            // high virtual guard arena (`0xffff_a000_...`), not direct-mapped Slot 3 GPA.
            let input_buf = data[input_range].to_vec();
            let req = HostCallRequest {
                op: HOST_OP_CRYPTO_DIGEST,
                arg0: u64::from(hash_id),
                req_gpa: if input_buf.is_empty() {
                    0
                } else {
                    input_buf.as_ptr() as u64
                },
                req_len: input_buf.len() as u32,
                ..Default::default()
            };
            let (resp, payload) = (host_call)(&req);
            if resp.status < 0 {
                return Err(-resp.status);
            }
            let out_len = payload.len();
            let out_range = check_range(b as usize, out_len, memory.data_size(&caller))?;
            memory.data_mut(&mut caller)[out_range].copy_from_slice(payload);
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
            } else if byte_len > 0 {
                // Generate random symmetric key via host OS CSPRNG.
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

            // Pack [key || iv || aad || message] into a contiguous Slot 3 buffer.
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
            let mut req_buf = Vec::with_capacity(key.bytes.len() + input_range.len());
            req_buf.extend_from_slice(&key.bytes);
            req_buf.extend_from_slice(&data[input_range]);
            let req = HostCallRequest {
                op: HOST_OP_CRYPTO_HMAC_SIGN,
                arg0: u64::from(key.hash),
                arg1: key.bytes.len() as u64,
                req_gpa: req_buf.as_ptr() as u64,
                req_len: req_buf.len() as u32,
                ..Default::default()
            };
            let (resp, payload) = (host_call)(&req);
            for byte in &mut req_buf[..key.bytes.len()] {
                unsafe { core::ptr::write_volatile(byte, 0) };
            }
            if resp.status < 0 {
                return Err(-resp.status);
            }
            let n = payload.len();
            let out_r = check_range(b as usize, n + 4, memory.data_size(&caller))?;
            let dst = &mut memory.data_mut(&mut caller)[out_r];
            dst[..4].copy_from_slice(&(n as u32).to_le_bytes());
            dst[4..].copy_from_slice(payload);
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
            let mut req_buf = Vec::with_capacity(key.bytes.len() + sig_len + input_range.len());
            req_buf.extend_from_slice(&key.bytes);
            req_buf.extend_from_slice(&data[sig_r]);
            req_buf.extend_from_slice(&data[input_range]);
            let req = HostCallRequest {
                op: HOST_OP_CRYPTO_HMAC_VERIFY,
                arg0: u64::from(key.hash),
                arg1: key.bytes.len() as u64,
                arg2: sig_len as u64,
                req_gpa: req_buf.as_ptr() as u64,
                req_len: req_buf.len() as u32,
                ..Default::default()
            };
            let (resp, _) = (host_call)(&req);
            for byte in &mut req_buf[..key.bytes.len()] {
                unsafe { core::ptr::write_volatile(byte, 0) };
            }
            if resp.status < 0 {
                return Err(-resp.status);
            }
            let valid = (resp.out0 != 0) as u32;
            memory.data_mut(&mut caller)[out_r].copy_from_slice(&valid.to_le_bytes());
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

// ---------------------------------------------------------------------------
// Web Compression (`offscript:compression::{create, process}`)
// ---------------------------------------------------------------------------

const COMP_CHUNK: usize = 65536;

struct CompressionCtx {
    ctx_id: u32,
    closed: bool,
    allocator: Option<Arc<ArrayRefPre>>,
    host_call: HostCallFn,
}

impl Drop for CompressionCtx {
    fn drop(&mut self) {
        if !self.closed {
            let req = HostCallRequest {
                op: HOST_OP_COMPRESS_DROP,
                arg0: u64::from(self.ctx_id),
                ..Default::default()
            };
            let _ = (self.host_call)(&req);
            self.closed = true;
        }
    }
}

type CompressionHandle = Arc<SpinMutex<Option<CompressionCtx>>>;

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
                let ctx = CompressionCtx {
                    ctx_id: resp.out0 as u32,
                    closed: false,
                    allocator: None,
                    host_call,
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

                // Copy input chunk into a Slot 3 buffer for `HC_HOST_CALL`.
                let input_buf: Vec<u8> = if length < 0 {
                    let Some(slice) = memory.data(&caller).get(start..start + size) else {
                        return Ok(None);
                    };
                    slice.to_vec()
                } else {
                    array.to_i8_vec_range(&mut caller, start as u32..(start + size) as u32)?
                };

                let (ctx_id, host_call, cached_alloc) = match handle.with(|slot| {
                    let c = slot.as_ref()?;
                    Some((c.ctx_id, c.host_call, c.allocator.clone()))
                }) {
                    Some(t) => t,
                    None => return Ok(None),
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
                let bytes_read = resp.out0 as u32;
                let status_code = resp.status; // 0 = ok, 1 = more, -1 = error, -2 = deferred error

                let mut status_bytes = [0u8; 8];
                status_bytes[..4].copy_from_slice(&bytes_read.to_le_bytes());
                status_bytes[4..].copy_from_slice(&status_code.to_le_bytes());
                memory.write(&mut caller, result as u32 as usize, &status_bytes)?;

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

                // Host automatically releases codec context on error or finished flush.
                if status_code < 0 || (op == 1 && status_code == 0) {
                    handle.with(|slot| {
                        if let Some(c) = slot.as_mut() {
                            c.closed = true;
                        }
                        *slot = None;
                    });
                }

                Ok(Some(output))
            },
        )?;
    }

    Ok(())
}
