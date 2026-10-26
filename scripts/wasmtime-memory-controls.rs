// Standalone probe against the project's pinned Wasmtime rlib.
// Linux with 4 KiB OS pages; see examples/http/allocator-comparison.md.
use std::io::{Read, Seek, SeekFrom};
use wasmtime::{Config, Engine, Instance, Module, ResourceLimiter, Store};
#[derive(Default)]
struct Limit {
    maximum: usize,
    denied: u64,
}
impl ResourceLimiter for Limit {
    fn memory_growing(
        &mut self,
        _current: usize,
        desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        let ok = desired <= self.maximum;
        if !ok {
            self.denied += 1;
        }
        Ok(ok)
    }
    fn table_growing(
        &mut self,
        _current: usize,
        _desired: usize,
        _maximum: Option<usize>,
    ) -> wasmtime::Result<bool> {
        Ok(true)
    }
}
fn resident(base: usize, bytes: usize) -> std::io::Result<usize> {
    let mut f = std::fs::File::open("/proc/self/pagemap")?;
    f.seek(SeekFrom::Start((base / 4096 * 8) as u64))?;
    let mut data = vec![0u8; bytes.div_ceil(4096) * 8];
    f.read_exact(&mut data)?;
    Ok(data
        .chunks_exact(8)
        .filter(|x| u64::from_ne_bytes((*x).try_into().unwrap()) & (1 << 63) != 0)
        .count()
        * 4096)
}
fn main() -> wasmtime::Result<()> {
    let keep: usize = std::env::args()
        .nth(1)
        .unwrap_or("65536".into())
        .parse()
        .unwrap();
    let mut config = Config::new();
    config.gc_heap_initial_size(1024 * 1024);
    let engine = Engine::new(&config)?;
    let module = Module::new(
        &engine,
        r#"(module
   (type $a (array (mut i32))) (type $s (struct (field i32)))
   (global $large (mut (ref null $a)) (ref.null $a))
   (global $marker (mut (ref null $s)) (ref.null $s))
   (memory (export "memory") 1)
   (func (export "init") i32.const 42 struct.new $s global.set $marker)
   (func (export "allocate") (param i32) local.get 0 array.new_default $a global.set $large)
   (func (export "drop_large") ref.null $a global.set $large)
   (func (export "marker") (result i32) global.get $marker ref.as_non_null struct.get $s 0)
   (func (export "grow_linear") (param i32) (result i32) local.get 0 memory.grow))"#,
    )?;
    let mut store = Store::new(
        &engine,
        Limit {
            maximum: 4 * 1024 * 1024,
            denied: 0,
        },
    );
    store.limiter(|l| l);
    let instance = Instance::new(&mut store, &module, &[])?;
    instance
        .get_typed_func::<(), ()>(&mut store, "init")?
        .call(&mut store, ())?;
    let allocate = instance.get_typed_func::<i32, ()>(&mut store, "allocate")?;
    let marker = instance.get_typed_func::<(), i32>(&mut store, "marker")?;
    allocate.call(&mut store, 300_000)?;
    assert_eq!(marker.call(&mut store, ())?, 42);
    let error = allocate.call(&mut store, 2_000_000).unwrap_err();
    assert!(store.gc_heap_capacity() <= 4 * 1024 * 1024);
    assert!(store.data().denied > 0);
    assert_eq!(marker.call(&mut store, ())?, 42);
    let linear = instance.get_typed_func::<i32, i32>(&mut store, "grow_linear")?;
    assert_eq!(linear.call(&mut store, 64)?, -1);
    let cap = store.gc_heap_capacity();
    let base = store.gc_heap_base_address();
    let before = resident(base, cap).unwrap();
    store.gc(None)?;
    let while_live = store.reclaim_gc_heap_pages(keep)?;
    assert_eq!(marker.call(&mut store, ())?, 42);
    let live_resident = resident(base, cap).unwrap();
    instance
        .get_typed_func::<(), ()>(&mut store, "drop_large")?
        .call(&mut store, ())?;
    store.gc(None)?;
    let after_gc = resident(base, cap).unwrap();
    let advised = store.reclaim_gc_heap_pages(keep)?;
    let after = resident(base, cap).unwrap();
    assert!(after < after_gc);
    assert_eq!(store.gc_heap_capacity(), cap);
    assert_eq!(marker.call(&mut store, ())?, 42);
    allocate.call(&mut store, 1000)?;
    assert_eq!(marker.call(&mut store, ())?, 42);
    println!(
        "{{\"keep_bytes_per_space\":{keep},\"per_memory_cap_bytes\":4194304,\"gc_capacity_bytes\":{cap},\"denied_growths\":{},\"gc_resident_before_bytes\":{before},\"while_live_discard_submitted_bytes\":{while_live},\"gc_resident_live_bytes\":{live_resident},\"gc_resident_after_collect_bytes\":{after_gc},\"discard_submitted_bytes\":{advised},\"gc_resident_after_discard_bytes\":{after},\"state_preserved\":true,\"resumed_allocation\":true}}",
        store.data().denied
    );
    eprintln!("Expected over-limit guest error: {error:#}");
    Ok(())
}
