//! Native cache regressions live in the existing library test binary. They use
//! tiny Wasm modules so context changes can be isolated from source lowering.
use std::{
    borrow::Cow,
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicUsize, Ordering::Relaxed},
    },
};
use wasmtime::{CacheStore, Config, Engine, Inlining, Instance, Module, Store};

#[derive(Debug, Default)]
struct Cache {
    entries: Mutex<HashMap<Vec<u8>, Vec<u8>>>,
    index_hits: AtomicUsize,
    index_writes: AtomicUsize,
}
impl CacheStore for Cache {
    fn get(&self, key: &[u8]) -> Option<Cow<'_, [u8]>> {
        let value = self.entries.lock().unwrap().get(key)?.clone();
        if value.starts_with(b"FSWASM1\0") {
            self.index_hits.fetch_add(1, Relaxed);
        }
        Some(Cow::Owned(value))
    }
    fn insert(&self, key: &[u8], value: Vec<u8>) -> bool {
        if value.starts_with(b"FSWASM1\0") {
            self.index_writes.fetch_add(1, Relaxed);
        }
        self.entries.lock().unwrap().insert(key.to_vec(), value);
        true
    }
}
fn config(cache: &Arc<Cache>) -> Config {
    let mut config = crate::runtime_config();
    config
        .compiler_inlining(Inlining::No)
        .parallel_compilation(false);
    config
        .enable_incremental_compilation(cache.clone())
        .unwrap();
    config
}
fn compile(engine: &Engine, wat: &str) -> Module {
    Module::new(engine, wat).unwrap()
}
fn miss_after(a: &str, b: &str) {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    compile(&engine, a);
    assert_eq!(cache.index_writes.load(Relaxed), 1);
    compile(&engine, a);
    assert_eq!(cache.index_hits.load(Relaxed), 1, "identical body must hit");
    compile(&engine, b);
    assert_eq!(
        cache.index_hits.load(Relaxed),
        1,
        "changed dependency must miss"
    );
    assert_eq!(cache.index_writes.load(Relaxed), 2);
}
#[test]
fn function_cache_rejects_changed_callee_signature_and_global_type() {
    miss_after(
        "(module (import \"m\" \"callee\" (func)) (func (export \"f\") unreachable call 0 unreachable))",
        "(module (import \"m\" \"callee\" (func (param i64) (result f64))) (func (export \"f\") unreachable call 0 unreachable))",
    );
    miss_after(
        "(module (import \"m\" \"g\" (global i32)) (func (export \"f\") global.get 0 drop))",
        "(module (import \"m\" \"g\" (global i64)) (func (export \"f\") global.get 0 drop))",
    );
}
#[test]
fn function_cache_rejects_changed_gc_layout_and_type_renumbering() {
    miss_after(
        "(module (type (struct (field i32))) (func (export \"f\") ref.null 0 drop))",
        "(module (type (struct (field i64))) (func (export \"f\") ref.null 0 drop))",
    );
    // The same encoded ref.null 0 names a different structural type; the old
    // type still exists at index 1. Never treat interned numbering as stable.
    miss_after(
        "(module (type (struct (field i32))) (type (struct (field f64))) (func (export \"f\") ref.null 0 drop))",
        "(module (type (struct (field f64))) (type (struct (field i32))) (func (export \"f\") ref.null 0 drop))",
    );
}
#[test]
fn function_cache_rejects_changed_collector_opt_level_and_epoch() {
    let cache = Arc::new(Cache::default());
    let source =
        "(module (type (struct (field i32))) (func (export \"f\") struct.new_default 0 drop))";
    for (collector, opt, epoch) in [
        (
            wasmtime::Collector::Copying,
            wasmtime::OptLevel::None,
            false,
        ),
        (
            wasmtime::Collector::Generational,
            wasmtime::OptLevel::None,
            false,
        ),
        (
            wasmtime::Collector::Generational,
            wasmtime::OptLevel::Speed,
            false,
        ),
        (
            wasmtime::Collector::Generational,
            wasmtime::OptLevel::Speed,
            true,
        ),
    ] {
        let mut config = config(&cache);
        config
            .collector(collector)
            .cranelift_opt_level(opt)
            .epoch_interruption(epoch);
        let engine = Engine::new(&config).unwrap();
        let before = cache.index_hits.load(Relaxed);
        compile(&engine, source);
        assert_eq!(cache.index_hits.load(Relaxed), before);
        compile(&engine, source);
        assert_eq!(cache.index_hits.load(Relaxed), before + 1);
    }
}
#[test]
fn function_cache_rebases_sources_preserves_relocations_and_executes_fresh_instances() {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    let a = "(module (func $callee (result i32) i32.const 41) (func (export \"f\") (result i32) call $callee i32.const 1 i32.add))";
    let b = "(module (@custom \"padding\" \"longer module prefix\") (func $callee (result i32) i32.const 41) (func (export \"f\") (result i32) call $callee i32.const 1 i32.add))";
    let a = compile(&engine, a);
    let b = compile(&engine, b);
    assert_eq!(cache.index_hits.load(Relaxed), 2);
    for module in [a, b] {
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[]).unwrap();
        assert_eq!(
            instance
                .get_typed_func::<(), i32>(&mut store, "f")
                .unwrap()
                .call(&mut store, ())
                .unwrap(),
            42
        );
    }
}
#[test]
fn function_cache_falls_back_after_eviction_corruption_and_changed_constants() {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    let wat =
        "(module (global i32 (i32.const 42)) (func (export \"f\") (result i32) global.get 0))";
    compile(&engine, wat);
    // Evict just the native stencils: the index must not authorize old code.
    cache
        .entries
        .lock()
        .unwrap()
        .retain(|_, v| v.starts_with(b"FSWASM1\0"));
    let module = compile(&engine, wat);
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        42
    );
    // Corrupt the index and ensure that ordinary translation repairs it.
    for v in cache
        .entries
        .lock()
        .unwrap()
        .values_mut()
        .filter(|v| v.starts_with(b"FSWASM1\0"))
    {
        v.truncate(8);
    }
    compile(&engine, wat);
    let before = cache.index_writes.load(Relaxed);
    compile(&engine, &wat.replace("const 42", "const 99"));
    assert_eq!(cache.index_writes.load(Relaxed), before + 1);
}
#[test]
fn function_cache_parallel_lookups_do_not_confuse_contexts() {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    std::thread::scope(|s| {
        for n in 0..4 {
            let engine = &engine;
            s.spawn(move || for _ in 0..4 {
                let wat = format!("(module (global i32 (i32.const {n})) (func (export \"f\") (result i32) global.get 0))");
                let module = compile(engine, &wat);
                let mut store = Store::new(engine, ());
                let instance = Instance::new(&mut store, &module, &[]).unwrap();
                assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "f").unwrap().call(&mut store, ()).unwrap(), n);
            });
        }
    });
}

#[test]
fn function_cache_rejects_changed_tables_memories_tags_and_transitive_fields() {
    miss_after(
        "(module (table 1 1 funcref) (func (export \"f\") table.size 0 drop))",
        "(module (table 2 2 funcref) (func (export \"f\") table.size 0 drop))",
    );
    miss_after(
        "(module (memory 1 1) (func (export \"f\") i32.const 0 i32.load drop))",
        "(module (memory 2 2) (func (export \"f\") i32.const 0 i32.load drop))",
    );
    miss_after(
        "(module (tag (param i32)) (func (export \"f\") unreachable throw 0))",
        "(module (tag (param i64)) (func (export \"f\") unreachable throw 0))",
    );
    miss_after(
        "(module (type (struct (field i32))) (type (struct (field (ref null 0)))) (func (export \"f\") ref.null 1 drop))",
        "(module (type (struct (field i64))) (type (struct (field (ref null 0)))) (func (export \"f\") ref.null 1 drop))",
    );
}

#[test]
fn function_cache_keeps_gc_stackmaps_exceptions_and_traps() {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    let wat = r#"(module
        (type $s (struct (field i32)))
        (tag $e (param i32))
        (func $allocate (result (ref $s)) i32.const 42 struct.new $s)
        (func (export "f") (result i32) (local $live (ref null $s))
            call $allocate local.set $live
            (block $caught (result i32)
                (try_table (catch $e $caught)
                    call $allocate drop
                    local.get $live ref.as_non_null struct.get $s 0 throw $e)
                unreachable))
        (func (export "trap") unreachable))"#;
    compile(&engine, wat);
    let module = compile(&engine, wat);
    assert_eq!(cache.index_hits.load(Relaxed), 3);
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        42
    );
    assert!(
        instance
            .get_typed_func::<(), ()>(&mut store, "trap")
            .unwrap()
            .call(&mut store, ())
            .is_err()
    );
}

#[test]
fn function_cache_full_inlining_preserves_code_with_partial_eviction() {
    let cache = Arc::new(Cache::default());
    let mut config = config(&cache);
    config.compiler_inlining(Inlining::Yes);
    let engine = Engine::new(&config).unwrap();
    let wat = "(module (func $leaf (param i32) (result i32) local.get 0 i32.const 1 i32.add) (func $middle (param i32) (result i32) local.get 0 call $leaf call $leaf) (func (export \"f\") (result i32) i32.const 40 call $middle))";
    let cold = compile(&engine, wat).serialize().unwrap();
    let warm = compile(&engine, wat).serialize().unwrap();
    assert_eq!(cache.index_hits.load(Relaxed), 3);
    assert_eq!(
        cold, warm,
        "warm full-tier output must preserve native code and metadata"
    );
    let mut entries = cache.entries.lock().unwrap();
    let mut keys: Vec<_> = entries.keys().cloned().collect();
    keys.sort();
    for key in keys.iter().step_by(2) {
        entries.remove(key);
    }
    drop(entries);
    let partial = compile(&engine, wat);
    assert_eq!(
        cold,
        partial.serialize().unwrap(),
        "cached inlineable callees must serve cold callers"
    );
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &partial, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        42
    );
    let before = cache.index_hits.load(Relaxed);
    compile(&engine, &wat.replace("const 40", "const 41"));
    assert_eq!(
        cache.index_hits.load(Relaxed),
        before,
        "full-tier exact-module salt must reject changed inlining input"
    );
}

#[test]
fn function_cache_remaps_direct_calls_and_preserves_call_aliasing() {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    let wat = r#"(module
        (func $a (result i32) i32.const 10)
        (func $b (result i32) i32.const 20)
        (func (export "f") (result i32) call $a))"#;
    compile(&engine, wat);
    let before = cache.index_hits.load(Relaxed);
    let module = compile(&engine, &wat.replace("call $a", "call $b"));
    assert_eq!(
        cache.index_hits.load(Relaxed),
        before + 3,
        "relocatable callee change should hit"
    );
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        20
    );
    let twice = wat.replace("call $a)", "call $a call $a i32.add)");
    compile(&engine, &twice);
    let before = cache.index_writes.load(Relaxed);
    let split = twice.replace("call $a call $a", "call $a call $b");
    let module = compile(&engine, &split);
    assert_eq!(
        cache.index_writes.load(Relaxed),
        before + 1,
        "one old relocation cannot become two targets"
    );
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &module, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        30
    );
}

#[test]
fn function_cache_preserves_call_widths_and_falls_back_for_ref_func() {
    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    let leaves: String = (0..129)
        .map(|n| format!("(func (result i32) i32.const {n})"))
        .collect();
    let wat = format!("(module {leaves} (func (export \"f\") (result i32) call 127))");
    compile(&engine, &wat);
    let before = cache.index_writes.load(Relaxed);
    let changed = compile(&engine, &wat.replace("call 127", "call 128"));
    assert_eq!(
        cache.index_writes.load(Relaxed),
        before + 1,
        "different ULEB widths change relative source locations"
    );
    let mut store = Store::new(&engine, ());
    let instance = Instance::new(&mut store, &changed, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        128
    );

    let cache = Arc::new(Cache::default());
    let engine = Engine::new(&config(&cache)).unwrap();
    let wat = "(module (func $g) (elem declare func $g) (func (export \"f\") (result funcref) ref.func $g))";
    let cold = compile(&engine, wat).serialize().unwrap();
    assert_eq!(
        cache.index_writes.load(Relaxed),
        1,
        "ref.func must retain the audited general path"
    );
    let warm = compile(&engine, wat).serialize().unwrap();
    assert_eq!(cache.index_writes.load(Relaxed), 1);
    assert_eq!(cold, warm);
    assert!(
        Module::new(&engine, "(module (func call 4294967295))").is_err(),
        "invalid indices must return validation errors, not panic in key construction"
    );
}

#[test]
fn function_cache_distinguishes_imports_and_defined_entity_indices() {
    // Equal offsets alone are insufficient: imports add an indirection, and
    // defined entity indices also appear in builtin arguments and alias keys.
    miss_after(
        "(module (table 1 funcref) (func (export \"f\") i32.const 0 table.get 0 drop))",
        "(module (import \"m\" \"t\" (table 1 funcref)) (func (export \"f\") i32.const 0 table.get 0 drop))",
    );
    miss_after(
        "(module (type (struct)) (global (ref 0) (struct.new_default 0)) (func (export \"f\") global.get 0 drop))",
        "(module (type (struct)) (import \"m\" \"g\" (global (ref 0))) (func (export \"f\") global.get 0 drop))",
    );
    miss_after(
        "(module (tag) (tag) (func (export \"f\") throw 1))",
        "(module (import \"m\" \"tag\" (tag)) (tag) (func (export \"f\") throw 1))",
    );
}

#[test]
fn function_cache_full_tier_keys_prepared_memory_context() {
    let cache = Arc::new(Cache::default());
    let source = r#"(module
        (memory 256)
        (data (i32.const 0) "a")
        (data (i32.const 16777215) "b")
        (data $passive "n")
        (func (export "f") (result i32)
            i32.const 0 i32.const 0 i32.const 1 memory.init $passive
            i32.const 0 i32.load8_u))"#;
    let mut before = config(&cache);
    before
        .compiler_inlining(Inlining::Yes)
        .memory_init_cow(true)
        .memory_guaranteed_dense_image_size(0);
    let mut after = before.clone();
    after.memory_guaranteed_dense_image_size(33554432);
    let a = Engine::new(&before).unwrap();
    let b = Engine::new(&after).unwrap();
    let first = compile(&a, source).serialize().unwrap();
    compile(&a, source);
    assert_eq!(cache.index_hits.load(Relaxed), 1);
    let second = compile(&b, source);
    assert!(
        first != second.serialize().unwrap(),
        "the sparse/dense setting must change preparation for this fixture"
    );
    assert_eq!(
        cache.index_hits.load(Relaxed),
        1,
        "prepared context is part of the full-tier key"
    );
    let mut store = Store::new(&b, ());
    let instance = Instance::new(&mut store, &second, &[]).unwrap();
    assert_eq!(
        instance
            .get_typed_func::<(), i32>(&mut store, "f")
            .unwrap()
            .call(&mut store, ())
            .unwrap(),
        110
    );
}

/// The same body in modules whose instances keep type indices, copied globals
/// and an import's context in other places must not share code.
#[test]
fn function_cache_rejects_moved_instance_data() {
    // Run "f" of the module, whose imports are "it" of the providers.
    let run = |cache: &Arc<Cache>, wat: &str, providers: &[&str]| {
        let mut config = config(cache);
        // Otherwise the type indices are constants in the code.
        config.offscript_reserved_type_ids(0);
        let engine = Engine::new(&config).unwrap();
        let mut store = Store::new(&engine, ());
        let imports: Vec<_> = providers.iter().map(|provider| {
            let module = compile(&engine, provider);
            let provider = Instance::new(&mut store, &module, &[]).unwrap();
            provider.get_export(&mut store, "it").unwrap()
        }).collect();
        let module = compile(&engine, wat);
        // A single provider is behind every import.
        let imports: Vec<_> = module.imports().enumerate()
            .map(|(index, _)| imports[index.min(imports.len() - 1)].clone()).collect();
        let instance = Instance::new(&mut store, &module, &imports).unwrap();
        let f = instance.get_typed_func::<(), i32>(&mut store, "f").unwrap();
        f.call(&mut store, ()).unwrap()
    };
    // The results of two modules, the second compiled with the first's cache.
    let both = |[first, second]: [(&str, &[&str]); 2]| {
        let cache = Arc::default();
        (run(&cache, first.0, first.1), run(&cache, second.0, second.1))
    };
    let more = "(global (mut i64) (i64.const -1)) (global (mut i64) (i64.const -1)) (global (mut i64) (i64.const -1))";
    // The function that allocates differs, so only the test can be stale.
    let types = |more: &str| format!(
        r#"(module
            (type $s (struct (field i32))) (type $t (struct (field i64)))
            (global $g (mut anyref) (ref.null any)) {more}
            (func $make (global.set $g (struct.new $s (i32.const {}))))
            (func (export "f") (result i32)
                (call $make)
                (i32.add (ref.test (ref $s) (global.get $g))
                    (i32.mul (i32.const 2) (ref.test (ref $t) (global.get $g))))))"#,
        more.len()
    );
    let globals = |more: &str| format!(
        r#"(module (import "m" "it" (global i32)) {more}
            (func (export "f") (result i32) global.get 0))"#
    );
    let number = r#"(module (global (export "it") i32 (i32.const 42)))"#;
    let calls = |promise: &str| format!(
        r#"(module (import "m" "it" (func (result i32))) (import "n" "it" (func (result i32)))
            (func (export "f") (result i32) call 1) {promise})"#
    );
    let function = |n: i32| format!(
        r#"(module (global $g (mut i32) (i32.const {n})) (func (export "it") (result i32) global.get $g))"#
    );
    let one_instance = r#"(@custom "offscript.one-instance-imports.v1" "\03")"#;
    assert_eq!(
        [
            both([(&types(""), &[]), (&types(more), &[])]),
            both([(&globals(""), &[number]), (&globals(more), &[number])]),
            both([
                (&calls(one_instance), &[&function(1)]),
                (&calls(""), &[&function(10), &function(20)]),
            ]),
        ],
        [(1, 1), (42, 42), (1, 20)],
        "a type index, a copied global and the context of an import"
    );
}
