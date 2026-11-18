//! ArrayBuffers over memory that another module owns (`ExternalBytes`,
//! docs/typedarray-storage.md), such as a `WebAssembly.Memory` that a browser
//! host instantiated in the same store as the runtime.
//!
//! The runtime cannot address another instance's memory, and a host call per
//! element would cost far more than the access. So the host instantiates one
//! small module per memory, on that memory and the runtime's own, and gives
//! the runtime its functions: element access is then a call between two Wasm
//! modules, and copies to and from the runtime's storage are bulk operations.
//!
//! The functions go into a block of eight slots of the runtime's funcref
//! table `fs_external_table`, which its storage helpers call with
//! `call_indirect`: a function reference kept in a GC struct field would be
//! resolved by a host call (Wasmtime's interned GC-heap funcrefs) on every
//! element access. A block belongs to one memory's accessors and every buffer
//! made from them shares it, so detaching a buffer frees nothing and needs
//! nothing freed. Blocks live as long as the store, as the accessor instance
//! they hold does (a store keeps every instance); the table grows by eight
//! slots per `ExternalMemory::new`, which an embedder calls once per memory.
use anyhow::{Context, Result, ensure};
use std::sync::Mutex;
use wasmtime::{AnyRef, AsContextMut, Engine, Instance, Linker, Memory, Module, Ref, Rooted, Val};

/// The accessors of one memory. Offsets are the runtime's, already checked
/// against the buffer's length, which the host keeps within the memory.
const ACCESSORS: &str = r#"(module
  (type $bytes (array (mut i8)))
  (import "ferroscript" "memory" (memory $runtime 0))
  (import "external" "memory" (memory $external 0))
  (export "backing" (memory $external))
  (func (export "resize") (param $length i32) (result i32)
    (local $pages i32)
    (if (i32.or (i32.lt_s (local.get $length) (i32.const 0))
               (i32.ne (i32.and (local.get $length) (i32.const 65535)) (i32.const 0)))
      (then (return (i32.const -1))))
    (local.set $pages (i32.shr_u (local.get $length) (i32.const 16)))
    (if (i32.lt_u (local.get $pages) (memory.size $external)) (then (return (i32.const -1))))
    (memory.grow $external (i32.sub (local.get $pages) (memory.size $external))))
  (func (export "load") (param $offset i32) (param $size i32) (result i64)
    (if (i32.eq (local.get $size) (i32.const 8)) (then (return (i64.load $external align=1 (local.get $offset)))))
    (if (i32.eq (local.get $size) (i32.const 4)) (then (return (i64.load32_u $external align=1 (local.get $offset)))))
    (if (i32.eq (local.get $size) (i32.const 2)) (then (return (i64.load16_u $external align=1 (local.get $offset)))))
    (i64.load8_u $external (local.get $offset)))
  (func (export "store") (param $offset i32) (param $size i32) (param $bits i64)
    (if (i32.eq (local.get $size) (i32.const 8)) (then (i64.store $external align=1 (local.get $offset) (local.get $bits)) (return)))
    (if (i32.eq (local.get $size) (i32.const 4)) (then (i64.store32 $external align=1 (local.get $offset) (local.get $bits)) (return)))
    (if (i32.eq (local.get $size) (i32.const 2)) (then (i64.store16 $external align=1 (local.get $offset) (local.get $bits)) (return)))
    (i64.store8 $external (local.get $offset) (local.get $bits)))
  (func (export "copy_out") (param $address i32) (param $offset i32) (param $count i32)
    (memory.copy $runtime $external (local.get $address) (local.get $offset) (local.get $count)))
  (func (export "copy_in") (param $offset i32) (param $address i32) (param $count i32)
    (memory.copy $external $runtime (local.get $offset) (local.get $address) (local.get $count)))
  (func (export "shift") (param $target i32) (param $source i32) (param $count i32)
    (memory.copy $external $external (local.get $target) (local.get $source) (local.get $count)))
  (func (export "fill") (param $offset i32) (param $byte i32) (param $count i32)
    (memory.fill $external (local.get $offset) (local.get $byte) (local.get $count)))
  (func (export "read") (param $bytes (ref $bytes)) (param $index i32) (param $offset i32) (param $count i32)
    (call $fs_codec_copy_from_external_memory (local.get $bytes) (local.get $index) (local.get $offset) (local.get $count)))
  (func $fs_codec_copy_from_external_memory (param $bytes (ref $bytes)) (param $index i32) (param $offset i32) (param $count i32)
    (local $i i32)
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $i) (local.get $count)))
        (array.set $bytes (local.get $bytes) (i32.add (local.get $index) (local.get $i))
          (i32.load8_u $external (i32.add (local.get $offset) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $next))))
  (func (export "write") (param $bytes (ref $bytes)) (param $index i32) (param $offset i32) (param $count i32)
    (call $fs_codec_copy_to_external_memory (local.get $bytes) (local.get $index) (local.get $offset) (local.get $count)))
  (func $fs_codec_copy_to_external_memory (param $bytes (ref $bytes)) (param $index i32) (param $offset i32) (param $count i32)
    (local $i i32)
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $i) (local.get $count)))
        (i32.store8 $external (i32.add (local.get $offset) (local.get $i))
          (array.get_u $bytes (local.get $bytes) (i32.add (local.get $index) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $next)))))"#;

/// The accessors' order in their table block (jawsm `EXTERNAL_ACCESSORS`).
const EXPORTS: [&str; 8] = ["load", "store", "copy_out", "copy_in", "shift", "fill", "read", "write"];

/// The accessor module is a few hundred bytes of trusted code; compile it once
/// per engine. A process normally has one engine; the few most recent are
/// kept (as `engines::MODULES` does), so a process that creates many (tests)
/// does not retain them all.
static COMPILED: Mutex<Vec<(Engine, Module)>> = Mutex::new(Vec::new());

pub(crate) fn trim_cache(engine: &Engine) -> usize {
    let Ok(mut compiled) = COMPILED.try_lock() else { return 0 };
    let mut bytes = 0;
    compiled.retain(|(known, module)| {
        if Engine::same(known, engine) { bytes += module.text().len(); false } else { true }
    });
    bytes
}

fn accessors(engine: &Engine) -> Result<Module> {
    const CACHED_ENGINES: usize = 4;
    let mut compiled = COMPILED.lock().unwrap();
    if let Some((_, module)) = compiled.iter().find(|(known, _)| Engine::same(known, engine)) {
        return Ok(module.clone());
    }
    let module = Module::new(engine, ACCESSORS).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    if compiled.len() == CACHED_ENGINES {
        compiled.remove(0);
    }
    compiled.push((engine.clone(), module.clone()));
    Ok(module)
}

/// The runtime's table of accessor blocks (jawsm `EXTERNAL_TABLE`).
const TABLE: &str = "table/fs_external_table";

/// One memory's accessors. A store keeps every instance until it is dropped,
/// so make these once per memory and every buffer of that memory from them.
#[derive(Clone, Copy)]
pub struct ExternalMemory {
    memory: Memory,
    /// The first of the accessors' eight slots in `fs_external_table`.
    base: i32,
    resize: wasmtime::Func,
}

/// Resolve an external buffer's existing private accessor without keeping another
/// directory of memories or converting its bytes to a guest staging array.
pub(crate) fn backing_memory<T:'static>(store:&mut impl AsContextMut<Data=T>, runtime:Instance, slot:u32) -> Option<Memory> {
    let table=runtime.get_cached_table(&mut *store,export_key!(TABLE))?;
    let accessor=table.get(&mut *store,u64::from(slot))?;
    let instance=accessor.as_func()??.ferroscript_defining_instance(&mut *store)?;
    instance.get_cached_memory(store,export_key!("backing"))
}

impl ExternalMemory {
    pub(crate) fn base(&self)->i32 {self.base}
    pub(crate) fn resize(&self)->wasmtime::Func {self.resize}

    /// The accessors of `memory`, which belongs to `runtime`'s store.
    pub fn new<T: 'static>(
        mut store: impl AsContextMut<Data = T>,
        runtime: Instance,
        memory: Memory,
    ) -> Result<Self> {
        let mut store = store.as_context_mut();
        let own = runtime.get_cached_memory(&mut store, export_key!("memory")).context("runtime memory")?;
        let table = runtime.get_cached_table(&mut store, export_key!(TABLE)).context("this runtime has no external buffers")?;
        Self::from_exports(store, own, table, memory)
    }

    /// Same accessor construction when called from a runtime host import.
    pub(crate) fn from_exports<T: 'static>(
        mut store: impl AsContextMut<Data = T>, own: Memory, table: wasmtime::Table, memory: Memory,
    ) -> Result<Self> {
        let mut store = store.as_context_mut();
        let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
        let engine = store.engine().clone();
        let mut linker = Linker::new(&engine);
        linker.define(&store, "ferroscript", "memory", own).map_err(convert)?;
        linker.define(&store, "external", "memory", memory).map_err(convert)?;
        let instance = linker.instantiate(&mut store, &accessors(&engine)?).map_err(convert)?;
        let base = table.grow(&mut store, EXPORTS.len() as u64, Ref::Func(None)).map_err(convert)?;
        for (slot, name) in (base..).zip(EXPORTS) {
            let function = instance.get_func(&mut store, name).with_context(|| format!("external accessor {name}"))?;
            table.set(&mut store, slot, Ref::Func(Some(function))).map_err(convert)?;
        }
        let base = i32::try_from(base).ok().context("external accessor table overflow")?;
        Ok(Self { memory, base, resize:instance.get_func(&mut store,"resize").context("external resize accessor")? })
    }

    /// A new fixed-length `ArrayBuffer` in `runtime`'s realm whose bytes are
    /// the memory's, as they are now: `memory.data_size` bytes, aliased,
    /// never copied. The buffer cannot be transferred or resized by a
    /// program.
    ///
    /// A memory only grows, so the buffer stays in bounds, but its length
    /// does not follow: when the memory grows, detach the buffer
    /// ([`detach_external_buffer`]) and make another, as
    /// `WebAssembly.Memory` specifies for its `buffer`.
    pub fn buffer<T: 'static>(
        &self,
        mut store: impl AsContextMut<Data = T>,
        runtime: Instance,
    ) -> Result<Rooted<AnyRef>> {
        let mut store = store.as_context_mut();
        let create = runtime
            .get_cached_func(&mut store, export_key!("func/fs_external_buffer"))
            .context("this runtime has no external buffers")?;
        self.buffer_with(store, create)
    }

    pub(crate) fn buffer_with<T: 'static>(
        &self, mut store: impl AsContextMut<Data = T>, create: wasmtime::Func,
    ) -> Result<Rooted<AnyRef>> {
        let mut store = store.as_context_mut();
        let length = i32::try_from(self.memory.data_size(&store)).ok()
            .context("external memory is larger than an ArrayBuffer")?;
        let arguments = [Val::I32(length), Val::I32(self.base)];
        let mut buffer = [Val::AnyRef(None)];
        create
            .call(&mut store, &arguments, &mut buffer)
            .map_err(|error| anyhow::anyhow!("{error:#}"))?;
        match buffer[0] {
            Val::AnyRef(Some(buffer)) => Ok(buffer),
            _ => anyhow::bail!("the runtime made no external buffer"),
        }
    }
}

/// Detach a buffer that [`ExternalMemory::buffer`] made. Returns whether `buffer`
/// was one that was still attached.
pub fn detach_external_buffer<T: 'static>(
    mut store: impl AsContextMut<Data = T>,
    runtime: Instance,
    buffer: Rooted<AnyRef>,
) -> Result<bool> {
    let mut store = store.as_context_mut();
    let detach = runtime
        .get_cached_func(&mut store, export_key!("func/fs_external_detach"))
        .context("this runtime has no external buffers")?;
    let mut detached = [Val::I32(0)];
    detach
        .call(&mut store, &[Val::AnyRef(Some(buffer))], &mut detached)
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    ensure!(matches!(detached[0], Val::I32(_)), "external detach result");
    Ok(matches!(detached[0], Val::I32(1)))
}

#[cfg(test)]
mod tests {
    use crate::units::testing;
    use wasmtime::{AnyRef, ArrayRef, ArrayRefPre, Instance, Module, Rooted, Store, Val};

    /// The accessor order is the runtime's table order.
    #[test]
    fn external_accessor_order_matches_the_runtime() {
        let names: Vec<_> = jawsm::wasm::EXTERNAL_ACCESSORS.iter().map(|(name, _)| name.trim_start_matches("fs_external_call_")).collect();
        assert_eq!(names, super::EXPORTS);
    }

    /// ref.test cannot tell structurally identical types apart, so no other
    /// singleton runtime type may have ExternalBytes's fields.
    #[test]
    fn external_bytes_is_structurally_distinct() {
        let module = jawsm::wasm::generate_module();
        // The type's text without its field names.
        let shape = |text: String| text.split("(field ").map(|part| part.strip_prefix('$')
            .and_then(|named| named.split_once(' ').map(|(_, rest)| rest)).unwrap_or(part).to_owned())
            .collect::<Vec<_>>().join("(field ");
        let shapes: Vec<(String, String)> = module.types.iter().filter_map(|definition| match definition {
            tarnik_ast::TypeDefinition::Type(name, ty) => Some((name.to_string(), shape(ty.to_string()))),
            _ => None,
        }).collect();
        let own = &shapes.iter().find(|(name, _)| name == "$ExternalBytes").expect("ExternalBytes").1;
        let same: Vec<_> = shapes.iter().filter(|(name, shape)| shape == own && name != "$ExternalBytes").collect();
        assert!(same.is_empty(), "{same:?} share ExternalBytes's shape {own}");
    }

    struct Fixture {
        store: Store<crate::host::Host>,
        runtime: Instance,
        page: Instance,
        accessors: super::ExternalMemory,
    }

    impl Fixture {
        fn new() -> Self { Self::with_initial("") }

        /// The store starts with `initial` as its first script, compiled as
        /// `run` compiles one.
        fn with_initial(initial: &str) -> Self {
            let options = crate::JavascriptOptions::default();
            let empty = testing::units(crate::units::Variant::Script, options, &[initial]).remove(0);
            let (mut store, runtime, result) = testing::start(options, &empty, true);
            assert_eq!(result.unwrap(), 0);
            // A WebAssembly module's memory in the runtime's store.
            let module = Module::new(testing::engine(), r#"(module (memory (export "memory") 1 8)
                (func (export "grow") (result i32) (memory.grow (i32.const 1))))"#).unwrap();
            let page = Instance::new(&mut store, &module, &[]).unwrap();
            let memory = page.get_memory(&mut store, "memory").unwrap();
            let accessors = super::ExternalMemory::new(&mut store, runtime, memory).unwrap();
            Self { store, runtime, page, accessors }
        }

        /// globalThis[name] = value.
        fn deliver(&mut self, name: &str, value: Rooted<AnyRef>) {
            let store = &mut self.store;
            let make = self.runtime.get_func(&mut *store, "func/fs_string_from_ascii_bytes").unwrap();
            let bytes_type = make.ty(&*store).param(0).unwrap().unwrap_ref().heap_type().unwrap_concrete_array().clone();
            let pre = ArrayRefPre::new(&mut *store, bytes_type);
            let units: Vec<Val> = name.bytes().map(|byte| Val::I32(byte as i32)).collect();
            let bytes = ArrayRef::new_fixed(&mut *store, &pre, &units).unwrap();
            let mut text = [Val::AnyRef(None)];
            make.call(&mut *store, &[Val::AnyRef(Some(bytes.to_anyref())), Val::I32(name.len() as i32)], &mut text).unwrap();
            let global = self.runtime.get_global(&mut *store, "global/global_this").unwrap().get(&mut *store);
            self.runtime.get_func(&mut *store, "func/set_property_value_str").unwrap()
                .call(&mut *store, &[global, text[0].clone(), Val::AnyRef(Some(value))], &mut []).unwrap();
        }

        fn buffer(&mut self) -> Rooted<AnyRef> {
            self.accessors.buffer(&mut self.store, self.runtime).unwrap()
        }

        /// Runs `source` as a script; its output.
        fn run(&mut self, source: &str) -> String {
            let store = &mut self.store;
            let before = store.data().stdout.len();
            let unit = crate::embedding::compile_script_unit(&mut *store, source).unwrap();
            let module = Module::new(testing::engine(), &unit.wasm).unwrap();
            let entry = crate::embedding::link_script_unit(&mut *store, &unit, &module).unwrap();
            if let Err(error) = entry.call(&mut *store, &[], &mut [Val::AnyRef(None)]) {
                panic!("{error:#}\n{}", String::from_utf8_lossy(&store.data().stdout[before..]));
            }
            String::from_utf8_lossy(&store.data().stdout[before..]).into_owned()
        }

        fn memory_bytes(&mut self, range: std::ops::Range<usize>) -> Vec<u8> {
            let memory = self.page.get_memory(&mut self.store, "memory").unwrap();
            memory.data(&self.store)[range].to_vec()
        }
    }

    /// The same operations on a buffer over another module's memory and on
    /// an ordinary ArrayBuffer give the same results: every typed-array
    /// kind's element access, DataView in both byte orders, set, slice,
    /// subarray, fill, copyWithin, sort, search, ArrayBuffer slice, base64
    /// and hex. Every typed-array fast path must keep this passing.
    pub(crate) const DIFFERENTIAL: &str = r#"
var kinds = [Int8Array, Uint8Array, Uint8ClampedArray, Int16Array, Uint16Array, Int32Array, Uint32Array,
  Float16Array, Float32Array, Float64Array, BigInt64Array, BigUint64Array];
function big(K) { return K === BigInt64Array || K === BigUint64Array; }
function text(v) { var parts = []; for (var i = 0; i < v.length; i++) parts.push(String(v[i])); return parts.join(','); }
function exercise(buffer) {
  var out = [], u8 = new Uint8Array(buffer), i;
  for (i = 0; i < 8192; i++) u8[i] = (i * 37 + 11) & 255;
  out.push('length ' + buffer.byteLength);
  kinds.forEach(function (K, k) {
    var v = new K(buffer, 64 * (k + 1), 24);
    out.push(K.name + ' read ' + text(v.subarray(0, 8)));
    v[1] = big(K) ? -5n : -5.75; v[2] = big(K) ? 2n ** 40n + 7n : 1e10; v[3] = big(K) ? 0n : NaN; v[4] = big(K) ? 255n : 255.5;
    out.push(K.name + ' write ' + text(v.subarray(0, 6)) + ' ' + v.at(-1) + ' ' + v.length + ' ' + v.byteOffset);
    var copy = v.slice(2, 10); out.push(K.name + ' slice ' + text(copy) + ' ' + (copy.buffer === buffer));
    v.fill(big(K) ? 9n : 9, 10, 14); out.push(K.name + ' fill ' + text(v.subarray(8, 16)));
    v.copyWithin(16, 0, 6); out.push(K.name + ' copyWithin ' + text(v.subarray(14, 24)));
    var sorted = new K(buffer, 64 * (k + 1), 12).sort(); out.push(K.name + ' sort ' + text(sorted));
    out.push(K.name + ' search ' + v.indexOf(v[7]) + ' ' + v.includes(v[11]) + ' ' + v.lastIndexOf(v[3]) + ' ' + v.indexOf(big(K) ? 123456789n : 123456789));
  });
  // set: same kind, another kind, overlapping in one buffer, from an array.
  var a = new Int32Array(buffer, 2048, 16), b = new Int32Array(buffer, 2048 + 8, 16);
  b.set(a.subarray(0, 12)); out.push('set overlap ' + text(b));
  var f = new Float64Array(buffer, 3072, 8); f.set(new Int16Array(buffer, 3000, 8)); out.push('set kinds ' + text(f));
  var g = new Uint8Array(buffer, 4000, 8); g.set([1, 2, 300, -1]); g.set(new Uint8Array([7, 8]), 6); out.push('set array ' + text(g));
  var other = new Uint8Array(32); other.set(new Uint8Array(buffer, 100, 32)); out.push('set out ' + text(other));
  // DataView in both byte orders.
  var dv = new DataView(buffer, 5000, 64);
  dv.setInt8(0, -3); dv.setUint8(1, 250); dv.setInt16(2, -1234, true); dv.setUint16(4, 54321, false);
  dv.setInt32(6, -123456789, true); dv.setUint32(10, 3123456789, false); dv.setFloat32(14, 1.5, true);
  dv.setFloat64(18, -2.25e-300, false); dv.setBigInt64(26, -(2n ** 62n), true); dv.setBigUint64(34, 2n ** 63n + 5n, false);
  dv.setFloat16(42, 0.333, true);
  out.push('dataview ' + [dv.getInt8(0), dv.getUint8(1), dv.getInt16(2, true), dv.getInt16(2, false), dv.getUint16(4, false), dv.getUint16(4, true),
    dv.getInt32(6, true), dv.getInt32(6, false), dv.getUint32(10, false), dv.getFloat32(14, true), dv.getFloat32(14, false),
    dv.getFloat64(18, false), dv.getBigInt64(26, true), dv.getBigUint64(34, false), dv.getBigUint64(34, true), dv.getFloat16(42, true)].join(','));
  // ArrayBuffer.prototype.slice.
  var sliced = buffer.slice(5000, 5016); out.push('buffer slice ' + sliced.byteLength + ' ' + text(new Uint8Array(sliced)));
  // base64 and hex: on a view in the middle of the buffer.
  var mid = new Uint8Array(buffer, 6000, 20);
  out.push('toBase64 ' + mid.toBase64() + ' ' + mid.toBase64({alphabet: 'base64url', omitPadding: true}));
  out.push('toHex ' + mid.toHex());
  var r1 = new Uint8Array(buffer, 6100, 8).setFromBase64('AQIDBAUGBwg='); out.push('setFromBase64 ' + r1.read + ' ' + r1.written + ' ' + text(new Uint8Array(buffer, 6096, 16)));
  var r2 = new Uint8Array(buffer, 6200, 4).setFromHex('deadbeefcafe'); out.push('setFromHex ' + r2.read + ' ' + r2.written + ' ' + text(new Uint8Array(buffer, 6196, 12)));
  try { new Uint8Array(buffer, 6300, 4).setFromHex('zz'); } catch (e) { out.push('setFromHex error ' + e.name); }
  // Element paths: each kind's first and last element of an offset view,
  // out of range and inexact indices, in reads that feed arithmetic, plain
  // reads and stores (ToInt, clamping, binary16, float and BigInt
  // conversions), and DataView range errors.
  kinds.forEach(function (K, k) {
    var v = new K(buffer, 1024 + 64 * k, 5), last = v.length - 1, seen = [];
    var values = big(K) ? [-1n, 2n ** 63n + 3n, 2n ** 64n - 1n, 77n] : [-1.5, 300.7, 1e10, -0, NaN, 65504.6, 2.5, -129, 4294967297.5, 1 / 3];
    for (var pass = 0; pass < 2; pass++) {
      seen.push(readAt(v, 0), readAt(v, last), readAt(v, last + 1), readAt(v, -1), readAt(v, 1.5), readAt(v, '0'));
      if (!big(K)) seen.push(arithmeticAt(v, 0), arithmeticAt(v, last), arithmeticAt(v, last + 1));
      values.forEach(function (x) { writeAt(v, 0, x); writeAt(v, last, x); seen.push(readAt(v, 0), readAt(v, last)); });
      writeAt(v, last + 1, values[0]); writeAt(v, -1, values[0]); writeAt(v, 0.5, values[0]);
      seen.push((last + 1) in v, v[last + 1], Object.keys(v).length);
    }
    out.push(K.name + ' elements ' + seen.map(String).join(','));
  });
  var data = new DataView(buffer, 7001, 40), errors = [];
  [0, 1, 4, 7].forEach(function (j) {
    data.setUint32(j, 0x01020304 + j); data.setFloat64(j + 8, -j - 0.5, true); data.setInt16(j + 20, -2 - j, false);
    errors.push(data.getUint32(j), data.getUint32(j, true), data.getFloat64(j + 8, true), data.getFloat64(j + 8),
      data.getInt16(j + 20), data.getInt16(j + 20, true), data.getUint8(j + 20), data.getFloat32(j, true), data.getFloat16(j + 2));
  });
  [37, 40, -1, 1.5].forEach(function (j) {
    try { errors.push(data.getInt32(j)); } catch (e) { errors.push(e.name); }
    try { data.setFloat64(j, 1); errors.push('stored'); } catch (e) { errors.push(e.name); }
  });
  out.push('dataview elements ' + errors.join(','));
  // The intrinsic accessors, read in loops (their table) and once.
  var accessors = [];
  kinds.concat([DataView]).forEach(function (K, k) {
    var view = K === DataView ? new DataView(buffer, 7100, 24) : new K(buffer, 64 * (k + 1), 3);
    for (var pass = 0; pass < 2; pass++) {
      accessors.push(view.byteLength, view.byteOffset, view.buffer === buffer, view.length);
    }
  });
  out.push('accessors ' + accessors.join(','));
  // Every byte, as a checksum.
  var sum = 0; for (i = 0; i < 8192; i++) sum = (sum * 31 + u8[i]) >>> 0; out.push('checksum ' + sum);
  return out;
}
function readAt(v, j) { return v[j]; }
function arithmeticAt(v, j) { return v[j] * 2 + 1; }
function writeAt(v, j, x) { v[j] = x; }
// Views kept across the host's detach, and the same over an ordinary
// buffer that the test transfers (detaches) at that point.
function views(buffer) {
  return { typed: kinds.map(function (K) { return new K(buffer, 64, 2); }), data: new DataView(buffer, 64, 16) };
}
function afterDetach(kept) {
  var out = kept.typed.map(function (v) {
    var before = v[0], small = big(v.constructor) ? 1n : 1;
    v[0] = small;
    var line = v.constructor.name + ' ' + before + ' ' + v[0] + ' ' + v.length + ' ' + (0 in v) + ' ' + Object.keys(v).length;
    return big(v.constructor) ? line : line + ' ' + arithmeticAt(v, 0);
  });
  kept.typed.forEach(function (v) { out.push(v.constructor.name + ' accessors ' + v.byteLength + ' ' + v.byteOffset + ' ' + v.buffer.byteLength); });
  try { out.push('byteLength ' + kept.data.byteLength); } catch (e) { out.push('byteLength ' + e.name); }
  try { out.push('byteOffset ' + kept.data.byteOffset); } catch (e) { out.push('byteOffset ' + e.name); }
  out.push('buffer ' + kept.data.buffer.byteLength);
  try { kept.data.getInt8(0); out.push('getInt8'); } catch (e) { out.push('getInt8 ' + e.name); }
  try { kept.data.setFloat64(0, 1); out.push('setFloat64'); } catch (e) { out.push('setFloat64 ' + e.name); }
  return out.join('; ');
}
var external = exercise(externalBuffer), ordinary = exercise(new ArrayBuffer(externalBuffer.byteLength));
var differences = 0;
for (var line = 0; line < external.length; line++) {
  if (external[line] !== ordinary[line]) { differences++; console.log('external: ' + external[line] + '\nordinary: ' + ordinary[line]); }
}
console.log('compared ' + external.length + ' differences ' + differences);
try { externalBuffer.transfer(); console.log('transfer succeeded'); } catch (e) { console.log('transfer ' + e.name); }
console.log('first ' + text(new Uint8Array(externalBuffer, 0, 8)));
globalThis.keptView = new Uint8Array(externalBuffer, 16, 8);
globalThis.keptViews = views(externalBuffer);
globalThis.ordinaryBuffer = new ArrayBuffer(128);
globalThis.ordinaryViews = views(ordinaryBuffer);
"#;

    /// A read or write loop over a view (instructions per element are
    /// measured from outside, N passes against none):
    /// FERROSCRIPT_PROBE=external|ordinary,Uint8Array|Float64Array,read|write,N,
    /// or external|ordinary,DataView,getle|getbe|setle|setbe|getInt32|setInt32|getFloat64|setFloat64,N.
    #[test]
    #[ignore = "measurement probe; set FERROSCRIPT_PROBE"]
    fn external_buffer_loop_probe() {
        let probe = std::env::var("FERROSCRIPT_PROBE").expect("FERROSCRIPT_PROBE");
        let [target, kind, operation, passes] = probe.split(',').collect::<Vec<_>>()[..] else { panic!("{probe}") };
        // The loop is in the first script, compiled as `run` compiles it.
        let body = if operation == "read" { "sum += v[i];" } else { "v[i] = i;" };
        // A DataView reads and writes 32-bit words in either byte order
        // (operation get|set, then le|be).
        let (body, count) = match operation {
            "getle" => ("sum += v.getUint32(i << 2, true);", "(v.byteLength >> 2)"),
            "getbe" => ("sum += v.getUint32(i << 2);", "(v.byteLength >> 2)"),
            "setle" => ("v.setUint32(i << 2, i, true);", "(v.byteLength >> 2)"),
            "setbe" => ("v.setUint32(i << 2, i);", "(v.byteLength >> 2)"),
            // The same accessors with the count read once.
            "getInt32" => ("sum += v.getInt32(i << 2, true);", "n"),
            "setInt32" => ("v.setInt32(i << 2, i, true);", "n"),
            "getFloat64" => ("sum += v.getFloat64(i << 3, true);", "n"),
            "setFloat64" => ("v.setFloat64(i << 3, i, true);", "n"),
            _ => (body, "v.length"),
        };
        let initial = match operation {
            "getFloat64" | "setFloat64" => "v.byteLength >> 3",
            "getInt32" | "setInt32" => "v.byteLength >> 2",
            _ => count,
        };
        let mut fixture = Fixture::with_initial(&format!("globalThis.probe = function (buffer, passes) {{\
            var v = new {kind}(buffer), sum = 0, n = {initial};\
            for (var pass = 0; pass < passes; pass++) for (var i = 0; i < {count}; i++) {body}\
            return n * passes + ' ' + sum; }};"));
        let buffer = fixture.buffer();
        fixture.deliver("externalBuffer", buffer);
        let buffer = if target == "external" { "externalBuffer" } else { "new ArrayBuffer(externalBuffer.byteLength)" };
        let output = fixture.run(&format!("console.log('elements ' + probe({buffer}, {passes}));"));
        eprintln!("{output}");
    }

    #[test]
    fn external_buffers_behave_as_ordinary_buffers() {
        let mut fixture = Fixture::new();
        let buffer = fixture.buffer();
        fixture.deliver("externalBuffer", buffer);
        let output = fixture.run(DIFFERENTIAL);
        assert!(output.contains("differences 0"), "{output}");
        assert!(output.contains("compared 111 "), "{output}");
        assert!(output.contains("transfer TypeError"), "{output}");
        // The buffer is the memory: the host sees what the script wrote.
        let first: Vec<String> = fixture.memory_bytes(0..8).iter().map(u8::to_string).collect();
        assert!(output.contains(&format!("first {}", first.join(","))), "{output}");
        let output = fixture.run(include_str!("../tests/js/text-codec-external.js"));
        assert_eq!(output, include_str!("../tests/js/text-codec-external.stdout"));
        let output = fixture.run(include_str!("../tests/js/text-codec-runs.js"));
        assert_eq!(output, include_str!("../tests/js/text-codec-runs.stdout"));
        // Growth from the module's side, then the host detaches and makes a
        // new buffer, as WebAssembly.Memory specifies.
        let grow = fixture.page.get_typed_func::<(), i32>(&mut fixture.store, "grow").unwrap();
        assert_eq!(grow.call(&mut fixture.store, ()).unwrap(), 1);
        assert!(super::detach_external_buffer(&mut fixture.store, fixture.runtime, buffer).unwrap());
        assert!(!super::detach_external_buffer(&mut fixture.store, fixture.runtime, buffer).unwrap());
        let output = fixture.run("console.log('detached ' + externalBuffer.byteLength + ' ' + keptView.length + ' ' + keptView[0]);\
            try { new DataView(externalBuffer); } catch (e) { console.log('dataview ' + e.name); }");
        assert_eq!(output, "detached 0 0 undefined\ndataview TypeError\n");
        // Every element path and the DataView accessors on views of the
        // detached buffer, as on views of a detached ordinary buffer.
        let output = fixture.run("ordinaryBuffer.transfer();\
            var external = afterDetach(keptViews), ordinary = afterDetach(ordinaryViews);\
            console.log(external === ordinary ? 'same ' + external : 'external ' + external + '\\nordinary ' + ordinary);");
        assert!(output.starts_with("same Int8Array undefined undefined 0 false 0 NaN;"), "{output}");
        assert!(output.contains("; byteLength TypeError; byteOffset TypeError; buffer 0; getInt8 TypeError; setFloat64 TypeError"), "{output}");
        assert!(output.contains("; Float64Array accessors 0 0 0;"), "{output}");
        let grown = fixture.buffer();
        fixture.deliver("externalBuffer", grown);
        let output = fixture.run("var grown = new Uint8Array(externalBuffer); console.log('grown ' + externalBuffer.byteLength + ' ' + grown[16] + ' ' + grown[131071]);\
            grown[131071] = 77;");
        let kept = fixture.memory_bytes(16..17)[0];
        assert_eq!(output, format!("grown 131072 {kept} 0\n"));
        assert_eq!(fixture.memory_bytes(131071..131072), [77]);
    }
}
