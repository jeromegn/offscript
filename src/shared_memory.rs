//! SharedArrayBuffer data in a shared linear memory (docs/atomics.md).
//!
//! Wasm GC objects cannot cross threads and a Wasmtime `Store` is
//! single-threaded, so a SharedArrayBuffer's data block lives in a shared
//! memory that every agent of a cluster imports through a small accessor
//! module; each agent's SharedArrayBuffer object is its own GC wrapper
//! around a handle to the block.

#[cfg(test)]
mod tests {
    use wasmtime::{Engine, Instance, MemoryType, Module, SharedMemory, Store};

    const WAT: &str = r#"(module
      (type $bytes (array (mut i8)))
      (type $box (struct (field (mut anyref))))
      (tag $e (param anyref))
      (import "env" "shared" (memory $s 1 65536 shared))
      (memory $own 1)
      (func (export "add") (param i32 i32) (result i32)
        local.get 0 local.get 1 i32.atomic.rmw.add $s)
      (func (export "add64") (param i32 i64) (result i64)
        local.get 0 local.get 1 i64.atomic.rmw.add $s)
      (func (export "load") (param i32) (result i32)
        local.get 0 i32.atomic.load $s)
      (func (export "wait") (param i32 i32 i64) (result i32)
        local.get 0 local.get 1 local.get 2 memory.atomic.wait32 $s)
      (func (export "notify") (param i32 i32) (result i32)
        local.get 0 local.get 1 memory.atomic.notify $s)
      ;; GC allocation, exceptions and a private memory alongside the shared one.
      (func (export "gc") (param i32) (result i32) (local $b (ref null $bytes)) (local $i i32)
        (local.set $b (array.new_default $bytes (local.get 0)))
        (loop $l
          (array.set $bytes (local.get $b) (local.get $i) (i32.load8_u $s (local.get $i)))
          (local.set $i (i32.add (local.get $i) (i32.const 1)))
          (br_if $l (i32.lt_u (local.get $i) (local.get 0))))
        (i32.store $own (i32.const 0) (i32.const 7))
        (block $caught (result anyref)
          (try_table (catch $e $caught)
            (throw $e (struct.new $box (ref.i31 (i32.const 3)))))
          unreachable)
        ref.cast (ref $box) struct.get $box 0 ref.cast (ref i31) i31.get_s
        (array.len (local.get $b)) i32.add
        (i32.load $own (i32.const 0)) i32.add)
    )"#;

    #[test]
    fn wasmtime_shares_memory_next_to_gc_across_threads() {
        let mut config = crate::host::runtime_config();
        config.wasm_threads(true).shared_memory(true);
        let engine = Engine::new(&config).unwrap();
        let memory = SharedMemory::new(&engine, MemoryType::shared(1, 65536)).unwrap();
        let module = Module::new(&engine, WAT).unwrap();
        let spawn = |memory: SharedMemory, body: fn(&mut Store<()>, &Instance) -> i64| {
            let engine = engine.clone();
            let module = module.clone();
            std::thread::spawn(move || {
                let mut store = Store::new(&engine, ());
                let instance = Instance::new(&mut store, &module, &[memory.into()]).unwrap();
                body(&mut store, &instance)
            })
        };
        let waiter = spawn(memory.clone(), |store, instance| {
            let wait = instance.get_typed_func::<(i32, i32, i64), i32>(&mut *store, "wait").unwrap();
            wait.call(&mut *store, (64, 0, 10_000_000_000)).unwrap() as i64
        });
        // Wait until the waiter is parked, then wake it from another store.
        let waker = spawn(memory.clone(), |store, instance| {
            let notify = instance.get_typed_func::<(i32, i32), i32>(&mut *store, "notify").unwrap();
            let add = instance.get_typed_func::<(i32, i32), i32>(&mut *store, "add").unwrap();
            let add64 = instance.get_typed_func::<(i32, i64), i64>(&mut *store, "add64").unwrap();
            let gc = instance.get_typed_func::<i32, i32>(&mut *store, "gc").unwrap();
            for i in 0..1000 { add.call(&mut *store, (0, i)).unwrap(); }
            add64.call(&mut *store, (8, 1 << 40)).unwrap();
            assert_eq!(gc.call(&mut *store, 16).unwrap(), 3 + 16 + 7);
            let start = std::time::Instant::now();
            loop {
                let woken = notify.call(&mut *store, (64, 1)).unwrap();
                if woken == 1 { return 1; }
                assert!(start.elapsed().as_secs() < 10, "waiter never parked");
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
        });
        assert_eq!(waker.join().unwrap(), 1);
        assert_eq!(waiter.join().unwrap(), 0, "woken by notify");
        let data = memory.data();
        let word = unsafe { std::ptr::read_volatile(data[0].get() as *const u32) };
        assert_eq!(word, (0..1000).sum::<u32>());
        let wide = unsafe { std::ptr::read_volatile(data[8].get() as *const u64) };
        assert_eq!(wide, 1 << 40);
    }
}
