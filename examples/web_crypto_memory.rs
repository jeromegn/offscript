//! Runtime-only Web Crypto memory phases. Build with scripts/agent-cargo.sh.
//! Usage: web_crypto_memory off|on [input bytes]. Compilation precedes samples.
#[path = "tier0/support.rs"]
mod support;
use anyhow::{Context, Result, ensure};
use ferroscript::{
    embedding,
    lazy::LazyOptions,
    units::{self, Variant},
};
use support::{Host, error, linker};
use wasmtime::{Engine, Store, Val};

// Count requested live Rust allocation bytes; mappings and allocator metadata
// are reported separately through RSS/GC/linear-memory measurements.
mod allocations {
    use std::{
        alloc::{GlobalAlloc, Layout},
        sync::atomic::{AtomicUsize, Ordering},
    };
    static LIVE: AtomicUsize = AtomicUsize::new(0);
    static BASE: ferroscript::native_allocator::NativeAllocator =
        ferroscript::native_allocator::NATIVE_ALLOCATOR;
    pub struct Meter;
    #[global_allocator]
    static ALLOCATOR: Meter = Meter;
    pub fn live() -> usize {
        LIVE.load(Ordering::Relaxed)
    }
    unsafe impl GlobalAlloc for Meter {
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let p = unsafe { BASE.alloc(layout) };
            if !p.is_null() {
                LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            }
            p
        }
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let p = unsafe { BASE.alloc_zeroed(layout) };
            if !p.is_null() {
                LIVE.fetch_add(layout.size(), Ordering::Relaxed);
            }
            p
        }
        unsafe fn dealloc(&self, p: *mut u8, layout: Layout) {
            LIVE.fetch_sub(layout.size(), Ordering::Relaxed);
            unsafe { BASE.dealloc(p, layout) };
        }
        unsafe fn realloc(&self, p: *mut u8, layout: Layout, size: usize) -> *mut u8 {
            let q = unsafe { BASE.realloc(p, layout, size) };
            if !q.is_null() {
                if size >= layout.size() {
                    LIVE.fetch_add(size - layout.size(), Ordering::Relaxed);
                } else {
                    LIVE.fetch_sub(layout.size() - size, Ordering::Relaxed);
                }
            }
            q
        }
    }
    #[cfg(all(feature = "jemalloc", target_os = "linux"))]
    mod configuration {
        #[repr(transparent)]
        struct Config(*const std::ffi::c_char);
        unsafe impl Sync for Config {}
        #[used]
        #[unsafe(export_name = "_rjem_malloc_conf")]
        static CONFIG: Config = Config(c"background_thread:true,max_background_threads:1,dirty_decay_ms:1000,muzzy_decay_ms:1000,oversize_threshold:4194304".as_ptr());
    }
}
fn status() -> serde_json::Value {
    let mut values = std::collections::BTreeMap::new();
    for line in std::fs::read_to_string("/proc/self/status")
        .unwrap_or_default()
        .lines()
    {
        if let Some((key, value)) = line.split_once(':') {
            if matches!(key, "VmRSS" | "VmHWM" | "RssAnon" | "RssFile") {
                if let Some(value) = value
                    .split_whitespace()
                    .next()
                    .and_then(|s| s.parse::<usize>().ok())
                {
                    values.insert(key.to_owned(), value * 1024);
                }
            }
        }
    }
    serde_json::json!(values)
}
fn sample(phase: &str, store: Option<&Store<Host>>, memory: Option<wasmtime::Memory>) {
    let allocated = allocations::live();
    let gc_live = store.map(|s| s.gc_heap_allocated_bytes());
    let gc_capacity = store.map(|s| s.gc_heap_capacity());
    let linear = store.zip(memory).map(|(s, m)| m.data_size(s));
    println!(
        "{}",
        serde_json::json!({"phase":phase,"process_bytes":status(),
        "rust_live_allocation_bytes":allocated,"gc_live_bytes":gc_live,
        "gc_capacity_bytes":gc_capacity,"linear_capacity_bytes":linear})
    );
}
fn prepare(store: &mut Store<Host>, engine: &Engine, source: &str) -> Result<wasmtime::Func> {
    let unit = embedding::compile_script_unit(store, source)?;
    let module = units::quick_module(engine, &unit.wasm)?;
    embedding::link_script_unit(store, &unit, &module)
}
fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    let on = args.get(1).context("off|on [input bytes]")? == "on";
    let bytes: usize = args.get(2).map(|s| s.parse()).transpose()?.unwrap_or(64);
    let options = ferroscript::JavascriptOptions {
        web_crypto: on,
        ..Default::default()
    };
    ferroscript::set_wat_text(false);
    let engine = Engine::new(&ferroscript::runtime_config()).map_err(error)?;
    let runtime = units::runtime(Variant::Script, options)?;
    let base = units::runtime_module(
        &engine,
        Variant::Script,
        options,
        &runtime.manifest.id,
        || Ok(runtime.wasm.clone()),
    )?;
    let empty = runtime.compile_lazy_program(
        &["", "__fsDrain();"],
        &LazyOptions {
            tier_threshold: Some(u32::MAX),
            batch_bytes: 1,
            ..Default::default()
        },
    )?;
    let module = units::quick_module(&engine, &empty.wasm)?;
    let linker = linker(&engine)?;
    ferroscript::target::release_preparation_memory();
    let _ = std::io::stdout();
    sample("before-store", None, None);
    let mut store = Store::new(&engine, Host::default());
    store.set_epoch_deadline(1);
    ferroscript::configure_gc_heap(&mut store);
    let (instance, unit) =
        units::instantiate(&mut store, &linker, &base, &module).map_err(error)?;
    embedding::enable_dynamic(&mut store, instance, Variant::Script, options)?;
    let memory = instance.get_memory(&mut store, "memory");
    ensure!(
        unit.get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
            .map_err(error)?
            .call(&mut store, ())
            .map_err(error)?
            == 0,
        "empty failed"
    );
    store.gc(None).map_err(error)?;
    sample("empty-after-gc", Some(&store), memory);
    if !on {
        return Ok(());
    }
    let setup = prepare(
        &mut store,
        &engine,
        &format!("globalThis.input=new Uint8Array({bytes});globalThis.output=null;"),
    )?;
    let digest = prepare(
        &mut store,
        &engine,
        "crypto.subtle.digest('SHA-256',input).then(x=>{globalThis.output=x;});__fsDrain();",
    )?;
    setup
        .call(&mut store, &[], &mut [Val::AnyRef(None)])
        .map_err(error)?;
    store.gc(None).map_err(error)?;
    ferroscript::target::release_preparation_memory();
    sample("input-ready-before-first-digest", Some(&store), memory);
    let before = status();
    // Reset only this process's RSS high-water mark, after all compilation and
    // input allocation. This does not signal or alter any process or cgroup.
    std::fs::write("/proc/self/clear_refs", b"5")?;
    digest
        .call(&mut store, &[], &mut [Val::AnyRef(None)])
        .map_err(error)?;
    let after = status();
    println!(
        "{}",
        serde_json::json!({"phase":"first-digest-rss-window","input_bytes":bytes,
        "before_bytes":before,"after_bytes":after})
    );
    sample("first-digest-before-gc", Some(&store), memory);
    store.gc(None).map_err(error)?;
    sample("first-digest-after-gc", Some(&store), memory);
    let verify = prepare(&mut store, &engine, "console.log(output.byteLength);")?;
    verify
        .call(&mut store, &[], &mut [Val::AnyRef(None)])
        .map_err(error)?;
    ensure!(store.data().output == b"32\n", "digest did not settle");
    let drop_data = prepare(
        &mut store,
        &engine,
        "globalThis.input=null;globalThis.output=null;",
    )?;
    drop_data
        .call(&mut store, &[], &mut [Val::AnyRef(None)])
        .map_err(error)?;
    store.gc(None).map_err(error)?;
    sample("input-and-result-released-after-gc", Some(&store), memory);
    Ok(())
}
fn main() -> Result<()> {
    ferroscript::target::on_compiler_thread("web-crypto-memory", |_| run())
}
