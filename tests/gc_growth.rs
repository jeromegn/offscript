use wasmtime::{Collector, Config, Engine, Module, Store, StoreLimitsBuilder};

// Retain just over half of one copying semi-space, then repeatedly allocate
// short-lived objects. Keeping the heap fixed here makes collection frequency
// depend sharply on small changes to the live set. The engine should grow to
// leave headroom, while continuing to work if the embedder denies that growth.
fn retained_data_survives_churn(
    limit_growth: bool,
    target: u8,
    minimum: usize,
) -> wasmtime::Result<usize> {
    retained_data_survives_churn_growing(limit_growth, target, minimum, None)
}

fn retained_data_survives_churn_growing(
    limit_growth: bool,
    target: u8,
    minimum: usize,
    growth: Option<u8>,
) -> wasmtime::Result<usize> {
    retained_data_survives_churn_with(limit_growth, |store| {
        store.set_gc_heap_target_utilization_above(target, minimum)?;
        store.set_gc_heap_growth_target(growth)
    })
}

fn retained_data_survives_churn_with(
    limit_growth: bool,
    configure: impl FnOnce(&mut Store<wasmtime::StoreLimits>) -> wasmtime::Result<()>,
) -> wasmtime::Result<usize> {
    const INITIAL: usize = 512 * 1024;
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .collector(Collector::Copying)
        .gc_heap_initial_size(INITIAL as u64);
    let engine = Engine::new(&config)?;
    let module = Module::new(
        &engine,
        r#"(module
            (type $Data (array (mut i32)))
            (type $Node (struct (field i32)))
            (global $data (mut (ref null $Data)) (ref.null $Data))
            (global $scratch (mut (ref null $Node)) (ref.null $Node))
            (func (export "run") (result i32) (local $i i32)
                i32.const 73
                i32.const 32768
                array.new $Data
                global.set $data
                loop $churn
                    local.get $i
                    struct.new $Node
                    global.set $scratch
                    local.get $i
                    i32.const 1
                    i32.add
                    local.tee $i
                    i32.const 100000
                    i32.lt_u
                    br_if $churn
                end
                global.get $data
                ref.as_non_null
                i32.const 32767
                array.get $Data
                global.get $scratch
                ref.as_non_null
                struct.get $Node 0
                i32.add))"#,
    )?;
    let limit = if limit_growth { INITIAL } else { 4 * INITIAL };
    let mut store = Store::new(
        &engine,
        StoreLimitsBuilder::new().memory_size(limit).build(),
    );
    store.limiter(|limit| limit);
    configure(&mut store)?;
    let instance = wasmtime::Instance::new(&mut store, &module, &[])?;
    let run = instance.get_typed_func::<(), i32>(&mut store, "run")?;
    assert_eq!(run.call(&mut store, ())?, 100072);
    Ok(store.gc_heap_capacity())
}

#[test]
fn copying_heap_leaves_room_for_transient_allocations() -> wasmtime::Result<()> {
    let capacity = retained_data_survives_churn(false, 50, 0)?;
    assert!(capacity > 512 * 1024, "heap did not grow: {capacity}");
    Ok(())
}

#[test]
fn copying_heap_collects_when_growth_is_limited() -> wasmtime::Result<()> {
    assert_eq!(retained_data_survives_churn(true, 50, 0)?, 512 * 1024);
    Ok(())
}

#[test]
fn higher_utilization_reuses_capacity_without_a_hard_limit() -> wasmtime::Result<()> {
    assert_eq!(retained_data_survives_churn(false, 75, 0)?, 512 * 1024);
    Ok(())
}

#[test]
fn idle_discard_preserves_partial_pages_roots_and_future_collections() -> wasmtime::Result<()> {
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .collector(Collector::Copying)
        .gc_heap_initial_size(8 * 1024 * 1024);
    let engine = Engine::new(&config)?;
    let module = Module::new(
        &engine,
        r#"(module
      (type $Bytes (array (mut i8)))
      (global $kept (mut (ref null $Bytes)) (ref.null $Bytes))
      (func (export "init")
        i32.const 73 i32.const 8193 array.new $Bytes global.set $kept)
      (func (export "churn") (param $size i32) (local $i i32)
        loop $again
          i32.const 42 local.get $size array.new $Bytes drop
          local.get $i i32.const 1 i32.add local.tee $i
          i32.const 30 i32.lt_u br_if $again
        end)
      (func (export "check") (result i32) (local $i i32)
        loop $again
          global.get $kept ref.as_non_null local.get $i array.get_u $Bytes
          i32.const 73 i32.ne if unreachable end
          local.get $i i32.const 1 i32.add local.tee $i
          i32.const 8193 i32.lt_u br_if $again
        end i32.const 1))"#,
    )?;
    let mut store = Store::new(&engine, ());
    assert_eq!(store.reclaim_gc_heap_pages(0)?, 0);
    assert!(store.set_gc_heap_target_utilization(0).is_err());
    assert!(store.set_gc_heap_target_utilization(100).is_err());
    let instance = wasmtime::Instance::new(&mut store, &module, &[])?;
    instance
        .get_typed_func::<(), ()>(&mut store, "init")?
        .call(&mut store, ())?;
    let churn = instance.get_typed_func::<i32, ()>(&mut store, "churn")?;
    let check = instance.get_typed_func::<(), i32>(&mut store, "check")?;
    // Exercise both semi-spaces, partial live pages, reuse and later growth.
    for size in [256 * 1024, 1024 * 1024, 5 * 1024 * 1024] {
        churn.call(&mut store, size)?;
        for _ in 0..4 {
            store.gc(None)?;
            let capacity = store.gc_heap_capacity();
            let discarded = store.reclaim_gc_heap_pages(65536)?;
            #[cfg(target_os = "linux")]
            assert!(discarded > capacity / 2, "{discarded}/{capacity}");
            assert_eq!(store.gc_heap_capacity(), capacity);
            assert_eq!(check.call(&mut store, ())?, 1);
            assert_eq!(store.reclaim_gc_heap_pages(usize::MAX)?, 0);
        }
    }
    Ok(())
}

#[test]
fn expired_live_set_does_not_force_growth_after_required_collection() -> wasmtime::Result<()> {
    const INITIAL: usize = 512 * 1024;
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .collector(Collector::Copying)
        .gc_heap_initial_size(INITIAL as u64);
    let engine = Engine::new(&config)?;
    let module = Module::new(
        &engine,
        r#"(module
        (type $Data (array (mut i32)))
        (type $Node (struct (field i32)))
        (global $data (mut (ref null $Data)) (ref.null $Data))
        (global $scratch (mut (ref null $Node)) (ref.null $Node))
        (func (export "retain")
            i32.const 73 i32.const 32768 array.new $Data global.set $data)
        (func (export "release_and_churn") (result i32) (local $i i32)
            ref.null $Data global.set $data
            loop $churn
                local.get $i struct.new $Node global.set $scratch
                local.get $i i32.const 1 i32.add local.tee $i
                i32.const 100000 i32.lt_u br_if $churn
            end
            global.get $scratch ref.as_non_null struct.get $Node 0))"#,
    )?;
    let mut store = Store::new(&engine, ());
    let instance = wasmtime::Instance::new(&mut store, &module, &[])?;
    instance
        .get_typed_func::<(), ()>(&mut store, "retain")?
        .call(&mut store, ())?;
    store.gc(None)?; // Dense live set, copying space now requires GC before growth.
    assert!(store.gc_heap_allocated_bytes() > INITIAL / 4);
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "release_and_churn")?
            .call(&mut store, ())?,
        99999
    );
    assert_eq!(store.gc_heap_capacity(), INITIAL);
    Ok(())
}

#[test]
fn utilization_threshold_preserves_small_heap_headroom() -> wasmtime::Result<()> {
    assert_eq!(
        retained_data_survives_churn(false, 75, 1024 * 1024)?,
        1024 * 1024
    );
    Ok(())
}

// The retained array is about a quarter of the 512 KiB heap, so the copying
// collector's reserve makes it half: the heap grows. Doubling makes it 1 MiB;
// growing toward the live set makes it just large enough that the live set
// with its reserve uses a third of it.
#[test]
fn proportional_growth_sizes_the_heap_from_the_live_set() -> wasmtime::Result<()> {
    assert_eq!(retained_data_survives_churn_growing(false, 50, 0, None)?, 1024 * 1024);
    let capacity = retained_data_survives_churn_growing(false, 50, 0, Some(33))?;
    assert!(
        capacity > 3 * 2 * 131_072 && capacity < 1024 * 1024,
        "capacity {capacity}"
    );
    let mut store = Store::new(&Engine::default(), ());
    assert!(store.set_gc_heap_growth_target(Some(0)).is_err());
    assert!(store.set_gc_heap_growth_target(Some(100)).is_err());
    store.set_gc_heap_growth_target(None)?;
    Ok(())
}

// The same retained array (about 128 KiB live) under the live-set policy:
// with the default, a small live set gets three times itself per semi-space
// like the 33% growth target; a policy already tight at this size (150%)
// leaves the 512 KiB heap as it is; and a cap stops growth.
#[test]
fn live_policy_tightens_with_the_live_set_and_obeys_its_cap() -> wasmtime::Result<()> {
    let generous = retained_data_survives_churn_with(false, |store| {
        ferroscript::configure_gc_heap_policy(store, ferroscript::GcHeapPolicy::default())
    })?;
    assert!(
        generous > 3 * 2 * 131_072 && generous < 1024 * 1024,
        "capacity {generous}"
    );
    let tight = ferroscript::GcHeapPolicy {
        small_ratio_percent: 150,
        small_live_bytes: 0,
        large_ratio_percent: 150,
        large_live_bytes: 0,
        max_capacity_bytes: None,
    };
    let capacity = retained_data_survives_churn_with(false, |store| {
        ferroscript::configure_gc_heap_policy(store, tight)
    })?;
    assert_eq!(capacity, 512 * 1024);
    let capped = ferroscript::GcHeapPolicy {
        max_capacity_bytes: Some(512 * 1024),
        ..Default::default()
    };
    let capacity = retained_data_survives_churn_with(false, |store| {
        ferroscript::configure_gc_heap_policy(store, capped)
    })?;
    assert_eq!(capacity, 512 * 1024);
    let mut store = Store::new(&Engine::default(), ());
    let invalid = ferroscript::GcHeapPolicy { large_ratio_percent: 100, ..Default::default() };
    assert!(ferroscript::configure_gc_heap_policy(&mut store, invalid).is_err());
    Ok(())
}
