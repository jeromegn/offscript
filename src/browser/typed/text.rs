//! Non-collecting short-text calls borrow packed guest arrays. A separate
//! rooted arm of the same import handles exceptions and re-entry.
use super::*;
use wasmtime::{AnyRef, ArrayRef, Caller, FuncType, Linker, Rooted, ValRaw, ValType};
const WIDE: i32 = 1 << 16;
const REFERENCE: i32 = -2;
const HIT: i32 = -3;
const TOO_LONG: i32 = -4;
// Exact Latin-1 cache key. The first byte distinguishes lengths 0..7;
// the remaining seven bytes preserve the complete payload.
const TINY_SHIFT: u32 = 56;

#[derive(Clone, Copy)]
pub enum TextArgument {
    Name(u32),
    Borrowed {
        array: Option<Rooted<ArrayRef>>,
        offset: i32,
        descriptor: i32,
    },
}

impl TextArgument {
    #[inline(always)]
    pub fn read<R>(
        self,
        caller: &mut Caller<'_, impl Sized>,
        memory: wasmtime::Memory,
        f: impl FnOnce(ShortText<'_>) -> R,
    ) -> wasmtime::Result<R> {
        match self {
            Self::Name(_) => Err(wasmtime::format_err!("read the canonical name by index")),
            Self::Borrowed {
                array,
                offset,
                descriptor,
            } => with_string(caller, memory, array, offset, descriptor, f),
        }
    }
}

/// Scoped access to the inputs and reply of one non-collecting host call.
/// All byte borrows end before the next frame operation.
pub struct TextCall<'a, 's, const N: usize> {
    memory: &'a mut wasmtime::FerroscriptTextMemory<'s>,
    inputs: *const ValRaw,
    names: &'static [&'static str],
    previous: Option<(u32, i64)>,
    result: u32,
    descriptor: i64,
}
impl<const N: usize> TextCall<'_, '_, N> {
    #[inline(always)]
    pub fn name(&self, i: usize) -> Option<u32> {
        if i >= N {
            return None;
        }
        let d = unsafe { (*self.inputs.add(2 * i + 1)).get_i32() };
        let n = (!d).wrapping_sub(1) as u32;
        ((n as usize) < self.names.len()).then_some(n)
    }

    /// Borrow static UTF-16, a rope's bounded staging, or a dynamic
    /// string's original packed array. A miss can use the rooted callback.
    #[inline(always)]
    pub fn read<R>(&mut self, i: usize, read: impl FnOnce(ShortText<'_>) -> R) -> Option<R> {
        if i >= N {
            return None;
        }
        // SAFETY: link_text registers a nullable array; packed_input verifies
        // its concrete packed type before exposing the requested bytes.
        unsafe {
            let a = self.inputs.add(2 * i);
            let span = (*a.add(1)).get_u64();
            let p = (span >> 32) as u32;
            let desc = span as i32;
            if desc == -1 {
                return Some(read(ShortText::Null));
            }
            let len = if let Some(id) = self.name(i) {
                self.names[id as usize].encode_utf16().count() as u32
            } else {
                desc as u32 & !(1 << 30)
            };
            if len > MAX_STRING_UNITS as u32 {
                return None;
            }
            let raw = (*a).get_anyref();
            if raw != 0 {
                let wide = desc & (1 << 30) == 0;
                let bytes = self.memory.packed_input(raw, wide, p, len)?;
                return Some(read(if wide {
                    ShortText::Utf16Le(bytes)
                } else {
                    ShortText::Latin1(bytes)
                }));
            }
            Some(read(ShortText::Utf16Le(
                self.memory.linear(p, len as usize * 2)?,
            )))
        }
    }

    /// Finish a string result while its source bytes are borrowed. Over-limit
    /// replies become a guest RangeError. A cache hit copies zero bytes.
    #[inline(always)]
    pub fn set(&mut self, text: ShortText<'_>) -> Option<()> {
        let (backing, previous) = self.previous?;
        self.result = 0;
        let (bytes, wide) = match text {
            ShortText::Null => {
                self.descriptor = -1;
                return Some(());
            }
            ShortText::Latin1(b) => (b, false),
            ShortText::Utf16Le(b) if b.len() % 2 == 0 => (b, true),
            _ => return None,
        };
        let n = bytes.len() >> usize::from(wide);
        if n > MAX_STRING_UNITS {
            self.descriptor = i64::from(TOO_LONG);
            return Some(());
        }
        if !wide && n <= 7 {
            let mut data = [0; 8];
            data[..n].copy_from_slice(bytes);
            self.descriptor = (((n as i64) + 1) << TINY_SHIFT) | i64::from_le_bytes(data);
            return Some(());
        }
        let desc = (n as i64) | if wide { i64::from(WIDE) } else { 0 };
        if previous == desc && backing != 0 {
            // SAFETY: the saved JS string supplies an abstract array operand;
            // the view checks its concrete type, length and requested range.
            if unsafe { self.memory.packed_input(backing, wide, 0, n as u32) } == Some(bytes) {
                self.descriptor = i64::from(HIT);
                return Some(());
            }
        }
        self.result = self.memory.try_packed_result(wide, bytes)?;
        self.descriptor = desc;
        Some(())
    }
}

fn array_type(engine: &wasmtime::Engine, wide: bool) -> wasmtime::ArrayType {
    use wasmtime::{ArrayType, FieldType, Mutability, StorageType};
    ArrayType::new(
        engine,
        FieldType::new(
            Mutability::Var,
            if wide {
                StorageType::I16
            } else {
                StorageType::I8
            },
        ),
    )
}

/// Link a non-collecting operation and its rooted fallback. Return None before
/// externally visible effects to request a Caller. R contains only the scalar
/// results, in declaration order. A setter uses R = ().
pub fn link_text<T: 'static, R: ScalarList, const N: usize>(
    linker: &mut Linker<T>,
    name: &str,
    fast: impl Fn(CallingRealm, u64, &mut TextCall<'_, '_, N>) -> Option<R> + Send + Sync + 'static,
    slow: impl Fn(
        &mut Caller<'_, T>,
        CallingRealm,
        u64,
        [TextArgument; N],
    ) -> wasmtime::Result<(R, TextResult)>
    + Send
    + Sync
    + 'static,
) -> wasmtime::Result<()> {
    let cfg = config();
    wasmtime::ensure!(
        cfg.text_ops.contains(&name),
        "not a configured text operation: {name}"
    );
    let op = cfg.bindings.iter().find(|op| op.name == name).unwrap();
    let realm = usize::from(cfg.realm_ops.contains(&name));
    let has_text = op.results.iter().any(|s| s.text());
    let scalars = op.results.iter().copied().filter(|s| !s.text());
    wasmtime::ensure!(
        op.params.len() == N + 1 && R::KINDS.iter().copied().eq(scalars.clone().map(Some)),
        "wrong Rust signature for {name}"
    );
    let arrays = [
        array_type(linker.engine(), false),
        array_type(linker.engine(), true),
    ];
    let mut params = vec![ValType::I64; 1 + realm];
    for _ in 0..N {
        params.extend([ValType::ARRAYREF, ValType::I64]);
    }
    if has_text {
        params.push(ValType::ARRAYREF);
        params.push(ValType::I64);
    }
    let mut results: Vec<_> = scalars.map(|s| super::scalar::primitive(Some(s))).collect();
    if has_text {
        results.extend([ValType::I64, ValType::ANYREF]);
    }
    let ty = FuncType::try_new(linker.engine(), params, results)?;
    // SAFETY: the signature fixes every operand's slot, packed type and
    // width. Only scoped, bounds-checked portions of those operands reach
    // Rust code. The only non-null fast result is exposed by this Store's collector.
    unsafe {
        linker.ferroscript_text_import(
            IMPORT_MODULE,
            name,
            ty,
            arrays.each_ref(),
            move |memory, p| {
                let key = CallingRealm(if realm != 0 { (*p).get_u64() } else { 0 });
                let inputs = p.add(1 + realm);
                let previous = has_text.then(|| {
                    let q = inputs.add(2 * N);
                    ((*q).get_anyref(), (*q.add(1)).get_i64())
                });
                let mut call = TextCall {
                    memory,
                    inputs,
                    names: cfg.names,
                    previous,
                    result: 0,
                    descriptor: -1,
                };
                let Some(fields) = fast(key, (*p.add(realm)).get_u64(), &mut call) else {
                    return false;
                };
                fields.write_fields(p);
                if has_text {
                    p.add(R::KINDS.len()).write(ValRaw::i64(call.descriptor));
                    p.add(R::KINDS.len() + 1).write(ValRaw::anyref(call.result));
                }
                true
            },
            move |mut c, p| {
                let key = CallingRealm(if realm != 0 { (*p).get_u64() } else { 0 });
                let h = (*p.add(realm)).get_u64();
                let inputs = p.add(1 + realm);
                let mut args = [TextArgument::Name(0); N];
                for (i, arg) in args.iter_mut().enumerate() {
                    let a = inputs.add(2 * i);
                    let span = (*a.add(1)).get_u64();
                    let descriptor = span as i32;
                    *arg = if descriptor < -1 {
                        let n = (!descriptor).wrapping_sub(1) as u32;
                        wasmtime::ensure!((n as usize) < cfg.names.len(), "invalid name index");
                        TextArgument::Name(n)
                    } else {
                        let bits = (*a).get_anyref();
                        let array = AnyRef::from_raw(&mut c, bits)
                            .map(|v| v.unwrap_array(&c))
                            .transpose()?;
                        TextArgument::Borrowed {
                            array,
                            offset: (span >> 32) as i32,
                            descriptor,
                        }
                    };
                }
                let (fields, text) = slow(&mut c, key, h, args)?;
                // Convert the rooted result only after all possible re-entry.
                let bits = text.map(|r| r.to_raw(&mut c)).transpose()?.unwrap_or(0);
                fields.write_fields(p);
                if has_text {
                    p.add(R::KINDS.len()).write(ValRaw::i64(if bits == 0 {
                        -1
                    } else {
                        i64::from(REFERENCE)
                    }));
                    p.add(R::KINDS.len() + 1).write(ValRaw::anyref(bits));
                }
                Ok(())
            },
        )?;
    }
    Ok(())
}

pub(super) fn install_helpers(m: &mut WatModule) {
    let mut body = String::new();
    // Compare only within the literal's checked length. A matching runtime
    // literal offset also suffices, but linked units can have their own data.
    for (i, name) in config().names.iter().enumerate() {
        let bytes: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
        let n = bytes.len() / 2;
        write!(body, "local.get $n i32.const {n} i32.eq if ").unwrap();
        if n <= 16 {
            body.push_str("i32.const 1 ");
            let mut offset = 0;
            for (width, load) in [(8, "i64.load"), (4, "i32.load"), (2, "i32.load16_u")] {
                while bytes.len() - offset >= width {
                    let mut part = [0; 8];
                    part[..width].copy_from_slice(&bytes[offset..offset + width]);
                    let v = u64::from_le_bytes(part);
                    let t = if width == 8 { "i64" } else { "i32" };
                    write!(
                        body,
                        "local.get $p {load} offset={offset} {t}.const {v} {t}.eq i32.and "
                    )
                    .unwrap();
                    offset += width;
                }
            }
        } else {
            let offset = data(m, name);
            write!(
                body,
                "local.get $p i32.const {offset} i32.const {n} call $fs_memory_equals "
            )
            .unwrap();
        }
        write!(body, "if i32.const {} return end end ", -2 - (i as i32)).unwrap();
    }
    body.push_str("local.get $n");
    raw(
        m,
        "bp_text_name",
        &[("$p", T::I32), ("$n", T::I32)],
        Some(T::I32),
        &[],
        &body,
    );
}

fn refs(list: &[(String, T)]) -> Vec<(&str, T)> {
    list.iter().map(|(n, t)| (n.as_str(), t.clone())).collect()
}

fn ref_global(m: &mut WatModule, name: &str) {
    m.globals.entry(name.into()).or_insert_with(|| Global {
        name: name.into(),
        ty: T::Anyref,
        mutable: true,
        init: vec![W::ref_null_any()],
    });
}

pub(super) fn install_result(
    m: &mut WatModule,
    i: usize,
    op: &Binding,
    params: Vec<(String, T)>,
    host_types: Vec<(Option<tarnik_ast::Name>, T)>,
    mut body: String,
) {
    let at = op.results.iter().position(|v| v.text()).unwrap();
    let cache = format!("$bp_text_cache_{i}");
    ref_global(m, &cache);
    scalar_global(m, &format!("{cache}_kind"), T::I64);
    let mut locals = vec![
        ("$result".into(), T::Anyref),
        ("$backing".into(), T::ref_null("array")),
        ("$ptr".into(), T::I32),
        ("$len".into(), T::I32),
        ("$int".into(), T::I32),
        ("$handle".into(), T::I64),
        ("$kind".into(), T::I64),
        ("$prior".into(), T::I64),
        ("$saved".into(), T::Anyref),
    ];
    let mut host_types = host_types;
    let data = format!("{cache}_data");
    let ty = T::ref_null("array");
    m.globals.insert(
        data.as_str().into(),
        Global {
            name: data.as_str().into(),
            ty: ty.clone(),
            mutable: true,
            init: vec![W::ref_null(ty.clone())],
        },
    );
    host_types.extend([(None, ty), (None, T::I64)]);
    // Immutable snapshots remain live in guest stack maps even across a
    // collecting callback or a returning host hook.
    write!(body,"global.get {cache} local.set $saved global.get {data} global.get {cache}_kind local.tee $prior ").unwrap();
    let mut types = Vec::new();
    for (j, s) in op.results.iter().copied().enumerate() {
        if !s.text() {
            let t = wasm_scalar(s);
            types.push(t.clone());
            locals.push((format!("$v{j}"), t));
        }
    }
    types.extend([T::I64, T::Anyref]);
    m.add_import(
        IMPORT_MODULE,
        op.name,
        T::Func {
            name: Some(format!("$bp_typed_import_{i}").into()),
            signature: Box::new(Signature {
                params: host_types,
                result: Some(T::Results(types.into_boxed_slice())),
            }),
        },
    );
    write!(
        body,
        "call $bp_typed_import_{i} local.set $result local.set $kind "
    )
    .unwrap();
    for j in (0..op.results.len()).rev() {
        if j != at {
            write!(body, "local.set $v{j} ").unwrap();
        }
    }
    write!(body,"block $ready local.get $kind i64.const 72057594037927936 i64.ge_s if
        local.get $kind local.get $prior i64.eq if local.get $saved local.set $result br $ready end ").unwrap();
    for j in 0..7 {
        write!(
            body,
            "local.get $kind i64.const {} i64.shr_u i32.wrap_i64 ",
            8 * j
        )
        .unwrap();
    }
    write!(body,"array.new_fixed $StringBytes 7 local.get $kind i64.const {TINY_SHIFT} i64.shr_u i32.wrap_i64
        i32.const 1 i32.sub i32.const 0 call $fs_string_wrap local.tee $result global.set {cache}
        ref.null array global.set {data} local.get $kind global.set {cache}_kind br $ready end
        local.get $kind i64.const {HIT} i64.eq if local.get $saved local.set $result br $ready end
        local.get $kind i64.const -1 i64.eq if ").unwrap();
    if op.results[at] == Scalar::String {
        body.push_str("call $bp_typed_invalid ");
    }
    write!(body,"i32.const 2 ref.i31 local.set $result br $ready end
        local.get $kind i64.const -2 i64.eq if local.get $result call $bp_typed_wrap_text local.set $result br $ready end
        local.get $kind i64.const {TOO_LONG} i64.eq if i32.const {} call $bp_typed_length drop end
        local.get $result ref.cast (ref array) local.tee $backing array.len call $bp_typed_length local.set $len
        local.get $backing local.get $len i32.const 0 call $fs_string_wrap local.tee $result global.set {cache}
        local.get $backing global.set {data} local.get $kind global.set {cache}_kind end ",MAX_STRING_UNITS+1).unwrap();
    if op.results.len() == 1 {
        body.push_str("local.get $result");
    } else {
        for (j, s) in op.results.iter().copied().enumerate() {
            if j == at {
                let name = format!("$bp_text_field_{j}");
                ref_global(m, &name);
                write!(body, "local.get $result global.set {name} ").unwrap();
                raw(
                    m,
                    &format!("bp_typed_read_{i}_{j}"),
                    &[],
                    Some(T::Anyref),
                    &[],
                    &format!("global.get {name}"),
                );
            } else {
                let ty = wasm_scalar(s);
                let name = slot_name(j, &ty);
                scalar_global(m, &name, ty);
                write!(body, "local.get $v{j} global.set {name} ").unwrap();
                install_reader(m, i, j, &s, true);
            }
        }
        body.push_str("local.get $result");
    }
    raw(
        m,
        &format!("bp_typed_call_{i}"),
        &refs(&params),
        Some(T::Anyref),
        &refs(&locals),
        &body,
    );
}
