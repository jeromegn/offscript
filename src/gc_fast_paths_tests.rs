//! The vendored Wasmtime's GC fast paths (docs/gc-fast-paths.md): fresh
//! arrays initialized without checks, dynamic array sizes checked only on the
//! allocation's slow path, and the generational collector's card marks left
//! out for stores of non-heap values and for stores into objects allocated
//! since the last safepoint. Every case runs on the copying, mark-compact and
//! generational collectors, on a small heap so that collections run.

use wasmtime::{Collector, Config, Engine, Instance, Module, Store, Trap};

const COLLECTORS: [Collector; 3] = [Collector::Copying, Collector::MarkCompact, Collector::Generational];

fn engine(collector: Collector) -> wasmtime::Result<Engine> {
    let mut config = Config::new();
    config
        .wasm_gc(true)
        .wasm_function_references(true)
        .collector(collector)
        .gc_heap_initial_size(1 << 20);
    Engine::new(&config)
}

fn minor_collections(store: &Store<()>) -> u64 {
    store
        .gc_heap_diagnostics()
        .into_iter()
        .find(|(name, _)| *name == "minor_collections")
        .map_or(0, |(_, count)| count)
}

/// One array type per storage type: `NAME_new(len, v)`, `NAME_default(len)`
/// and `NAME_fixed(v)` (five elements) return the number of elements that
/// differ from what they were initialized with (-1 for a wrong length);
/// `NAME_constK(len)` is `NAME_new` of the `K`th of `constants` (a constant
/// fill value takes the `memset` and inline-zero paths), and
/// `NAME_dirty(len, v)` leaves 64 dead arrays of `v`s behind, so that the
/// heap that later allocations reuse is not zero.
///
/// `bits` is the integer type elements are compared as (through `to_bits`,
/// a reinterpretation, for floats), and a packed type's expected value is
/// masked to its width.
fn array_functions(
    name: &str,
    storage: &str,
    value: &str,
    get: &str,
    bits: &str,
    to_bits: &str,
    mask: Option<u32>,
    constants: &[&str],
) -> String {
    let as_bits = |v: &str| {
        let v = if to_bits.is_empty() { v.to_string() } else { format!("({to_bits} {v})") };
        match mask {
            Some(mask) => format!("({bits}.and {v} ({bits}.const {mask}))"),
            None => v,
        }
    };
    let expect_v = as_bits("(local.get $v)");
    let element = if to_bits.is_empty() {
        format!("({get} ${name} (local.get $a) (local.get $i))")
    } else {
        format!("({to_bits} ({get} ${name} (local.get $a) (local.get $i)))")
    };
    let mut wat = format!(
        r#"
  (type ${name} (array (mut {storage})))
  (func $check_{name} (param $a (ref ${name})) (param $len i32) (param $expect {bits}) (result i32)
    (local $i i32) (local $bad i32)
    (if (i32.ne (array.len (local.get $a)) (local.get $len)) (then (return (i32.const -1))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
      (if ({bits}.ne {element} (local.get $expect))
        (then (local.set $bad (i32.add (local.get $bad) (i32.const 1)))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $l)))
    (local.get $bad))
  (func (export "{name}_new") (param $len i32) (param $v {value}) (result i32)
    (call $check_{name} (array.new ${name} (local.get $v) (local.get $len)) (local.get $len) {expect_v}))
  (func (export "{name}_default") (param $len i32) (result i32)
    (call $check_{name} (array.new_default ${name} (local.get $len)) (local.get $len) ({bits}.const 0)))
  (func (export "{name}_fixed") (param $v {value}) (result i32)
    (call $check_{name}
      (array.new_fixed ${name} 5 (local.get $v) (local.get $v) (local.get $v) (local.get $v) (local.get $v))
      (i32.const 5) {expect_v}))
  (func (export "{name}_dirty") (param $len i32) (param $v {value}) (local $i i32)
    (loop $l
      (drop (array.new ${name} (local.get $v) (local.get $len)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (i32.const 64)))))
"#
    );
    for (k, constant) in constants.iter().enumerate() {
        let expect = as_bits(constant);
        wat += &format!(
            r#"  (func (export "{name}_const{k}") (param $len i32) (result i32)
    (call $check_{name} (array.new ${name} {constant} (local.get $len)) (local.get $len) {expect}))
"#
        );
    }
    wat
}

#[test]
fn fresh_arrays_hold_exactly_what_they_were_initialized_with() -> wasmtime::Result<()> {
    // Constants: zero, a repeated byte, and a value that is neither.
    let mut wat = String::from("(module\n");
    wat += &array_functions("I8", "i8", "i32", "array.get_u", "i32", "", Some(255),
        &["(i32.const 0)", "(i32.const 0x1ff)", "(i32.const 0x7f)"]);
    wat += &array_functions("I16", "i16", "i32", "array.get_u", "i32", "", Some(65535),
        &["(i32.const 0)", "(i32.const 0x0101)", "(i32.const 0x1234)"]);
    wat += &array_functions("I32", "i32", "i32", "array.get", "i32", "", None,
        &["(i32.const 0)", "(i32.const 0x01010101)", "(i32.const 5)"]);
    wat += &array_functions("I64", "i64", "i64", "array.get", "i64", "", None,
        &["(i64.const 0)", "(i64.const 0x0101010101010101)", "(i64.const 5)"]);
    wat += &array_functions("F32", "f32", "f32", "array.get", "i32", "i32.reinterpret_f32", None,
        &["(f32.const 0)", "(f32.const -0)", "(f32.const 1.5)"]);
    wat += &array_functions("F64", "f64", "f64", "array.get", "i64", "i64.reinterpret_f64", None,
        &["(f64.const 0)", "(f64.const -0)", "(f64.const 1.5)"]);
    wat += r#"
  (type $Node (struct (field $v i32)))
  (type $Refs (array (mut (ref null $Node))))
  (type $Fn (func (result i32)))
  (type $Funcs (array (mut (ref null $Fn))))
  (func $seven (type $Fn) (i32.const 7))
  (elem declare func $seven)
  ;; Sum of the elements' fields (a null counts 1000), or -1 for a wrong length.
  (func $sum_refs (param $a (ref $Refs)) (param $len i32) (result i32) (local $i i32) (local $s i32) (local $x (ref null $Node))
    (if (i32.ne (array.len (local.get $a)) (local.get $len)) (then (return (i32.const -1))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
      (local.set $x (array.get $Refs (local.get $a) (local.get $i)))
      (local.set $s (i32.add (local.get $s)
        (if (result i32) (ref.is_null (local.get $x)) (then (i32.const 1000))
          (else (struct.get $Node $v (local.get $x))))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $l)))
    (local.get $s))
  (func (export "refs_new") (param $len i32) (param $v i32) (result i32)
    (call $sum_refs (array.new $Refs (struct.new $Node (local.get $v)) (local.get $len)) (local.get $len)))
  (func (export "refs_default") (param $len i32) (result i32)
    (call $sum_refs (array.new_default $Refs (local.get $len)) (local.get $len)))
  (func (export "refs_fixed") (param $v i32) (result i32)
    (call $sum_refs (array.new_fixed $Refs 3 (struct.new $Node (local.get $v)) (ref.null $Node)
      (struct.new $Node (i32.add (local.get $v) (i32.const 1)))) (i32.const 3)))
  ;; Sum of the elements' results (a null counts 1000).
  (func $sum_funcs (param $a (ref $Funcs)) (param $len i32) (result i32) (local $i i32) (local $s i32) (local $f (ref null $Fn))
    (if (i32.ne (array.len (local.get $a)) (local.get $len)) (then (return (i32.const -1))))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
      (local.set $f (array.get $Funcs (local.get $a) (local.get $i)))
      (local.set $s (i32.add (local.get $s)
        (if (result i32) (ref.is_null (local.get $f)) (then (i32.const 1000))
          (else (call_ref $Fn (local.get $f))))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $l)))
    (local.get $s))
  (func (export "funcs_new") (param $len i32) (result i32)
    (call $sum_funcs (array.new $Funcs (ref.func $seven) (local.get $len)) (local.get $len)))
  (func (export "funcs_default") (param $len i32) (result i32)
    (call $sum_funcs (array.new_default $Funcs (local.get $len)) (local.get $len)))
  (func (export "funcs_fixed") (result i32)
    (call $sum_funcs (array.new_fixed $Funcs 2 (ref.func $seven) (ref.null $Fn)) (i32.const 2)))
  ;; Arrays on both sides of a fresh one keep their contents.
  (func (export "neighbors") (param $len i32) (result i32) (local $a (ref $I8)) (local $b (ref $I8)) (local $c (ref $I8))
    (local.set $a (array.new $I8 (i32.const 0x5a) (local.get $len)))
    (local.set $b (array.new_default $I8 (local.get $len)))
    (local.set $c (array.new $I8 (i32.const 0xa5) (local.get $len)))
    (i32.add (i32.add (call $check_I8 (local.get $a) (local.get $len) (i32.const 0x5a))
                      (call $check_I8 (local.get $b) (local.get $len) (i32.const 0)))
             (call $check_I8 (local.get $c) (local.get $len) (i32.const 0xa5))))
  (func (export "too_large_i64") (param $len i32) (drop (array.new_default $I64 (local.get $len))))
  (func (export "too_large_i32") (param $len i32) (drop (array.new $I32 (i32.const 3) (local.get $len))))
  (func (export "too_large_i8") (param $len i32) (drop (array.new $I8 (i32.const 3) (local.get $len))))
)"#;

    let lengths = [0u32, 1, 2, 3, 7, 8, 15, 16, 31, 32, 33, 63, 64, 65, 100, 127, 128, 129, 1000, 5000, 70_000];
    for collector in COLLECTORS {
        let engine = engine(collector)?;
        let module = Module::new(&engine, &wat)?;
        let mut store = Store::new(&engine, ());
        let instance = Instance::new(&mut store, &module, &[])?;
        macro_rules! check {
            ($name:literal, $value:ty, $values:expr) => {{
                let new = instance.get_typed_func::<(u32, $value), i32>(&mut store, concat!($name, "_new"))?;
                let default = instance.get_typed_func::<u32, i32>(&mut store, concat!($name, "_default"))?;
                let fixed = instance.get_typed_func::<$value, i32>(&mut store, concat!($name, "_fixed"))?;
                let dirty = instance.get_typed_func::<(u32, $value), ()>(&mut store, concat!($name, "_dirty"))?;
                let constants = [
                    instance.get_typed_func::<u32, i32>(&mut store, concat!($name, "_const0"))?,
                    instance.get_typed_func::<u32, i32>(&mut store, concat!($name, "_const1"))?,
                    instance.get_typed_func::<u32, i32>(&mut store, concat!($name, "_const2"))?,
                ];
                for len in lengths {
                    for v in $values {
                        dirty.call(&mut store, (len.min(2000), v))?;
                        store.gc(None)?;
                        assert_eq!(new.call(&mut store, (len, v))?, 0, "{collector:?} {} new len={len} v={v:?}", $name);
                        dirty.call(&mut store, (len.min(2000), v))?;
                        assert_eq!(default.call(&mut store, len)?, 0, "{collector:?} {} default len={len}", $name);
                        assert_eq!(fixed.call(&mut store, v)?, 0, "{collector:?} {} fixed v={v:?}", $name);
                        for (k, constant) in constants.iter().enumerate() {
                            dirty.call(&mut store, (len.min(2000), v))?;
                            assert_eq!(constant.call(&mut store, len)?, 0, "{collector:?} {} const{k} len={len}", $name);
                        }
                    }
                }
            }};
        }
        // Zero (inline zero words or `memset`), a repeated byte (`memset`),
        // and values that need a store per element.
        check!("I8", i32, [0, 0x101, -1, 0x7f]);
        check!("I16", i32, [0, 0x0101, 0x1234, -1]);
        check!("I32", i32, [0, 0x0101_0101, 5, -1]);
        check!("I64", i64, [0, 0x0101_0101_0101_0101, 5, -1]);
        check!("F32", f32, [0.0f32, -0.0, 1.5, f32::from_bits(0x0101_0101)]);
        check!("F64", f64, [0.0f64, -0.0, 1.5, f64::NAN]);

        let refs_new = instance.get_typed_func::<(u32, i32), i32>(&mut store, "refs_new")?;
        let refs_default = instance.get_typed_func::<u32, i32>(&mut store, "refs_default")?;
        let refs_fixed = instance.get_typed_func::<i32, i32>(&mut store, "refs_fixed")?;
        let funcs_new = instance.get_typed_func::<u32, i32>(&mut store, "funcs_new")?;
        let funcs_default = instance.get_typed_func::<u32, i32>(&mut store, "funcs_default")?;
        let funcs_fixed = instance.get_typed_func::<(), i32>(&mut store, "funcs_fixed")?;
        let neighbors = instance.get_typed_func::<u32, i32>(&mut store, "neighbors")?;
        for len in lengths {
            let len_i = len as i32;
            assert_eq!(refs_new.call(&mut store, (len, 3))?, 3 * len_i, "{collector:?} refs new {len}");
            assert_eq!(refs_default.call(&mut store, len)?, 1000 * len_i, "{collector:?} refs default {len}");
            assert_eq!(funcs_new.call(&mut store, len)?, 7 * len_i, "{collector:?} funcs new {len}");
            assert_eq!(funcs_default.call(&mut store, len)?, 1000 * len_i, "{collector:?} funcs default {len}");
            assert_eq!(neighbors.call(&mut store, len)?, 0, "{collector:?} neighbors {len}");
        }
        assert_eq!(refs_fixed.call(&mut store, 10)?, 10 + 1000 + 11);
        assert_eq!(funcs_fixed.call(&mut store, ())?, 7 + 1000);

        // Sizes above `u32::MAX` trap before anything is allocated; the
        // largest that fit in 32 bits fail on alignment or memory.
        for (name, len) in [
            ("too_large_i64", u32::MAX),
            ("too_large_i64", 0x2000_0000),
            ("too_large_i32", u32::MAX),
            ("too_large_i32", 0x3fff_fffc),
            ("too_large_i8", u32::MAX),
            ("too_large_i8", u32::MAX - 15),
        ] {
            let f = instance.get_typed_func::<u32, ()>(&mut store, name)?;
            let error = f.call(&mut store, len).unwrap_err();
            assert_eq!(error.downcast_ref::<Trap>(), Some(&Trap::AllocationTooLarge), "{collector:?} {name}({len:#x}): {error:?}");
        }
        for (name, len) in [("too_large_i32", 0x3fff_fffb), ("too_large_i8", u32::MAX - 16)] {
            let f = instance.get_typed_func::<u32, ()>(&mut store, name)?;
            assert!(f.call(&mut store, len).is_err(), "{collector:?} {name}({len:#x}) allocated");
        }
        // The store still works after the traps.
        assert_eq!(neighbors.call(&mut store, 100)?, 0);
    }
    Ok(())
}

const STORES: &str = r#"(module
  (type $Node (struct (field $v i32) (field $next (mut (ref null $Node))) (field $any (mut anyref))))
  (type $Items (array (mut (ref null $Node))))
  (type $Bytes (array (mut i8)))
  (global $young (mut (ref null $Node)) (ref.null $Node))
  (global $keep (mut (ref null $Items)) (ref.null $Items))
  (global $node (mut (ref null $Node)) (ref.null $Node))

  ;; Garbage enough for minor collections, then a new node of value $v in $young.
  (func $churn (export "churn") (param $n i32) (param $v i32) (local $i i32)
    (loop $l
      (drop (array.new_default $Bytes (i32.const 200)))
      (drop (struct.new $Node (local.get $i) (ref.null $Node) (ref.null any)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (global.set $young (struct.new $Node (local.get $v) (ref.null $Node) (ref.null any))))

  ;; The sum of $keep's elements' values (-1000000 for a null).
  (func (export "sum_keep") (result i32) (local $i i32) (local $s i32) (local $x (ref null $Node))
    (block $done (loop $l
      (br_if $done (i32.ge_u (local.get $i) (array.len (global.get $keep))))
      (local.set $x (array.get $Items (global.get $keep) (local.get $i)))
      (local.set $s (i32.add (local.get $s)
        (if (result i32) (ref.is_null (local.get $x)) (then (i32.const -1000000))
          (else (struct.get $Node $v (local.get $x))))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br $l)))
    (local.get $s))

  ;; Element i holds a node of value i. Each store follows a call that ran
  ;; minor collections (from the second iteration on, around the loop), so
  ;; the array is old and the node young: the store needs its card mark.
  (func (export "store_then_call") (param $len i32) (local $o (ref $Items)) (local $i i32)
    (call $churn (i32.const 10) (i32.const 0))
    (local.set $o (array.new_default $Items (local.get $len)))
    (global.set $keep (local.get $o))
    (loop $l
      (array.set $Items (local.get $o) (local.get $i) (global.get $young))
      (call $churn (i32.const 3000) (i32.add (local.get $i) (i32.const 1)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $len)))))

  ;; The same with the call before the store, and an allocation (whose slow
  ;; path is a call) between the array's allocation and the stores.
  (func (export "call_then_store") (param $len i32) (local $o (ref $Items)) (local $i i32)
    (local.set $o (array.new_default $Items (local.get $len)))
    (global.set $keep (local.get $o))
    (loop $l
      (call $churn (i32.const 3000) (local.get $i))
      (array.set $Items (local.get $o) (local.get $i)
        (struct.new $Node (local.get $i) (global.get $young) (ref.null any)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $len)))))

  ;; Stores into a fresh array with no call since its allocation: every
  ;; element is the same young node. A long array is allocated in the old
  ;; space directly (with its cards marked), a short one in the nursery.
  (func (export "fresh_array") (param $len i32) (param $v i32) (local $young (ref $Node)) (local $o (ref $Items)) (local $i i32)
    (local.set $young (struct.new $Node (local.get $v) (ref.null $Node) (ref.null any)))
    (local.set $o (array.new_default $Items (local.get $len)))
    (loop $l
      (array.set $Items (local.get $o) (local.get $i) (local.get $young))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $len))))
    (global.set $keep (local.get $o)))

  ;; A fresh node's fields set with no call since its allocation.
  (func (export "fresh_struct") (param $v i32) (local $young (ref $Node)) (local $o (ref $Node))
    (local.set $young (struct.new $Node (local.get $v) (ref.null $Node) (ref.null any)))
    (local.set $o (struct.new $Node (i32.const -1) (ref.null $Node) (ref.null any)))
    (struct.set $Node $next (local.get $o) (local.get $young))
    (struct.set $Node $any (local.get $o) (local.get $young))
    (global.set $node (local.get $o)))
  (func (export "fresh_struct_value") (result i32)
    (i32.add
      (struct.get $Node $v (struct.get $Node $next (global.get $node)))
      (struct.get $Node $v (ref.cast (ref $Node) (struct.get $Node $any (global.get $node))))))

  ;; Non-heap values stored into the old node: null and an i31 need no card;
  ;; then a young node, which does.
  (func (export "non_heap_then_young") (param $v i32)
    (struct.set $Node $next (global.get $node) (ref.null $Node))
    (struct.set $Node $any (global.get $node) (ref.i31 (local.get $v)))
    (call $churn (i32.const 3000) (local.get $v))
    (struct.set $Node $next (global.get $node) (global.get $young)))
  (func (export "non_heap_value") (result i32)
    (i32.add
      (struct.get $Node $v (struct.get $Node $next (global.get $node)))
      (i31.get_s (ref.cast (ref i31) (struct.get $Node $any (global.get $node))))))
)"#;

#[test]
fn stores_into_old_and_fresh_objects_survive_minor_collections() -> wasmtime::Result<()> {
    for collector in COLLECTORS {
        let engine = engine(collector)?;
        let module = Module::new(&engine, STORES)?;
        let mut store = Store::new(&engine, ());
        store.enable_gc_diagnostics();
        let instance = Instance::new(&mut store, &module, &[])?;
        let churn = instance.get_typed_func::<(i32, i32), ()>(&mut store, "churn")?;
        let sum_keep = instance.get_typed_func::<(), i32>(&mut store, "sum_keep")?;
        let store_then_call = instance.get_typed_func::<i32, ()>(&mut store, "store_then_call")?;
        let call_then_store = instance.get_typed_func::<i32, ()>(&mut store, "call_then_store")?;
        let fresh_array = instance.get_typed_func::<(i32, i32), ()>(&mut store, "fresh_array")?;
        let fresh_struct = instance.get_typed_func::<i32, ()>(&mut store, "fresh_struct")?;
        let fresh_struct_value = instance.get_typed_func::<(), i32>(&mut store, "fresh_struct_value")?;
        let non_heap_then_young = instance.get_typed_func::<i32, ()>(&mut store, "non_heap_then_young")?;
        let non_heap_value = instance.get_typed_func::<(), i32>(&mut store, "non_heap_value")?;
        let before = minor_collections(&store);

        for len in [3, 40, 300] {
            store_then_call.call(&mut store, len)?;
            churn.call(&mut store, (20_000, 0))?;
            assert_eq!(sum_keep.call(&mut store, ())?, (0..len).sum::<i32>(), "{collector:?} store_then_call {len}");
            call_then_store.call(&mut store, len)?;
            churn.call(&mut store, (20_000, 0))?;
            assert_eq!(sum_keep.call(&mut store, ())?, (0..len).sum::<i32>(), "{collector:?} call_then_store {len}");
        }
        // 64 KiB and more is a quarter of the 256 KiB nursery of a 1 MiB heap.
        for len in [1, 100, 20_000, 70_000] {
            fresh_array.call(&mut store, (len, 3))?;
            churn.call(&mut store, (20_000, 0))?;
            assert_eq!(sum_keep.call(&mut store, ())?, 3 * len, "{collector:?} fresh_array {len}");
        }
        fresh_struct.call(&mut store, 21)?;
        churn.call(&mut store, (20_000, 0))?;
        assert_eq!(fresh_struct_value.call(&mut store, ())?, 42, "{collector:?} fresh_struct");
        // The node in $node is old now.
        store.gc(None)?;
        non_heap_then_young.call(&mut store, 9)?;
        churn.call(&mut store, (20_000, 0))?;
        assert_eq!(non_heap_value.call(&mut store, ())?, 18, "{collector:?} non_heap_then_young");

        if collector == Collector::Generational {
            assert!(minor_collections(&store) > before + 10, "the churn ran minor collections");
        }
    }
    Ok(())
}
