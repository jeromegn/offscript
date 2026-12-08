//! `node:crypto` host engine: the `offscript:node` `crypto_*` imports.
//!
//! The primitives live in `offscript_crypto_host::node_crypto` (pure Rust,
//! behind the `web-crypto` Cargo feature). Without the feature every call
//! reports `ERR_CRYPTO_UNAVAILABLE`.
//!
//! Imports (each charges `Host::runtime_charge` before it reads guest bytes or
//! allocates output):
//! - `crypto_bind(bytes)`: records the runtime's `ArrayBufferBytes` type, so
//!   output can be allocated before any GC-array input has been seen.
//! - `crypto_call(op, handle, meta, meta_off, meta_len, a, a_off, a_len, b,
//!   b_off, b_len)`: one operation (`OP_*`). `meta`, `a` and `b` are each an
//!   `ArrayBufferBytes` GC array or a `LinearBytes` record, or null when
//!   empty. `meta` is UTF-8: a plain name or decimal, or a JSON array of
//!   parameters (see each `OP_*`). The result is an externref (a new
//!   handle), an `ArrayBufferBytes` array (binary or UTF-8 JSON), `i31(n)`
//!   with `n >= 0` (an integer or boolean), null (void), or `i31(-1)` after
//!   `NodeState::set_last_error("CODE\nmessage")`.
//!
//! Handles (`Hash`, `Hmac`, `Cipher`, `KeyObject` state) are externrefs over
//! `Arc<Mutex<Slot>>`. At most `MAX_CRYPTO_HANDLES` are live per Store; a
//! collection frees the unreachable ones. A digest, a cipher's `final` (or,
//! for AEAD encryption, `getAuthTag` after it) and `OP_RELEASE` free a
//! handle's state and quota at once, so the usual
//! `createHash(..).update(..).digest()` never waits for a collection.
// Without the engine the operation table and limits are unused.
#![cfg_attr(not(feature = "web-crypto"), allow(dead_code))]
use crate::embedding::Host;
use wasmtime::{AnyRef, Caller, I31, Linker, Rooted};

/// Live handles per Store.
pub(crate) const MAX_CRYPTO_HANDLES: usize = 4096;
/// Largest `meta` text.
const MAX_META: usize = 64 << 10;
/// Largest symmetric secret key or encoded key document accepted by host calls.
const MAX_SECRET_KEY_BYTES: usize = 1 << 20;
const MAX_KEY_DOC_BYTES: usize = 1 << 20;

// Operations. `h` = handle, `m` = meta, `a`/`b` = byte inputs.
/// `m` = digest name → hash handle.
pub(crate) const OP_HASH_CREATE: i32 = 1;
/// `h` = hash, `a` = data → null.
pub(crate) const OP_HASH_UPDATE: i32 = 2;
/// `h` = hash → digest bytes; releases the hash.
pub(crate) const OP_HASH_DIGEST: i32 = 3;
/// `h` = hash → a new hash handle with a copy of the running state.
pub(crate) const OP_HASH_COPY: i32 = 4;
/// `m` = digest name, `a` = data → digest bytes.
pub(crate) const OP_HASH_ONESHOT: i32 = 5;
/// `m` = digest name, `a` = key bytes or `h` = secret key → hmac handle.
pub(crate) const OP_HMAC_CREATE: i32 = 6;
/// `h` = hmac, `a` = data → null.
pub(crate) const OP_HMAC_UPDATE: i32 = 7;
/// `h` = hmac → MAC bytes; releases the hmac.
pub(crate) const OP_HMAC_DIGEST: i32 = 8;
/// `m` = decimal size → random bytes.
pub(crate) const OP_RANDOM_BYTES: i32 = 9;
/// `a`, `b` (equal lengths) → `i31(1)` when equal, else `i31(0)`.
pub(crate) const OP_TIMING_SAFE_EQUAL: i32 = 10;
/// `m` = `[iterations, keylen, digest]`, `a` = password, `b` = salt → key.
pub(crate) const OP_PBKDF2: i32 = 11;
/// `m` = `[keylen, N, r, p, maxmem]`, `a` = password, `b` = salt → key.
pub(crate) const OP_SCRYPT: i32 = 12;
/// `m` = `[digest, keylen, saltLength]`, `a` = ikm, `b` = salt ‖ info → key.
pub(crate) const OP_HKDF: i32 = 13;
/// `m` = `[cipher, encrypt, authTagLength|null]`, `a` = key bytes or `h` =
/// secret key, `b` = iv → cipher handle.
pub(crate) const OP_CIPHER_CREATE: i32 = 14;
/// `h` = cipher, `a` = data → output bytes.
pub(crate) const OP_CIPHER_UPDATE: i32 = 15;
/// `h` = cipher → final bytes; releases the cipher unless it is an AEAD
/// encryption (whose tag `OP_CIPHER_GET_AUTH_TAG` then reads and releases).
pub(crate) const OP_CIPHER_FINAL: i32 = 16;
/// `h` = cipher, `a` = additional authenticated data → null.
pub(crate) const OP_CIPHER_SET_AAD: i32 = 17;
/// `h` = cipher, `a` = expected tag → null.
pub(crate) const OP_CIPHER_SET_AUTH_TAG: i32 = 18;
/// `h` = cipher → tag bytes; releases the cipher.
pub(crate) const OP_CIPHER_GET_AUTH_TAG: i32 = 19;
/// `h` = cipher, `m` = `"0"` | `"1"` → null.
pub(crate) const OP_CIPHER_SET_AUTO_PADDING: i32 = 20;
/// `a` = key bytes → secret key handle.
pub(crate) const OP_KEY_SECRET: i32 = 21;
/// `m` = `[format, type|null]`, `a` = document → public key handle; or `h` =
/// key (no `a`) → its public half.
pub(crate) const OP_KEY_PUBLIC: i32 = 22;
/// `m` = `[format, type|null]`, `a` = document → private key handle.
pub(crate) const OP_KEY_PRIVATE: i32 = 23;
/// `h` = key → JSON `{type, asymmetricKeyType, symmetricKeySize, namedCurve,
/// modulusLength, publicExponent}` (absent members are null).
pub(crate) const OP_KEY_INFO: i32 = 24;
/// `h` = key, `m` = `[format, type|null]` → exported bytes (PEM/JWK as UTF-8).
pub(crate) const OP_KEY_EXPORT: i32 = 25;
/// `m` = `[type, modulusLength|null, namedCurve|null, publicExponent|null]` →
/// private key handle (`OP_KEY_PUBLIC` on it gives the public half).
pub(crate) const OP_KEY_GENERATE_PAIR: i32 = 26;
/// `h` = private key, `m` = `[digest|null, padding|null, saltLength|null,
/// dsaEncoding|null]`, `a` = data → signature.
pub(crate) const OP_SIGN: i32 = 27;
/// `h` = key, `m` as `OP_SIGN`, `a` = data, `b` = signature → `i31(0|1)`.
pub(crate) const OP_VERIFY: i32 = 28;
/// `h` = private key, `a` = peer public key as SPKI DER → shared secret.
pub(crate) const OP_DIFFIE_HELLMAN: i32 = 29;
/// `m` = `"hashes"` | `"ciphers"` → JSON array of names.
pub(crate) const OP_LIST: i32 = 30;
/// `h` = any handle → null; frees its state and quota now.
pub(crate) const OP_RELEASE: i32 = 31;
/// `h` = key, `m` = `[padding|null, oaepHash|null]`, `a` = data, `b` = oaepLabel → ciphertext.
pub(crate) const OP_PUBLIC_ENCRYPT: i32 = 32;
/// `h` = private key, `m` = `[padding|null, oaepHash|null]`, `a` = ciphertext, `b` = oaepLabel → plaintext.
pub(crate) const OP_PRIVATE_DECRYPT: i32 = 33;
/// `h` = private key, `m` = `[padding|null]`, `a` = data → ciphertext.
pub(crate) const OP_PRIVATE_ENCRYPT: i32 = 34;
/// `h` = key, `m` = `[padding|null]`, `a` = ciphertext → plaintext.
pub(crate) const OP_PUBLIC_DECRYPT: i32 = 35;
/// `m` = cipher name → JSON `{name, blockSize, ivLength, keyLength, mode}` or null.
pub(crate) const OP_CIPHER_INFO: i32 = 36;
/// `m` = `[algorithm, parallelism, tagLength, memory, passes, nonceLen, secretLen]`,
/// `a` = message, `b` = nonce ‖ secret ‖ associatedData → derived tag bytes.
pub(crate) const OP_ARGON2: i32 = 37;

#[cfg(feature = "web-crypto")]
pub(crate) use enabled::CryptoState;
#[cfg(not(feature = "web-crypto"))]
pub(crate) use disabled::CryptoState;

/// `i31(-1)`, after recording `code\nmessage` as the Store's last error.
fn fail<T: Host>(
    caller: &mut Caller<'_, T>,
    code: &str,
    message: &str,
) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
    let text = format!("{code}\n{message}");
    caller.data_mut().offscript_mut().node_state_mut().set_last_error(text);
    Ok(Some(AnyRef::from_i31(&mut *caller, I31::wrapping_i32(-1))))
}

/// Link the `crypto_bind` and `crypto_call` imports under `offscript:node`.
pub(crate) fn link<T: Host>(linker: &mut Linker<T>) -> wasmtime::Result<()> {
    #[cfg(feature = "web-crypto")]
    use enabled::{bind, call};
    #[cfg(not(feature = "web-crypto"))]
    use disabled::{bind, call};
    linker.func_wrap("offscript:node", "crypto_bind", bind::<T>)?;
    linker.func_wrap("offscript:node", "crypto_call", call::<T>)?;
    Ok(())
}

#[cfg(not(feature = "web-crypto"))]
mod disabled {
    use super::*;

    /// Per-Store crypto state (`NodeState::crypto`); empty without the engine.
    #[derive(Default)]
    pub(crate) struct CryptoState;

    pub(super) fn bind<T: Host>(
        mut caller: Caller<'_, T>,
        _bytes: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<()> {
        caller.data_mut().runtime_charge(0)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn call<T: Host>(
        mut caller: Caller<'_, T>,
        _op: i32,
        _handle: Option<Rooted<AnyRef>>,
        _meta: Option<Rooted<AnyRef>>,
        _meta_off: i32,
        _meta_len: i32,
        _a: Option<Rooted<AnyRef>>,
        _a_off: i32,
        _a_len: i32,
        _b: Option<Rooted<AnyRef>>,
        _b_off: i32,
        _b_len: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        fail(&mut caller, "ERR_CRYPTO_UNAVAILABLE", "node:crypto requires the web-crypto feature")
    }
}

#[cfg(feature = "web-crypto")]
mod enabled {
    use super::*;
    use offscript_crypto_host::node_crypto::{
        self as nc, CipherState, CryptoError, HashState, HmacState, KeyObject, codes,
    };
    use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
    use std::sync::{Arc, Mutex, MutexGuard};
    use wasmtime::{ArrayRef, ArrayRefPre, ExternRef};

    /// Live handles at which collections start; they then run whenever the
    /// live count doubles since the last one.
    const MIN_GC_AT: usize = 64;

    /// Per-Store crypto state (`NodeState::crypto`).
    #[derive(Default)]
    pub(crate) struct CryptoState {
        /// Live handles; each `Slot` decrements it once released or dropped.
        live: Arc<AtomicUsize>,
        /// Live count that triggers the next collection (0: `MIN_GC_AT`).
        gc_at: usize,
        /// The runtime's `ArrayBufferBytes` allocator.
        bytes: Option<ArrayRefPre>,
    }

    enum Object {
        Hash(HashState),
        Hmac(HmacState),
        /// The cipher and whether it encrypts.
        Cipher(CipherState, bool),
        Key(KeyObject),
    }

    /// A handle's state; `None` once released.
    struct Slot {
        object: Option<Object>,
        live: Arc<AtomicUsize>,
    }
    impl Slot {
        fn release(&mut self) -> Option<Object> {
            let object = self.object.take();
            if object.is_some() {
                self.live.fetch_sub(1, Relaxed);
            }
            object
        }
    }
    impl Drop for Slot {
        fn drop(&mut self) {
            if self.object.is_some() {
                self.live.fetch_sub(1, Relaxed);
            }
        }
    }
    type Handle = Arc<Mutex<Slot>>;

    /// A host copy of guest bytes that may be secret; zeroed on drop.
    struct Wiped(Vec<u8>);
    impl Drop for Wiped {
        fn drop(&mut self) {
            self.0.fill(0);
            std::hint::black_box(&self.0);
        }
    }
    impl std::ops::Deref for Wiped {
        type Target = [u8];
        fn deref(&self) -> &[u8] {
            &self.0
        }
    }

    enum Out {
        Void,
        Int(i32),
        Bytes(Vec<u8>),
        /// Bytes zeroed after they are copied to the guest.
        Secret(Vec<u8>),
        New(Object),
    }

    enum Stop {
        Fail(CryptoError),
        Trap(wasmtime::Error),
    }
    impl From<wasmtime::Error> for Stop {
        fn from(error: wasmtime::Error) -> Self {
            Self::Trap(error)
        }
    }
    impl From<CryptoError> for Stop {
        fn from(error: CryptoError) -> Self {
            Self::Fail(error)
        }
    }

    /// A validated input range.
    enum Input {
        Empty,
        /// `ArrayBufferBytes`, `from..end`.
        Gc(Rooted<ArrayRef>, u32, u32),
        /// Runtime memory, absolute `start..end`.
        Linear(wasmtime::Memory, usize, usize),
    }
    impl Input {
        fn len(&self) -> usize {
            match self {
                Self::Empty => 0,
                Self::Gc(_, from, end) => (end - from) as usize,
                Self::Linear(_, start, end) => end - start,
            }
        }
        fn array(&self) -> Option<Rooted<ArrayRef>> {
            match self {
                Self::Gc(array, ..) => Some(*array),
                _ => None,
            }
        }
    }

    /// `length` bytes of `storage` from `offset` (an `ArrayBufferBytes` array
    /// or a `LinearBytes` record). A malformed range is a runtime bug: it traps.
    fn input<T: Host>(
        caller: &mut Caller<'_, T>,
        storage: Option<Rooted<AnyRef>>,
        offset: i32,
        length: i32,
    ) -> wasmtime::Result<Input> {
        wasmtime::ensure!(offset >= 0 && length >= 0, "node:crypto input range");
        let Some(storage) = storage else {
            wasmtime::ensure!(length == 0, "node:crypto input range");
            return Ok(Input::Empty);
        };
        let (from, count) = (offset as u32, length as u32);
        let end = from
            .checked_add(count)
            .ok_or_else(|| wasmtime::format_err!("node:crypto input range"))?;
        if let Some(array) = storage.as_array(&*caller)? {
            wasmtime::ensure!(end <= array.len(&*caller)?, "node:crypto input range");
            return Ok(Input::Gc(array, from, end));
        }
        if count == 0 {
            return Ok(Input::Empty);
        }
        // LinearBytes { address, length, sentinel }: bytes in runtime memory.
        let record = storage
            .unwrap_struct(&*caller)
            .map_err(|_| wasmtime::format_err!("node:crypto input storage"))?;
        let address = record.field(&mut *caller, 0)?.unwrap_i32() as u32 as usize;
        wasmtime::ensure!(
            end <= record.field(&mut *caller, 1)?.unwrap_i32() as u32,
            "node:crypto linear range"
        );
        let memory = caller
            .get_cached_export(export_key!("memory"))
            .and_then(wasmtime::Extern::into_memory)
            .ok_or_else(|| wasmtime::format_err!("missing runtime memory"))?;
        let start = address
            .checked_add(from as usize)
            .ok_or_else(|| wasmtime::format_err!("node:crypto linear range"))?;
        let end = start
            .checked_add(count as usize)
            .ok_or_else(|| wasmtime::format_err!("node:crypto linear range"))?;
        Ok(Input::Linear(memory, start, end))
    }

    /// Run `read` over the input bytes in place (no host copy).
    fn with_input<T: Host, R>(
        caller: &mut Caller<'_, T>,
        input: &Input,
        read: impl FnOnce(&[u8]) -> R,
    ) -> wasmtime::Result<R> {
        caller.data_mut().runtime_charge(input.len())?;
        match input {
            Input::Empty => Ok(read(&[])),
            Input::Gc(array, from, end) => array.with_i8_range(&mut *caller, *from..*end, read),
            Input::Linear(memory, start, end) => {
                let data = memory
                    .data(&*caller)
                    .get(*start..*end)
                    .ok_or_else(|| wasmtime::format_err!("node:crypto linear range"))?;
                Ok(read(data))
            }
        }
    }

    /// A host copy of the input, zeroed when dropped.
    fn copy<T: Host>(caller: &mut Caller<'_, T>, input: &Input) -> wasmtime::Result<Wiped> {
        with_input(caller, input, |bytes| Wiped(bytes.to_vec()))
    }

    fn bad_request() -> CryptoError {
        CryptoError::new(codes::INVALID_ARG_VALUE, "Invalid node:crypto request")
    }

    fn text(meta: &[u8]) -> Result<&str, Stop> {
        std::str::from_utf8(meta).map_err(|_| bad_request().into())
    }

    fn json<D: serde::de::DeserializeOwned>(meta: &[u8]) -> Result<D, Stop> {
        serde_json::from_slice(meta).map_err(|_| bad_request().into())
    }

    fn lock(handle: &Handle) -> MutexGuard<'_, Slot> {
        handle.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn need(handle: Option<&Handle>) -> Result<&Handle, Stop> {
        handle.ok_or_else(|| invalid_state().into())
    }

    fn invalid_state() -> CryptoError {
        CryptoError::new(codes::INVALID_STATE, "Invalid state for operation")
    }

    /// Node's error for a cipher operation after `final` (or on a non-cipher).
    fn cipher_state(op: i32) -> CryptoError {
        let name = match op {
            OP_CIPHER_UPDATE => "update",
            OP_CIPHER_FINAL => "final",
            OP_CIPHER_SET_AAD => "setAAD",
            OP_CIPHER_SET_AUTH_TAG => "setAuthTag",
            OP_CIPHER_GET_AUTH_TAG => "getAuthTag",
            _ => "setAutoPadding",
        };
        CryptoError::new(codes::INVALID_STATE, format!("Invalid state for operation {name}"))
    }

    fn finalized() -> CryptoError {
        CryptoError::new(codes::HASH_FINALIZED, "Digest already called")
    }

    fn not_a_key() -> CryptoError {
        CryptoError::new(codes::INVALID_KEY_OBJECT_TYPE, "Invalid key object")
    }

    fn key(slot: &Slot) -> Result<&KeyObject, Stop> {
        match &slot.object {
            Some(Object::Key(key)) => Ok(key),
            _ => Err(not_a_key().into()),
        }
    }

    /// A secret key handle's bytes.
    fn secret(slot: &Slot) -> Result<&[u8], Stop> {
        key(slot)?.secret_bytes().ok_or_else(|| {
            CryptoError::new(
                codes::INVALID_KEY_OBJECT_TYPE,
                "Invalid key object type, expected secret.",
            )
            .into()
        })
    }

    /// The handle's state, if `handle` is a live crypto externref.
    fn handle<T: Host>(
        caller: &mut Caller<'_, T>,
        handle: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<Option<Handle>> {
        let Some(handle) = handle else { return Ok(None) };
        if handle.is_i31(&*caller)? {
            return Ok(None);
        }
        let external = ExternRef::convert_any(&mut *caller, handle)?;
        Ok(external
            .data(&*caller)?
            .and_then(|data| data.downcast_ref::<Handle>())
            .cloned())
    }

    /// `bytes` as a new `ArrayBufferBytes` array.
    fn bytes<T: Host>(
        caller: &mut Caller<'_, T>,
        bytes: &[u8],
        array: Option<Rooted<ArrayRef>>,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(bytes.len())?;
        let mut allocator = caller.data_mut().offscript_mut().node_state_mut().crypto.bytes.take();
        if allocator.is_none() {
            let ty = match array {
                Some(array) => Some(array.ty(&*caller)?),
                // No GC-array input yet and no crypto_bind: StringBytes is the
                // same canonical `(array (mut i8))` type as ArrayBufferBytes.
                None => caller
                    .get_cached_export(export_key!("func/fs_string_from_ascii_bytes"))
                    .and_then(wasmtime::Extern::into_func)
                    .and_then(|make| {
                        make.ty(&*caller).param(0)?.as_ref()?.heap_type().as_concrete_array().cloned()
                    }),
            };
            if let Some(ty) = ty {
                allocator = Some(ArrayRefPre::new(&mut *caller, ty));
            }
        }
        let allocator = allocator.ok_or_else(|| {
            wasmtime::format_err!("node:crypto has no ArrayBufferBytes type (call crypto_bind first)")
        })?;
        let result = ArrayRef::new_from_i8_slice(&mut *caller, &allocator, bytes);
        caller.data_mut().offscript_mut().node_state_mut().crypto.bytes = Some(allocator);
        Ok(Some(result?.to_anyref()))
    }

    /// A new handle for `object`, within `MAX_CRYPTO_HANDLES`.
    fn new_handle<T: Host>(
        caller: &mut Caller<'_, T>,
        object: Object,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        let state = &mut caller.data_mut().offscript_mut().node_state_mut().crypto;
        let live = state.live.clone();
        let gc_at = state.gc_at.max(MIN_GC_AT);
        // Handle state lives outside the GC heap; its small wrappers alone
        // create little collector pressure, so collect as the count doubles.
        if live.load(Relaxed) >= gc_at {
            caller.gc(None)?;
            let after = live.load(Relaxed);
            let next = after.saturating_mul(2).clamp(MIN_GC_AT, MAX_CRYPTO_HANDLES);
            caller.data_mut().offscript_mut().node_state_mut().crypto.gc_at = next;
        }
        if live
            .try_update(Relaxed, Relaxed, |n| (n < MAX_CRYPTO_HANDLES).then_some(n + 1))
            .is_err()
        {
            drop(object);
            return fail(caller, codes::OPERATION_FAILED, "too many live node:crypto objects");
        }
        let handle: Handle = Arc::new(Mutex::new(Slot { object: Some(object), live }));
        let external = ExternRef::new(&mut *caller, handle)?;
        Ok(Some(AnyRef::convert_extern(&mut *caller, external)?))
    }

    pub(super) fn bind<T: Host>(
        mut caller: Caller<'_, T>,
        bytes: Option<Rooted<AnyRef>>,
    ) -> wasmtime::Result<()> {
        caller.data_mut().runtime_charge(0)?;
        if caller.data_mut().offscript_mut().node_state_mut().crypto.bytes.is_some() {
            return Ok(());
        }
        let Some(array) = bytes.and_then(|bytes| bytes.as_array(&caller).ok().flatten()) else {
            return Ok(());
        };
        let ty = array.ty(&caller)?;
        let allocator = ArrayRefPre::new(&mut caller, ty);
        caller.data_mut().offscript_mut().node_state_mut().crypto.bytes = Some(allocator);
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn call<T: Host>(
        mut caller: Caller<'_, T>,
        op: i32,
        handle: Option<Rooted<AnyRef>>,
        meta: Option<Rooted<AnyRef>>,
        meta_off: i32,
        meta_len: i32,
        a: Option<Rooted<AnyRef>>,
        a_off: i32,
        a_len: i32,
        b: Option<Rooted<AnyRef>>,
        b_off: i32,
        b_len: i32,
    ) -> wasmtime::Result<Option<Rooted<AnyRef>>> {
        caller.data_mut().runtime_charge(0)?;
        let meta = input(&mut caller, meta, meta_off, meta_len)?;
        let a = input(&mut caller, a, a_off, a_len)?;
        let b = input(&mut caller, b, b_off, b_len)?;
        if meta.len() > MAX_META {
            return fail(&mut caller, codes::INVALID_ARG_VALUE, "node:crypto request is too large");
        }
        let meta_bytes = copy(&mut caller, &meta)?;
        let handle = self::handle(&mut caller, handle)?;
        let array = a.array().or_else(|| b.array()).or_else(|| meta.array());
        match dispatch(&mut caller, op, handle.as_ref(), &meta_bytes, &a, &b) {
            Ok(Out::Void) => Ok(None),
            Ok(Out::Int(n)) => Ok(Some(AnyRef::from_i31(&mut caller, I31::wrapping_i32(n)))),
            Ok(Out::Bytes(out)) => bytes(&mut caller, &out, array),
            Ok(Out::Secret(out)) => bytes(&mut caller, &Wiped(out), array),
            Ok(Out::New(object)) => new_handle(&mut caller, object),
            Err(Stop::Fail(error)) => fail(&mut caller, error.code, &error.message),
            Err(Stop::Trap(error)) => Err(error),
        }
    }

    type Done = Result<Out, Stop>;

    fn dispatch<T: Host>(
        caller: &mut Caller<'_, T>,
        op: i32,
        handle: Option<&Handle>,
        meta: &[u8],
        a: &Input,
        b: &Input,
    ) -> Done {
        match op {
            OP_HASH_CREATE => Ok(Out::New(Object::Hash(HashState::new(text(meta)?)?))),
            OP_HASH_UPDATE => {
                let mut slot = lock(need(handle)?);
                let Some(Object::Hash(hash)) = slot.object.as_mut() else {
                    return Err(finalized().into());
                };
                with_input(caller, a, |data| hash.update(data))??;
                Ok(Out::Void)
            }
            OP_HASH_DIGEST => {
                let object = lock(need(handle)?).release();
                let Some(Object::Hash(mut hash)) = object else {
                    return Err(finalized().into());
                };
                Ok(Out::Bytes(hash.digest()?))
            }
            OP_HASH_COPY => {
                let slot = lock(need(handle)?);
                let Some(Object::Hash(hash)) = slot.object.as_ref() else {
                    return Err(finalized().into());
                };
                Ok(Out::New(Object::Hash(hash.copy_state()?)))
            }
            OP_HASH_ONESHOT => {
                let alg = text(meta)?;
                Ok(Out::Bytes(with_input(caller, a, |data| nc::hash(alg, data))??))
            }
            OP_HMAC_CREATE => {
                let alg = text(meta)?;
                let hmac = match handle {
                    Some(handle) => HmacState::new(alg, secret(&lock(handle))?)?,
                    None => HmacState::new(alg, &copy(caller, a)?)?,
                };
                Ok(Out::New(Object::Hmac(hmac)))
            }
            OP_HMAC_UPDATE => {
                let mut slot = lock(need(handle)?);
                let Some(Object::Hmac(hmac)) = slot.object.as_mut() else {
                    return Err(finalized().into());
                };
                with_input(caller, a, |data| hmac.update(data))??;
                Ok(Out::Void)
            }
            OP_HMAC_DIGEST => {
                let object = lock(need(handle)?).release();
                match object {
                    Some(Object::Hmac(mut hmac)) => Ok(Out::Bytes(hmac.digest()?)),
                    // Node returns an empty buffer from a repeated digest.
                    _ => Ok(Out::Bytes(Vec::new())),
                }
            }
            OP_RANDOM_BYTES => {
                let size: usize = text(meta)?.parse().map_err(|_| bad_request())?;
                if size <= nc::MAX_OUTPUT_BYTES {
                    caller.data_mut().runtime_charge(size)?;
                }
                Ok(Out::Bytes(nc::random_bytes(size)?))
            }
            OP_TIMING_SAFE_EQUAL => {
                let right = copy(caller, b)?;
                let equal = with_input(caller, a, |left| nc::timing_safe_equal(left, &right))??;
                Ok(Out::Int(i32::from(equal)))
            }
            OP_PBKDF2 => {
                let (iterations, keylen, digest): (u32, usize, String) = json(meta)?;
                let (password, salt) = (copy(caller, a)?, copy(caller, b)?);
                charge_output(caller, keylen)?;
                if iterations <= nc::PBKDF2_MAX_ITERATIONS {
                    caller.data_mut().runtime_charge((iterations as usize).saturating_mul(64))?;
                }
                Ok(Out::Secret(nc::pbkdf2(&password, &salt, iterations, keylen, &digest)?))
            }
            OP_SCRYPT => {
                let (keylen, n, r, p, maxmem): (usize, u64, u32, u32, u64) = json(meta)?;
                let (password, salt) = (copy(caller, a)?, copy(caller, b)?);
                charge_output(caller, keylen)?;
                if r > 0 && p > 0 && n >= 2 && n.is_power_of_two() {
                    let limit = if maxmem == 0 {
                        nc::SCRYPT_DEFAULT_MAXMEM
                    } else {
                        maxmem
                    }
                    .min(nc::SCRYPT_MAX_MAXMEM);
                    let work = 128u64
                        .saturating_mul(u64::from(r))
                        .saturating_mul(n.saturating_add(u64::from(p)).saturating_add(2));
                    if work <= limit {
                        caller.data_mut().runtime_charge(work as usize)?;
                    }
                }
                Ok(Out::Secret(nc::scrypt(&password, &salt, keylen, n, r, p, maxmem)?))
            }
            OP_HKDF => {
                let (digest, keylen, salt_len): (String, usize, usize) = json(meta)?;
                let (ikm, rest) = (copy(caller, a)?, copy(caller, b)?);
                if salt_len > rest.len() {
                    return Err(bad_request().into());
                }
                let (salt, info) = rest.split_at(salt_len);
                charge_output(caller, keylen)?;
                Ok(Out::Secret(nc::hkdf(&digest, &ikm, salt, info, keylen)?))
            }
            OP_ARGON2 => {
                let (algorithm, parallelism, tag_len, memory, passes, nonce_len, secret_len): (
                    String,
                    u32,
                    usize,
                    u32,
                    u32,
                    usize,
                    usize,
                ) = json(meta)?;
                let (message, rest) = (copy(caller, a)?, copy(caller, b)?);
                let ad_start = nonce_len
                    .checked_add(secret_len)
                    .filter(|&n| n <= rest.len())
                    .ok_or_else(bad_request)?;
                let nonce = &rest[..nonce_len];
                let secret = &rest[nonce_len..ad_start];
                let ad = &rest[ad_start..];
                charge_output(caller, tag_len)?;
                if memory <= nc::ARGON2_MAX_MEMORY_KIB && passes > 0 && passes <= nc::ARGON2_MAX_PASSES {
                    let work = (memory as usize)
                        .saturating_mul(1024)
                        .saturating_mul((passes as usize).min(16));
                    caller.data_mut().runtime_charge(work)?;
                }
                Ok(Out::Secret(nc::argon2(
                    &algorithm,
                    &message,
                    nonce,
                    parallelism,
                    tag_len,
                    memory,
                    passes,
                    secret,
                    ad,
                )?))
            }
            OP_CIPHER_CREATE => {
                let (alg, encrypt, tag_len): (String, bool, Option<usize>) = json(meta)?;
                let iv = copy(caller, b)?;
                let cipher = match handle {
                    Some(handle) => CipherState::new(&alg, secret(&lock(handle))?, &iv, encrypt, tag_len)?,
                    None => CipherState::new(&alg, &copy(caller, a)?, &iv, encrypt, tag_len)?,
                };
                Ok(Out::New(Object::Cipher(cipher, encrypt)))
            }
            OP_CIPHER_UPDATE => {
                if a.len() > nc::MAX_OUTPUT_BYTES {
                    return Err(CryptoError::new(
                        codes::OUT_OF_RANGE,
                        "Cipher input exceeds maximum size",
                    )
                    .into());
                }
                let mut slot = lock(need(handle)?);
                let Some(Object::Cipher(cipher, _)) = slot.object.as_mut() else {
                    return Err(cipher_state(op).into());
                };
                Ok(Out::Bytes(with_input(caller, a, |data| cipher.update(data))??))
            }
            OP_CIPHER_FINAL => {
                let mut slot = lock(need(handle)?);
                let Some(Object::Cipher(cipher, encrypt)) = slot.object.as_mut() else {
                    return Err(cipher_state(op).into());
                };
                let keep = *encrypt && cipher.algorithm().is_aead();
                let result = cipher.finish();
                if !keep || result.is_err() {
                    let object = slot.release();
                    drop(slot);
                    drop(object);
                }
                Ok(Out::Bytes(result?))
            }
            OP_CIPHER_SET_AAD | OP_CIPHER_SET_AUTH_TAG => {
                let data = copy(caller, a)?;
                let mut slot = lock(need(handle)?);
                let Some(Object::Cipher(cipher, _)) = slot.object.as_mut() else {
                    return Err(cipher_state(op).into());
                };
                if op == OP_CIPHER_SET_AAD {
                    cipher.set_aad(&data)?;
                } else {
                    cipher.set_auth_tag(&data)?;
                }
                Ok(Out::Void)
            }
            OP_CIPHER_GET_AUTH_TAG => {
                let mut slot = lock(need(handle)?);
                let Some(Object::Cipher(cipher, _)) = slot.object.as_ref() else {
                    return Err(cipher_state(op).into());
                };
                let tag = cipher.get_auth_tag()?;
                let object = slot.release();
                drop(slot);
                drop(object);
                Ok(Out::Bytes(tag))
            }
            OP_CIPHER_SET_AUTO_PADDING => {
                let auto = text(meta)? != "0";
                let mut slot = lock(need(handle)?);
                let Some(Object::Cipher(cipher, _)) = slot.object.as_mut() else {
                    return Err(cipher_state(op).into());
                };
                cipher.set_auto_padding(auto)?;
                Ok(Out::Void)
            }
            OP_KEY_SECRET => {
                if a.len() > MAX_SECRET_KEY_BYTES {
                    return Err(CryptoError::new(
                        codes::OUT_OF_RANGE,
                        "Secret key exceeds maximum size",
                    )
                    .into());
                }
                Ok(Out::New(Object::Key(KeyObject::from_secret(&copy(caller, a)?))))
            }
            OP_KEY_PUBLIC | OP_KEY_PRIVATE => {
                if let (OP_KEY_PUBLIC, Some(handle), Input::Empty) = (op, handle, a) {
                    let public = key(&lock(handle))?.derive_public()?;
                    return Ok(Out::New(Object::Key(public)));
                }
                if a.len() > MAX_KEY_DOC_BYTES {
                    return Err(CryptoError::new(
                        codes::OUT_OF_RANGE,
                        "Key document exceeds maximum size",
                    )
                    .into());
                }
                let (format, ty): (String, Option<String>) = json(meta)?;
                let document = copy(caller, a)?;
                let key = if op == OP_KEY_PUBLIC {
                    KeyObject::from_public_pem_or_der(&document, &format, ty.as_deref())?
                } else {
                    KeyObject::from_private_pem_or_der(&document, &format, ty.as_deref())?
                };
                Ok(Out::New(Object::Key(key)))
            }
            OP_KEY_INFO => {
                let info = key(&lock(need(handle)?))?.info();
                let value = serde_json::json!({
                    "type": info.kind,
                    "asymmetricKeyType": info.asymmetric_key_type,
                    "symmetricKeySize": info.symmetric_key_size,
                    "namedCurve": info.named_curve,
                    "modulusLength": info.modulus_length,
                    "publicExponent": info.public_exponent,
                });
                Ok(Out::Bytes(serde_json::to_vec(&value).map_err(|_| bad_request())?))
            }
            OP_KEY_EXPORT => {
                let (format, ty): (String, Option<String>) = json(meta)?;
                let exported = key(&lock(need(handle)?))?.export(&format, ty.as_deref())?;
                Ok(Out::Secret(exported))
            }
            OP_KEY_GENERATE_PAIR => {
                let (ty, modulus_length, curve, exponent): (String, Option<u32>, Option<String>, Option<u64>) =
                    json(meta)?;
                let work = match ty.as_str() {
                    "rsa" | "rsa-pss" => (modulus_length.unwrap_or(2048).min(4096) as usize) * 256,
                    _ => 64 << 10,
                };
                caller.data_mut().runtime_charge(work)?;
                let (_, private) = match (ty.as_str(), exponent) {
                    ("rsa" | "rsa-pss", Some(e)) => {
                        nc::generate_rsa_key_pair(modulus_length.unwrap_or(2048), e, ty == "rsa-pss")?
                    }
                    _ => nc::generate_key_pair(&ty, modulus_length, curve.as_deref())?,
                };
                Ok(Out::New(Object::Key(private)))
            }
            OP_SIGN | OP_VERIFY => {
                type Options = (Option<String>, Option<u32>, Option<i32>, Option<String>);
                let (alg, padding, salt, dsa): Options = json(meta)?;
                let signature = if op == OP_VERIFY { Some(copy(caller, b)?) } else { None };
                let slot = lock(need(handle)?);
                let key = key(&slot)?;
                let (alg, dsa) = (alg.as_deref(), dsa.as_deref());
                match signature {
                    None => Ok(Out::Bytes(with_input(caller, a, |data| {
                        nc::sign_data(alg, key, data, padding, salt, dsa)
                    })??)),
                    Some(signature) => {
                        let ok = with_input(caller, a, |data| {
                            nc::verify_data(alg, key, data, &signature, padding, salt, dsa)
                        })??;
                        Ok(Out::Int(i32::from(ok)))
                    }
                }
            }
            OP_DIFFIE_HELLMAN => {
                if a.len() > MAX_KEY_DOC_BYTES {
                    return Err(CryptoError::new(
                        codes::OUT_OF_RANGE,
                        "Key document exceeds maximum size",
                    )
                    .into());
                }
                let document = copy(caller, a)?;
                let public = KeyObject::from_public_pem_or_der(&document, "der", Some("spki"))?;
                let secret = nc::diffie_hellman(key(&lock(need(handle)?))?, &public)?;
                Ok(Out::Secret(secret))
            }
            OP_LIST => {
                let names = match text(meta)? {
                    "hashes" => HashState::supported_hashes(),
                    "ciphers" => nc::CipherAlgorithm::supported_ciphers(),
                    _ => return Err(bad_request().into()),
                };
                Ok(Out::Bytes(serde_json::to_vec(names).map_err(|_| bad_request())?))
            }
            OP_RELEASE => {
                if let Some(handle) = handle {
                    let object = lock(handle).release();
                    drop(object);
                }
                Ok(Out::Void)
            }
            OP_PUBLIC_ENCRYPT | OP_PRIVATE_DECRYPT => {
                let (padding, oaep_hash): (Option<u32>, Option<String>) = json(meta)?;
                let label = if b.len() > 0 { Some(copy(caller, b)?) } else { None };
                let data = copy(caller, a)?;
                let slot = lock(need(handle)?);
                let k = key(&slot)?;
                let label_slice = label.as_deref();
                if op == OP_PUBLIC_ENCRYPT {
                    Ok(Out::Bytes(nc::public_encrypt(k, &data, padding, oaep_hash.as_deref(), label_slice)?))
                } else {
                    Ok(Out::Secret(nc::private_decrypt(k, &data, padding, oaep_hash.as_deref(), label_slice)?))
                }
            }
            OP_PRIVATE_ENCRYPT | OP_PUBLIC_DECRYPT => {
                let (padding,): (Option<u32>,) = json(meta)?;
                let data = copy(caller, a)?;
                let slot = lock(need(handle)?);
                let k = key(&slot)?;
                if op == OP_PRIVATE_ENCRYPT {
                    Ok(Out::Bytes(nc::private_encrypt(k, &data, padding)?))
                } else {
                    Ok(Out::Secret(nc::public_decrypt(k, &data, padding)?))
                }
            }
            OP_CIPHER_INFO => {
                let name = text(meta)?;
                let Some(alg) = nc::CipherAlgorithm::from_name(name) else {
                    return Ok(Out::Void);
                };
                let value = serde_json::json!({
                    "name": alg.name(),
                    "blockSize": alg.block_size(),
                    "ivLength": alg.iv_len(),
                    "keyLength": alg.key_len(),
                    "mode": alg.mode(),
                });
                Ok(Out::Bytes(serde_json::to_vec(&value).map_err(|_| bad_request())?))
            }
            _ => Err(bad_request().into()),
        }
    }

    /// Charge a requested output size the engine will accept.
    fn charge_output<T: Host>(caller: &mut Caller<'_, T>, len: usize) -> wasmtime::Result<()> {
        if len <= nc::MAX_OUTPUT_BYTES {
            caller.data_mut().runtime_charge(len)?;
        }
        Ok(())
    }
}
