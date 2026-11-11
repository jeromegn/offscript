//! ArrayBuffers over memory that another module owns (`ExternalBytes`,
//! docs/typedarray-storage.md), such as a `WebAssembly.Memory` that a browser
//! host instantiated in the same store as the runtime.
//!
//! The runtime cannot address another instance's memory, and a host call per
//! element would cost far more than the access. So the host instantiates one
//! small module per memory, on that memory and the runtime's own, and gives
//! the runtime its functions: element access is then a call between two Wasm
//! modules, and copies to and from the runtime's storage are bulk operations.
use anyhow::{Context, Result, ensure};
use std::sync::Mutex;
use wasmtime::{AnyRef, AsContextMut, Engine, Func, Instance, Linker, Memory, Module, Rooted, Val};

/// The accessors of one memory. Offsets are the runtime's, already checked
/// against the buffer's length, which the host keeps within the memory.
const ACCESSORS: &str = r#"(module
  (type $bytes (array (mut i8)))
  (import "ferroscript" "memory" (memory $runtime 0))
  (import "external" "memory" (memory $external 0))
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
    (local $i i32)
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $i) (local.get $count)))
        (array.set $bytes (local.get $bytes) (i32.add (local.get $index) (local.get $i))
          (i32.load8_u $external (i32.add (local.get $offset) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $next))))
  (func (export "write") (param $bytes (ref $bytes)) (param $index i32) (param $offset i32) (param $count i32)
    (local $i i32)
    (block $done
      (loop $next
        (br_if $done (i32.ge_u (local.get $i) (local.get $count)))
        (i32.store8 $external (i32.add (local.get $offset) (local.get $i))
          (array.get_u $bytes (local.get $bytes) (i32.add (local.get $index) (local.get $i))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $next)))))"#;

/// The order of `fs_external_buffer`'s function parameters.
const EXPORTS: [&str; 8] = ["load", "store", "copy_out", "copy_in", "shift", "fill", "read", "write"];

/// The accessor module is a few hundred bytes of trusted code; compile it once
/// per engine.
fn accessors(engine: &Engine) -> Result<Module> {
    static COMPILED: Mutex<Vec<(Engine, Module)>> = Mutex::new(Vec::new());
    let mut compiled = COMPILED.lock().unwrap();
    if let Some((_, module)) = compiled.iter().find(|(known, _)| Engine::same(known, engine)) {
        return Ok(module.clone());
    }
    let module = Module::new(engine, ACCESSORS).map_err(|error| anyhow::anyhow!("{error:#}"))?;
    compiled.push((engine.clone(), module.clone()));
    Ok(module)
}

/// One memory's accessors. A store keeps every instance until it is dropped,
/// so make these once per memory and every buffer of that memory from them.
#[derive(Clone, Copy)]
pub struct ExternalMemory {
    memory: Memory,
    functions: [Func; 8],
}

impl ExternalMemory {
    /// The accessors of `memory`, which belongs to `runtime`'s store.
    pub fn new<T: 'static>(
        mut store: impl AsContextMut<Data = T>,
        runtime: Instance,
        memory: Memory,
    ) -> Result<Self> {
        let mut store = store.as_context_mut();
        let convert = |error: wasmtime::Error| anyhow::anyhow!("{error:#}");
        let own = runtime.get_memory(&mut store, "memory").context("runtime memory")?;
        let engine = store.engine().clone();
        let mut linker = Linker::new(&engine);
        linker.define(&store, "ferroscript", "memory", own).map_err(convert)?;
        linker.define(&store, "external", "memory", memory).map_err(convert)?;
        let instance = linker.instantiate(&mut store, &accessors(&engine)?).map_err(convert)?;
        let mut functions = Vec::with_capacity(EXPORTS.len());
        for name in EXPORTS {
            functions.push(instance.get_func(&mut store, name).with_context(|| format!("external accessor {name}"))?);
        }
        Ok(Self { memory, functions: functions.try_into().ok().context("external accessors")? })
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
        let length = i32::try_from(self.memory.data_size(&store))
            .ok()
            .context("external memory is larger than an ArrayBuffer")?;
        let create = runtime
            .get_func(&mut store, "func/fs_external_buffer")
            .context("this runtime has no external buffers")?;
        let mut arguments = vec![Val::I32(length)];
        arguments.extend(self.functions.iter().map(|function| Val::FuncRef(Some(*function))));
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
        .get_func(&mut store, "func/fs_external_detach")
        .context("this runtime has no external buffers")?;
    let mut detached = [Val::I32(0)];
    detach
        .call(&mut store, &[Val::AnyRef(Some(buffer))], &mut detached)
        .map_err(|error| anyhow::anyhow!("{error:#}"))?;
    ensure!(matches!(detached[0], Val::I32(_)), "external detach result");
    Ok(matches!(detached[0], Val::I32(1)))
}
