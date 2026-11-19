//! Private imports for a Browser runtime. See docs/typed-bindings.md.
mod scalar;
mod text;
use super::data;
use crate::ecmascript::raw;
use anyhow::{Result, ensure};
pub use scalar::{CallingRealm, Null, ScalarList, Undefined, link, link_with_caller};
use sha2::{Digest, Sha256};
use std::{fmt::Write, sync::OnceLock};
use tarnik_ast::{Global, Signature, WasmType as T, WatInstruction as W, WatModule};
pub use text::{TextArgument, TextCall, link_text};

pub const IMPORT_MODULE: &str = "ferroscript:page-host/v1";
pub const MAX_STRING_UNITS: usize = 256;
const TEXT_BYTES: usize = MAX_STRING_UNITS * 2;
const MAX_FIELDS: usize = 8;
const MAX_PARAMS: usize = 8;
/// Eight little-endian scalar slots in a tuple reply.
pub const REPLY_BYTES: usize = MAX_FIELDS * 8;

#[repr(u8)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scalar {
    I32,
    Number,
    Handle,
    Boolean,
    Null,
    Undefined,
    String,
    StringOrNull,
}

impl Scalar {
    fn numeric(self) -> bool {
        matches!(self, Self::Number | Self::Handle | Self::I32)
    }
    fn text(self) -> bool {
        matches!(self, Self::String | Self::StringOrNull)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Binding {
    pub name: &'static str,
    pub params: &'static [Scalar],
    pub results: &'static [Scalar],
}

impl Binding {
    fn handle_i32(&self) -> bool {
        self.params == [Scalar::Handle] && self.results == [Scalar::I32]
    }

    fn accepts_immediate_handle(&self) -> bool {
        self.params == [Scalar::Handle]
            && (config().direct || self.handle_i32())
            && crate::constant_numbers::immediate_integers()
    }
}

#[derive(Default)]
pub(crate) struct Config {
    bindings: &'static [Binding],
    pub installer: &'static str,
    pub key: String,
    direct: bool,
    realm_ops: &'static [&'static str],
    text_ops: &'static [&'static str],
    names: &'static [&'static str],
}
static CONFIG: OnceLock<Config> = OnceLock::new();
pub(crate) fn config() -> &'static Config {
    CONFIG.get_or_init(Config::default)
}

/// Configure before compiling, loading or preparing any Browser runtime in
/// this process. Repeating the same registration is harmless.
pub fn configure(bindings: &'static [Binding], installer: &'static str) -> Result<()> {
    configure_abi(bindings, installer, false, &[], &[], &[])
}

/// Configure direct scalar results, borrowed flat strings and optional realm
/// parameters. Use the same declaration in compiler and embedding processes.
pub fn configure_direct(
    bindings: &'static [Binding],
    installer: &'static str,
    realm_ops: &'static [&'static str],
) -> Result<()> {
    configure_abi(bindings, installer, true, realm_ops, &[], &[])
}

/// Select packed short-text imports by name. Canonical names are indexed in declaration order.
pub fn configure_text(
    bindings: &'static [Binding],
    installer: &'static str,
    realm_ops: &'static [&'static str],
    text_ops: &'static [&'static str],
    names: &'static [&'static str],
) -> Result<()> {
    configure_abi(bindings, installer, true, realm_ops, text_ops, names)
}

fn configure_abi(
    bindings: &'static [Binding],
    installer: &'static str,
    direct: bool,
    realm_ops: &'static [&'static str],
    text_ops: &'static [&'static str],
    names: &'static [&'static str],
) -> Result<()> {
    ensure!(
        names.len() <= 64 && (!text_ops.is_empty() || names.is_empty()),
        "invalid page name table"
    );
    for (i, name) in names.iter().enumerate() {
        ensure!(
            name.encode_utf16().count() <= MAX_STRING_UNITS && !names[..i].contains(name),
            "invalid or duplicate page name"
        );
    }
    for (i, name) in text_ops.iter().enumerate() {
        let op = bindings.iter().find(|op| op.name == *name);
        ensure!(
            op.is_some_and(|b| b.params.first() == Some(&Scalar::Handle)
                && b.params[1..].iter().all(|v| v.text())
                && (b.results.is_empty() || b.results.iter().any(|v| v.text()))
                && (b.params.len() > 1 || b.results.iter().any(|v| v.text())))
                && !text_ops[..i].contains(name),
            "invalid text operation {name}"
        );
    }
    let direct = direct && !bindings.is_empty();
    for (i, name) in realm_ops.iter().enumerate() {
        ensure!(
            bindings.iter().any(|b| b.name == *name) && !realm_ops[..i].contains(name),
            "invalid realm-aware page operation {name}"
        );
    }
    ensure!(
        bindings.is_empty() == installer.is_empty(),
        "typed declarations and installer must be supplied together"
    );
    for (i, op) in bindings.iter().enumerate() {
        ensure!(
            !op.name.is_empty()
                && op
                    .name
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b'_'),
            "invalid page operation name"
        );
        ensure!(
            !bindings[..i].iter().any(|other| other.name == op.name),
            "duplicate page operation {}",
            op.name
        );
        ensure!(
            op.params.len() <= MAX_PARAMS && op.results.len() <= MAX_FIELDS,
            "page binding {} exceeds fixed ABI limits",
            op.name
        );
        ensure!(
            op.results.len() < 2
                || op.results.iter().filter(|r| r.text()).count()
                    <= usize::from(text_ops.contains(&op.name)),
            "a packed text tuple accepts one string field, other tuples require scalars"
        );
    }
    let current = CONFIG.get_or_init(|| {
        let mut hash = Sha256::new();
        hash.update(b"ferroscript:page-host/v1\0");
        if direct {
            hash.update(b"direct-v2\0");
        }
        if !text_ops.is_empty() {
            hash.update(b"packed-text-v5\0");
            hash.update([names.len() as u8]);
            for name in names {
                hash.update((name.len() as u64).to_le_bytes());
                hash.update(name);
            }
        }
        for op in bindings {
            if !text_ops.is_empty() {
                hash.update([text_ops.contains(&op.name) as u8]);
            }
            if direct {
                hash.update([realm_ops.contains(&op.name) as u8]);
            }
            hash.update((op.name.len() as u64).to_le_bytes());
            hash.update(op.name);
            for list in [op.params, op.results] {
                hash.update([list.len() as u8]);
                for field in list {
                    hash.update([*field as u8]);
                }
            }
        }
        hash.update(installer);
        let key = if bindings.is_empty() {
            String::new()
        } else {
            format!("-typed{:x}", hash.finalize())
        };
        Config {
            bindings,
            installer,
            key,
            direct,
            realm_ops,
            text_ops,
            names,
        }
    });
    ensure!(
        current.bindings == bindings
            && current.installer == installer
            && current.direct == direct
            && current.names == names
            && bindings
                .iter()
                .all(|b| current.text_ops.contains(&b.name) == text_ops.contains(&b.name))
            && bindings
                .iter()
                .all(|b| current.realm_ops.contains(&b.name) == realm_ops.contains(&b.name)),
        "Browser typed bindings already fixed for this process"
    );
    Ok(())
}

pub(crate) fn cache_key(variant: crate::units::Variant) -> &'static [u8] {
    if variant == crate::units::Variant::Browser {
        config().key.as_bytes()
    } else {
        &[]
    }
}

pub(crate) fn resolve(identifier: &str) -> Option<jawsm::PreludeCall> {
    let name = identifier.strip_prefix("__pageHost_")?;
    let (op, field) = name
        .split_once('$')
        .map_or((name, None), |(op, field)| (op, Some(field)));
    let (i, binding) = config()
        .bindings
        .iter()
        .enumerate()
        .find(|(_, b)| b.name == op)?;
    let slot: Option<usize> = match field {
        Some(f) => Some(f.parse().ok()?),
        None => None,
    };
    let (mut target, operands, numeric_result) = match slot {
        Some(slot) => {
            if binding.results.len() < 2 || slot >= binding.results.len() {
                return None;
            }
            (
                format!("$bp_typed_read_{i}_{slot}"),
                vec![],
                binding.results[slot].numeric(),
            )
        }
        None => (
            format!("$bp_typed_call_{i}"),
            binding
                .params
                .iter()
                .map(|&t| {
                    if t == Scalar::Handle
                        && config().direct
                        && crate::constant_numbers::immediate_integers()
                    {
                        jawsm::PreludeOperand::Handle
                    } else if t.numeric() {
                        jawsm::PreludeOperand::Number
                    } else {
                        jawsm::PreludeOperand::Value
                    }
                })
                .collect(),
            matches!(binding.results,[t] if t.numeric()),
        ),
    };
    if field.is_none()
        && config().direct
        && binding.accepts_immediate_handle()
        && binding.handle_i32()
        && !config().realm_ops.contains(&binding.name)
    {
        target = format!("$bp_typed_import_{i}");
    }
    let direct_field = slot
        .filter(|_| config().direct)
        .map(|idx| binding.results[idx]);
    Some(jawsm::PreludeCall {
        target,
        operands,
        direct_field: direct_field.is_some(),
        numeric_result,
        bool_field: direct_field == Some(Scalar::Boolean),
        i32_result: match field {
            Some(_) => direct_field == Some(Scalar::I32),
            None => binding.results == [Scalar::I32],
        },
        handle_import: (field.is_none() && !config().direct && binding.accepts_immediate_handle())
            .then(|| format!("$bp_typed_import_{i}")),
    })
}

/// Access one result block for the duration of a host import. Reacquire it
/// after re-entry or memory growth. The host publishes the whole reply last.
pub struct Reply<'a>(&'a mut [u8]);
impl<'a> Reply<'a> {
    pub fn at(memory: &'a mut [u8], ptr: i32) -> Option<Self> {
        Some(Self(
            memory
                .get_mut(ptr as u32 as usize..)?
                .get_mut(..REPLY_BYTES)?,
        ))
    }
    pub fn i32(&mut self, slot: usize, value: i32) {
        self.slot(slot)[..4].copy_from_slice(&value.to_le_bytes());
    }
    pub fn handle(&mut self, slot: usize, value: u64) {
        self.slot(slot).copy_from_slice(&value.to_le_bytes());
    }
    pub fn number(&mut self, slot: usize, value: f64) {
        self.slot(slot).copy_from_slice(&value.to_le_bytes());
    }
    pub fn boolean(&mut self, slot: usize, value: bool) {
        self.i32(slot, i32::from(value));
    }
    fn slot(&mut self, slot: usize) -> &mut [u8] {
        assert!(slot < MAX_FIELDS);
        &mut self.0[slot * 8..slot * 8 + 8]
    }
}
/// Throw into the calling script. Propagate the returned Wasmtime error
/// unchanged so the Store keeps the original pending JavaScript exception.
#[cold]
pub fn throw_error<T: 'static, R>(
    caller: &mut wasmtime::Caller<'_, T>,
    name: &str,
    message: &str,
) -> wasmtime::Result<R> {
    let runtime = caller.ferroscript_instance();
    let mut scope = wasmtime::RootScope::new(caller);
    let throw = runtime
        .get_func(&mut scope, "page_host_throw")
        .ok_or_else(|| wasmtime::format_err!("missing Browser host exception entry"))?;
    let bytes = throw
        .ty(&scope)
        .param(2)
        .unwrap()
        .unwrap_ref()
        .heap_type()
        .unwrap_concrete_array()
        .clone();
    let pre = wasmtime::ArrayRefPre::new(&mut scope, bytes);
    let kind = match name {
        "TypeError" => 1,
        "RangeError" => 2,
        "ReferenceError" => 3,
        "SyntaxError" => 4,
        "EvalError" => 5,
        "URIError" => 6,
        "Error" => 7,
        _ => 8,
    };
    let custom = if kind == 8 {
        Some(wasmtime::ArrayRef::new_from_i8_slice(&mut scope, &pre, name.as_bytes())?.to_anyref())
    } else {
        None
    };
    let message = wasmtime::ArrayRef::new_from_i8_slice(&mut scope, &pre, message.as_bytes())?;
    throw.call(
        &mut scope,
        &[
            wasmtime::Val::I32(kind),
            wasmtime::Val::AnyRef(custom),
            wasmtime::Val::AnyRef(Some(message.to_anyref())),
        ],
        &mut [],
    )?;
    wasmtime::bail!("page_host_throw returned")
}

/// The result of an import whose single JS result is String or StringOrNull.
/// None represents JS null. The host transfers immutable array contents.
pub type TextResult = Option<wasmtime::Rooted<wasmtime::AnyRef>>;

/// Allocators for the two packed array types of this runtime Store. Build
/// once at instantiation and share among its string-producing operations.
pub struct Strings {
    bytes: wasmtime::ArrayRefPre,
    units: wasmtime::ArrayRefPre,
}

impl Strings {
    pub fn new<T: 'static>(
        store: &mut impl wasmtime::AsContextMut<Data = T>,
        runtime: wasmtime::Instance,
    ) -> wasmtime::Result<Self> {
        let sig = runtime
            .get_func(&mut *store, "page_host_string_types")
            .ok_or_else(|| wasmtime::format_err!("runtime has no string result bindings"))?
            .ty(&*store);
        let mut allocator = |idx| {
            wasmtime::ArrayRefPre::new(
                &mut *store,
                sig.param(idx)
                    .unwrap()
                    .unwrap_ref()
                    .heap_type()
                    .unwrap_concrete_array()
                    .clone(),
            )
        };
        Ok(Self {
            bytes: allocator(0),
            units: allocator(1),
        })
    }
    /// Copy directly into the final Latin-1 backing array.
    pub fn latin1(
        &self,
        mut store: impl wasmtime::AsContextMut,
        bytes: &[u8],
    ) -> wasmtime::Result<TextResult> {
        if bytes.len() > MAX_STRING_UNITS {
            return Ok(Self::oversized(&mut store));
        }
        Ok(Some(
            wasmtime::ArrayRef::new_from_i8_slice(store, &self.bytes, bytes)?.to_anyref(),
        ))
    }
    /// Copy packed little-endian UTF-16, including unpaired surrogates.
    pub fn utf16_le(
        &self,
        mut store: impl wasmtime::AsContextMut,
        bytes: &[u8],
    ) -> wasmtime::Result<TextResult> {
        wasmtime::ensure!(bytes.len() % 2 == 0, "incomplete UTF-16 unit");
        if bytes.len() > TEXT_BYTES {
            return Ok(Self::oversized(&mut store));
        }
        let array = wasmtime::ArrayRef::new_from_i16_le_slice(store, &self.units, bytes)?;
        Ok(Some(array.to_anyref()))
    }
    /// Create one immutable, Store-owned JS string to reuse as a reply.
    /// Keep the owned root with the host data and drop it on cache eviction.
    pub fn cache(
        &self,
        mut store: impl wasmtime::AsContextMut,
        runtime: wasmtime::Instance,
        text: ShortText<'_>,
    ) -> wasmtime::Result<wasmtime::OwnedRooted<wasmtime::AnyRef>> {
        let mut scope = wasmtime::RootScope::new(&mut store);
        let backing = match text {
            ShortText::Latin1(bytes) => self.latin1(&mut scope, bytes)?,
            ShortText::Utf16Le(bytes) => self.utf16_le(&mut scope, bytes)?,
            ShortText::Null => wasmtime::bail!("expected a string to cache"),
        };
        let wrap =
            runtime.get_typed_func::<TextResult, TextResult>(&mut scope, "page_host_wrap_text")?;
        let string = wrap
            .call(&mut scope, backing)?
            .ok_or_else(|| wasmtime::format_err!("missing wrapped string"))?;
        string.to_owned_rooted(&mut scope)
    }
    fn oversized(store: impl wasmtime::AsContextMut) -> TextResult {
        Some(wasmtime::AnyRef::from_i31(
            store,
            wasmtime::I31::wrapping_i32(0),
        ))
    }
}

/// Borrow the little-endian code units provided to a string argument. A
/// nullable argument uses length -1. Drop this borrow before calling Wasm.
pub fn string_units(
    memory: &[u8],
    ptr: i32,
    len: i32,
) -> Option<impl ExactSizeIterator<Item = u16> + '_> {
    let len = usize::try_from(len)
        .ok()
        .filter(|len| *len <= MAX_STRING_UNITS)?;
    let data = if len == 0 {
        &[]
    } else {
        memory.get(ptr as u32 as usize..)?.get(..2 * len)?
    };
    Some(
        data.chunks_exact(2)
            .map(|b| u16::from_le_bytes([b[0], b[1]])),
    )
}

/// Borrowed encodings of a short guest string.
pub enum ShortText<'a> {
    Null,
    Latin1(&'a [u8]),
    Utf16Le(&'a [u8]),
}
impl ShortText<'_> {
    /// Compare to an ASCII attribute name without allocating or transcoding.
    pub fn eq_ascii(&self, name: &[u8]) -> bool {
        match self {
            Self::Null => false,
            Self::Latin1(bytes) => *bytes == name,
            Self::Utf16Le(bytes) => {
                bytes.len() == 2 * name.len()
                    && bytes.chunks_exact(2).zip(name).all(|(u, &b)| u == [b, 0])
            }
        }
    }
    pub fn len_units(&self) -> Option<usize> {
        match self {
            Self::Null => None,
            Self::Latin1(b) => Some(b.len()),
            Self::Utf16Le(b) => Some(b.len() / 2),
        }
    }
}

/// Borrow one direct-ABI input for the duration of read. The Store is
/// unavailable to the callback, so collection and growth cannot move bytes.
pub fn with_string<R>(
    mut store: impl wasmtime::AsContextMut,
    memory: wasmtime::Memory,
    array: Option<wasmtime::Rooted<wasmtime::ArrayRef>>,
    offset: i32,
    descriptor: i32,
    read: impl FnOnce(ShortText<'_>) -> R,
) -> wasmtime::Result<R> {
    if descriptor == -1 {
        return Ok(read(ShortText::Null));
    }
    let len = descriptor as u32 & !(1 << 30);
    wasmtime::ensure!(
        len <= MAX_STRING_UNITS as u32,
        "invalid short string length"
    );
    if len == 0 {
        return Ok(read(ShortText::Latin1(&[])));
    }
    let start = offset as u32;
    if let Some(array) = array {
        let end = start
            .checked_add(len)
            .ok_or_else(|| wasmtime::format_err!("string range overflow"))?;
        if descriptor & (1 << 30) != 0 {
            array.with_i8_range(&mut store, start..end, |b| read(ShortText::Latin1(b)))
        } else {
            array.with_i16_le_range(&mut store, start..end, |b| read(ShortText::Utf16Le(b)))
        }
    } else {
        let data = memory.data(&store);
        let bytes = data
            .get(start as usize..)
            .and_then(|b| b.get(..2 * len as usize))
            .ok_or_else(|| wasmtime::format_err!("string outside linear memory"))?;
        Ok(read(ShortText::Utf16Le(bytes)))
    }
}

/// Link a (Handle) -> I32 operation. Return Some from the callerless path
/// to complete the call. Return None before performing an operation that
/// requires the calling Store, realm, an exception, or re-entry.
pub fn link_handle_i32<T: 'static>(
    linker: &mut wasmtime::Linker<T>,
    name: &str,
    fast: impl Fn(i64) -> Option<i32> + Send + Sync + 'static,
    slow: impl Fn(wasmtime::Caller<'_, T>, i64) -> wasmtime::Result<i32> + Send + Sync + 'static,
) -> wasmtime::Result<()> {
    wasmtime::ensure!(
        config()
            .bindings
            .iter()
            .any(|b| b.name == name && b.handle_i32()),
        "expected a declared (Handle) -> I32 operation"
    );
    linker.ferroscript_scalar_i64_i32(IMPORT_MODULE, name, fast, slow)?;
    Ok(())
}

/// Query the realm of the currently executing installer function. Hosts that
/// already hold the runtime Instance may use embedding::current_realm_id.
pub fn calling_realm<T: 'static>(
    caller: &mut wasmtime::Caller<'_, T>,
) -> Result<crate::embedding::RealmId> {
    use anyhow::Context;
    if let Some(realm) = caller.ferroscript_page_realm_id() {
        return Ok(realm);
    }
    let realm = caller
        .get_export("global/fs_realm")
        .and_then(|e| e.into_global())
        .context("missing Browser realm")?;
    let first = caller
        .get_export("global/fs_first_realm_host_id")
        .and_then(|e| e.into_global())
        .context("missing Browser root realm")?;
    crate::embedding::realm_id_from_globals(caller, realm, first)
}

fn scratch() -> &'static str {
    "global.get $bp_typed_scratch"
}

/// The legacy staging allocation has already been aligned. Append one block
/// sized by the largest declared signature. No pool, growth or per-call push.
pub(super) fn install(m: &mut WatModule, legacy_bytes: i32) -> (i32, String) {
    let bindings = config().bindings;
    if bindings.is_empty() {
        return (0, String::new());
    }
    install_realm_key(m);
    let tuple_bytes = if !config().direct && bindings.iter().any(|op| op.results.len() > 1) {
        REPLY_BYTES
    } else {
        0
    };
    let text_args = bindings
        .iter()
        .map(|b| b.params.iter().filter(|t| t.text()).count())
        .max()
        .unwrap();
    let extra = tuple_bytes + text_args * TEXT_BYTES;
    let mut init = String::new();
    if extra > 0 {
        m.globals.insert(
            "$bp_typed_scratch".into(),
            Global {
                name: "$bp_typed_scratch".into(),
                ty: T::I32,
                mutable: true,
                init: vec![W::i32_const(0)],
            },
        );
        init = format!(
            "global.get $br_memory i32.const {legacy_bytes} i32.add global.set $bp_typed_scratch"
        );
    }
    let message = "Invalid page host value";
    let msg = data(m, message);
    let k = data(m, "TypeError");
    raw(
        m,
        "bp_typed_invalid",
        &[],
        None,
        &[],
        &format!(
            "i32.const {k} i32.const {msg} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException",
            message.len()
        ),
    );
    raw(
        m,
        "bp_typed_number",
        &[("$v", T::Anyref)],
        Some(T::F64),
        &[],
        "local.get $v ref.test (ref $Number) i32.eqz if call $bp_typed_invalid end
         local.get $v ref.cast (ref $Number) struct.get $Number $value",
    );
    if bindings.iter().any(|b| {
        b.accepts_immediate_handle()
            || (config().direct
                && crate::constant_numbers::immediate_integers()
                && b.params.contains(&Scalar::Handle))
    }) {
        raw(
            m,
            "bp_typed_float_handle",
            &[("$n", T::F64)],
            Some(T::I64),
            &[("$handle", T::I64)],
            &checked_handle("local.get $n"),
        );
        raw(
            m,
            "bp_typed_wide_handle",
            &[("$v", T::Anyref)],
            Some(T::I64),
            &[("$n", T::F64), ("$handle", T::I64)],
            &format!(
                "local.get $v call $bp_typed_number local.set $n {}",
                checked_handle("local.get $n")
            ),
        );
    }
    install_text(m);
    install_errors(m);
    m.add_export("page_host_throw", "func", "$bp_typed_error");
    if bindings
        .iter()
        .any(|op| op.results.iter().any(|t| t.text()))
    {
        // Signature metadata for the host's allocators, once per Store.
        raw(
            m,
            "bp_typed_string_types",
            &[
                ("$b", T::r#ref("$StringBytes")),
                ("$u", T::r#ref("$StringChars")),
            ],
            None,
            &[],
            "",
        );
        m.add_export("page_host_string_types", "func", "$bp_typed_string_types");
        raw(m,"bp_typed_wrap_text",&[("$v",T::Anyref)],Some(T::Anyref),&[],&format!("
            local.get $v ref.test (ref $String) if
              local.get $v ref.cast (ref $String) struct.get $String $length call $bp_typed_length drop local.get $v return end
            local.get $v ref.test (ref i31) if i32.const {} call $bp_typed_length drop end
            local.get $v ref.test (ref $StringBytes) local.get $v ref.test (ref $StringChars) i32.or i32.eqz
            if call $bp_typed_invalid end
            local.get $v local.get $v ref.cast (ref array) array.len call $bp_typed_length i32.const 0 call $fs_string_wrap", MAX_STRING_UNITS + 1));
        m.add_export("page_host_wrap_text", "func", "$bp_typed_wrap_text");
    }
    if !config().text_ops.is_empty() {
        text::install_helpers(m);
    }
    for (i, binding) in bindings.iter().enumerate() {
        install_op(m, i, binding, tuple_bytes);
    }
    (extra as i32, init)
}

fn install_text(m: &mut WatModule) {
    let range = data(m, "RangeError");
    let msg = "Page host text exceeds 256 UTF-16 units";
    let text = data(m, msg);
    raw(
        m,
        "bp_typed_length",
        &[("$n", T::I32)],
        Some(T::I32),
        &[],
        &format!(
            "local.get $n i32.const {MAX_STRING_UNITS} i32.gt_u if i32.const {range} i32.const {text} i32.const {} call $new_static_string call $ToString call $create_error throw $JSException end local.get $n",
            msg.len()
        ),
    );
    // Walk ropes by leaf so a call never flattens a second copy. Runtime
    // strings bound rope depth. The outer check bounds the total leaf bytes.
    let leaf = |array: &str| {
        format!("
        block $done loop $copy local.get $i local.get $n i32.ge_u br_if $done
          local.get $p local.get $i i32.const 1 i32.shl i32.add
          local.get $d ref.cast (ref {array}) local.get $from local.get $i i32.add array.get_u {array} i32.store16
          local.get $i i32.const 1 i32.add local.set $i br $copy end end")
    };
    raw(m,"bp_typed_copy",&[("$s",T::Anyref),("$p",T::I32)],None,
        &[("$d",T::Anyref),("$r",T::r#ref("$StringRope")),("$i",T::I32),("$n",T::I32),("$from",T::I32)],&format!("
        local.get $s ref.test (ref $StaticString) if
          local.get $s ref.cast (ref $StaticString) struct.get $StaticString $length local.tee $n
          if local.get $p local.get $s ref.cast (ref $StaticString) struct.get $StaticString $offset
             local.get $n i32.const 1 i32.shl memory.copy end return end
        local.get $s ref.cast (ref $String) struct.get $String $data local.tee $d ref.test (ref $StringRope) if
          local.get $d ref.cast (ref $StringRope) local.set $r
          local.get $r struct.get $StringRope $left local.get $p call $bp_typed_copy
          local.get $r struct.get $StringRope $right local.get $p
          local.get $r struct.get $StringRope $left call $fs_regex_string_length i32.const 1 i32.shl i32.add call $bp_typed_copy return end
        local.get $s ref.cast (ref $String) struct.get $String $length local.set $n
        local.get $s ref.cast (ref $String) struct.get $String $info i32.const 536870911 i32.and local.set $from
        local.get $d ref.test (ref $StringBytes) if {} else {} end", leaf("$StringBytes"), leaf("$StringChars")));
}

fn install_errors(m: &mut WatModule) {
    let name = data(m, "name");
    let mut select = String::new();
    for (i, prefix) in ["type", "range", "reference", "syntax", "eval", "uri"]
        .iter()
        .enumerate()
    {
        write!(select, "local.get $status i32.const {} i32.eq if global.get $fs_{prefix}_error_prototype local.set $proto end ", i+1).unwrap();
    }
    raw(m,"bp_typed_error",&[("$status",T::I32),("$custom",T::ref_null("$fs_http_bytes")),("$message",T::r#ref("$fs_http_bytes"))],None,
        &[("$proto",T::Anyref),("$error",T::Anyref),("$name",T::Anyref)],&format!("
        global.get $fs_error_prototype local.set $proto {select}
        local.get $custom ref.is_null i32.eqz if local.get $custom ref.as_non_null i32.const 0 local.get $custom array.len i32.const 0 call $fs_http_utf8_decode_impl local.set $name end
        ref.null any i32.const 1 local.get $message i32.const 0 local.get $message array.len i32.const 0 call $fs_http_utf8_decode_impl ref.null any ref.null any ref.null any
        local.get $proto ref.cast (ref $Object) call $fs_native_error local.set $error
        local.get $name ref.is_null i32.eqz if local.get $error i32.const {name}
        local.get $name i32.const 5 i32.const 0 struct.new $Property call $set_property end
        local.get $error throw $JSException"));
}

fn result_code(ty: Scalar, slot: usize) -> String {
    let p = scratch();
    let offset = slot * 8;
    match ty {
        Scalar::I32 => format!("{p} i32.load offset={offset} f64.convert_i32_s"),
        Scalar::Number => format!("{p} f64.load offset={offset}"),
        Scalar::Handle => format!(
            "{p} i64.load offset={offset} i64.const 9007199254740992 i64.ge_u if call $bp_typed_invalid end {p} i64.load offset={offset} f64.convert_i64_s"
        ),
        Scalar::Boolean => {
            format!("{p} i32.load offset={offset} i32.eqz i32.eqz call $new_boolean")
        }
        Scalar::Null => "i32.const 2 ref.i31".into(),
        Scalar::Undefined => "ref.null any".into(),
        Scalar::String | Scalar::StringOrNull => unreachable!("string results use GC references"),
    }
}

fn checked_handle(v: &str) -> String {
    format!("{v} i64.trunc_sat_f64_s local.tee $handle i64.const 9007199254740992 i64.ge_u
        local.get $handle f64.convert_i64_s {v} f64.ne i32.or if call $bp_typed_invalid end local.get $handle ")
}

fn wasm_scalar(ty: Scalar) -> T {
    match ty {
        Scalar::Handle => T::I64,
        Scalar::Number => T::F64,
        Scalar::I32 | Scalar::Boolean | Scalar::Null | Scalar::Undefined => T::I32,
        _ => unreachable!("text in scalar tuple"),
    }
}

fn slot_name(slot: usize, ty: &T) -> String {
    format!("$bp_typed_slot_{slot}_{ty}")
}

fn scalar_global(m: &mut WatModule, name: &str, ty: T) {
    let init = match ty {
        T::I64 => W::I64Const(0),
        T::F64 => W::F64Const(0.0),
        _ => W::i32_const(0),
    };
    m.globals.entry(name.into()).or_insert_with(|| Global {
        name: name.into(),
        ty,
        mutable: true,
        init: vec![init],
    });
}

fn install_realm_key(m: &mut WatModule) {
    const KEY: &str = "$bp_typed_active_realm";
    scalar_global(m, KEY, T::I64);
    m.add_export("page_host_realm_key", "global", KEY);
    // Only configured Browser modules need the mirror. Realm creation can
    // restore its parent on either the normal or the exceptional arm.
    fn mirror(list: &mut Vec<W>) {
        for i in (0..list.len()).rev() {
            crate::late_cleanup::for_each_list(&list[i], mirror);
            if list[i] == W::global_set("$fs_realm") {
                list.splice(
                    i + 1..i + 1,
                    [W::call("$fs_realm_host_id"), W::global_set(KEY)],
                );
            }
        }
    }
    for name in ["fs_realm_enter", "fs_realm_create_with_host_id"] {
        mirror(&mut m.get_function(name).unwrap().body.borrow_mut());
    }
    m.get_function("fs_realm_set_host_id")
        .unwrap()
        .body
        .borrow_mut()
        .splice(0..0, [W::local_get("$id"), W::global_set(KEY)]);
}

fn install_op(m: &mut WatModule, i: usize, op: &Binding, tuple_bytes: usize) {
    let mut host_types = Vec::new();
    let mut params = Vec::new();
    let mut body = String::new();
    let mut text_slot = 0;
    let direct = config().direct;
    let packed = config().text_ops.contains(&op.name);
    if config().realm_ops.contains(&op.name) {
        body.push_str("global.get $bp_typed_active_realm ");
        host_types.push((None, T::I64));
    }
    for (j, ty) in op.params.iter().enumerate() {
        let arg = format!("$arg{j}");
        let v = format!("local.get {arg}");
        let checked =
            direct && *ty == Scalar::Handle && crate::constant_numbers::immediate_integers();
        params.push((
            arg,
            if checked {
                T::I64
            } else if ty.numeric() {
                T::F64
            } else {
                T::Anyref
            },
        ));
        let param = match ty {
            Scalar::Number => {
                write!(body, "{v} ").unwrap();
                T::F64
            }
            Scalar::Handle => {
                if checked {
                    write!(body, "{v} ").unwrap();
                } else {
                    body.push_str(&checked_handle(&v));
                }
                T::I64
            }
            Scalar::I32 => {
                write!(body,"{v} i32.trunc_sat_f64_s local.tee $int f64.convert_i32_s {v} f64.ne if call $bp_typed_invalid end local.get $int ").unwrap();
                T::I32
            }
            Scalar::Undefined => {
                write!(
                    body,
                    "{v} ref.is_null i32.eqz if call $bp_typed_invalid end i32.const 0 "
                )
                .unwrap();
                T::I32
            }
            Scalar::Null | Scalar::Boolean => {
                let test = if *ty == Scalar::Null {
                    "i32.const 2 i32.ne"
                } else {
                    "i32.const 1 i32.gt_u"
                };
                write!(body,"{v} ref.test (ref i31) i32.eqz if call $bp_typed_invalid end {v} ref.cast (ref i31) i31.get_u local.tee $int {test} if call $bp_typed_invalid end local.get $int ").unwrap();
                T::I32
            }
            Scalar::String | Scalar::StringOrNull => {
                let offset = tuple_bytes + text_slot * TEXT_BYTES;
                text_slot += 1;
                if direct {
                    host_types.push((None, T::ref_null("array")));
                    body.push_str("ref.null array local.set $backing ");
                }
                if *ty == Scalar::StringOrNull {
                    write!(body,"{v} ref.test (ref i31) if (result i32) {v} ref.cast (ref i31) i31.get_u i32.const 2 i32.eq else i32.const 0 end if i32.const 0 local.set $ptr i32.const -1 local.set $len else ").unwrap();
                }
                let copy = format!(
                    "{v} {p} i32.const {offset} i32.add local.tee $ptr call $bp_typed_copy",
                    p = scratch()
                );
                let dynamic = if direct {
                    format!("{v} ref.cast (ref $String) struct.get $String $data local.tee $result ref.test (ref array) if
                      local.get $result ref.cast (ref array) local.set $backing
                      {v} ref.cast (ref $String) struct.get $String $info i32.const 536870911 i32.and local.set $ptr
                      local.get $result ref.test (ref $StringBytes) if local.get $len i32.const 1073741824 i32.or local.set $len end
                    else {copy} end")
                } else {
                    copy
                };
                let canonical = if packed && !config().names.is_empty() {
                    "local.get $ptr local.get $len call $bp_text_name local.set $len"
                } else {
                    ""
                };
                write!(body,"{v} ref.test (ref $StaticString) if
                    {v} ref.cast (ref $StaticString) struct.get $StaticString $offset local.set $ptr
                    {v} ref.cast (ref $StaticString) struct.get $StaticString $length call $bp_typed_length local.set $len {canonical}
                    else {v} ref.test (ref $String) i32.eqz if call $bp_typed_invalid end
                    {v} ref.cast (ref $String) struct.get $String $length call $bp_typed_length local.set $len
                    {dynamic} end ").unwrap();
                if *ty == Scalar::StringOrNull {
                    body.push_str("end ");
                }
                if direct {
                    body.push_str("local.get $backing ");
                }
                if packed {
                    body.push_str("local.get $ptr i64.extend_i32_u i64.const 32 i64.shl local.get $len i64.extend_i32_u i64.or ");
                    T::I64
                } else {
                    body.push_str("local.get $ptr local.get $len ");
                    host_types.push((None, T::I32));
                    T::I32
                }
            }
        };
        host_types.push((None, param));
    }
    if packed && op.results.iter().any(|v| v.text()) {
        text::install_result(m, i, op, params, host_types, body);
        return;
    }
    let host_result = match op.results {
        [Scalar::Number] => Some(T::F64),
        [Scalar::Handle] => Some(T::I64),
        [Scalar::I32 | Scalar::Boolean] => Some(T::I32),
        [Scalar::String | Scalar::StringOrNull] => Some(T::Anyref),
        [] | [Scalar::Undefined | Scalar::Null] => None,
        fields if direct => Some(T::Results(
            fields.iter().copied().map(wasm_scalar).collect(),
        )),
        _ => {
            host_types.push((None, T::I32));
            write!(body, "{} ", scratch()).unwrap();
            None
        }
    };
    m.add_import(
        IMPORT_MODULE,
        op.name,
        T::Func {
            name: Some(format!("$bp_typed_import_{i}").into()),
            signature: Box::new(Signature {
                params: host_types,
                result: host_result,
            }),
        },
    );
    write!(body, "call $bp_typed_import_{i} ").unwrap();
    if let [ty] = op.results {
        body.push_str(match ty {
            Scalar::Number | Scalar::I32 => "",
            Scalar::Handle => "local.tee $handle i64.const 9007199254740992 i64.ge_u if call $bp_typed_invalid end local.get $handle f64.convert_i64_s",
            Scalar::Boolean => "i32.eqz i32.eqz call $new_boolean",
            Scalar::String => "call $bp_typed_wrap_text",
            Scalar::StringOrNull => "local.tee $result ref.is_null if i32.const 2 ref.i31 return end local.get $result call $bp_typed_wrap_text",
            Scalar::Null => "i32.const 2 ref.i31",
            Scalar::Undefined => "ref.null any",
        });
    } else {
        if direct {
            for (slot, &ty) in op.results.iter().enumerate().rev() {
                let ty = wasm_scalar(ty);
                let name = slot_name(slot, &ty);
                scalar_global(m, &name, ty);
                write!(body, "global.set {name} ").unwrap();
            }
        }
        body.push_str("ref.null any");
        for (slot, ty) in op.results.iter().enumerate() {
            install_reader(m, i, slot, ty, direct);
        }
    }
    raw(
        m,
        &format!("bp_typed_call_{i}"),
        &params
            .iter()
            .map(|(n, t)| (n.as_str(), t.clone()))
            .collect::<Vec<_>>(),
        Some(if op.results == [Scalar::I32] {
            T::I32
        } else if matches!(op.results,[ty] if ty.numeric()) {
            T::F64
        } else {
            T::Anyref
        }),
        &[
            ("$result", T::Anyref),
            ("$backing", T::ref_null("array")),
            ("$ptr", T::I32),
            ("$len", T::I32),
            ("$int", T::I32),
            ("$handle", T::I64),
        ],
        &body,
    );
}

fn install_reader(m: &mut WatModule, i: usize, slot: usize, ty: &Scalar, direct: bool) {
    let field_ty = if direct && matches!(ty, Scalar::I32 | Scalar::Boolean) {
        T::I32
    } else if ty.numeric() {
        T::F64
    } else {
        T::Anyref
    };
    let code = if direct {
        let slot = slot_name(slot, &wasm_scalar(*ty));
        match ty {
            Scalar::Handle => format!(
                "global.get {slot} i64.const 9007199254740992 i64.ge_u if call $bp_typed_invalid end global.get {slot} f64.convert_i64_s"
            ),
            Scalar::Boolean => format!("global.get {slot} i32.eqz i32.eqz"),
            Scalar::Undefined => "ref.null any".into(),
            Scalar::Null => "i32.const 2 ref.i31".into(),
            _ => format!("global.get {slot}"),
        }
    } else {
        result_code(*ty, slot)
    };
    raw(
        m,
        &format!("bp_typed_read_{i}_{slot}"),
        &[],
        Some(field_ty),
        &[],
        &code,
    );
}
