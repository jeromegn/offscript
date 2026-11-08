//! Stress tests for the type, null and array checks the vendored Cranelift
//! answers from validated types and earlier tests (docs/cast-elision.md,
//! `vendor/wasmtime-internal-cranelift/src/translate/cast_facts.rs`).
//!
//! Hand-written Wasm runs values of changing types through tests followed by
//! casts in loops, guards, `br_on_cast` and `br_on_cast_fail` chains and
//! exception handlers, with moving collections (the copying collector, forced
//! through a host call and by allocation) between a test and the cast that
//! relies on it. Every result is compared with a Rust model, and every cast,
//! null check and index check that must still fail is checked for its trap.
//! Each case runs with Wasmtime's inliner on and off and at the quick tier's
//! optimization level, since the inliner translates callees again.
//!
//! `tests/wasm-cast-review/*.wat` are an independent review's cases: each
//! names, on its first line, the outcome trunk's Wasmtime gives it (`0`, or
//! the trap), and runs under the same three configurations.
#![cfg(test)]

use wasmtime::{
    AnyRef, Caller, Engine, ExternRef, Instance, Linker, Module, OptLevel, Rooted, Store, Trap,
    TypedFunc,
};

const WAT: &str = r#"
(module
  (type $A (struct (field $tag i32) (field $a i32)))
  (type $B (struct (field $tag i32) (field $b f64)))
  (type $C (struct (field $tag i32) (field $next (mut (ref null $A)))))
  (type $P (sub (struct (field $p i32))))
  (type $Q (sub $P (struct (field $p i32) (field $q i32))))
  (type $Refs (array (mut anyref)))
  (type $I32s (array (mut i32)))
  (type $I8s (array (mut i8)))
  (type $I16s (array (mut i16)))
  (type $F64s (array (mut f64)))
  (tag $e (param i32))
  (import "host" "gc" (func $gc))
  (global $keep (mut (ref null $Refs)) (ref.null $Refs))

  ;; seed % 7: 0 A, 1 B, 2 C with an A, 3 C with null, 4 i31, 5 null, 6 Q.
  (func $make (param $seed i32) (result anyref)
    (local $k i32)
    (local.set $k (i32.rem_u (local.get $seed) (i32.const 7)))
    (if (i32.eq (local.get $k) (i32.const 0))
      (then (return (struct.new $A (i32.const 0) (local.get $seed)))))
    (if (i32.eq (local.get $k) (i32.const 1))
      (then (return (struct.new $B (i32.const 1) (f64.convert_i32_u (local.get $seed))))))
    (if (i32.eq (local.get $k) (i32.const 2))
      (then (return (struct.new $C (i32.const 2)
        (struct.new $A (i32.const 0) (i32.add (local.get $seed) (i32.const 1)))))))
    (if (i32.eq (local.get $k) (i32.const 3))
      (then (return (struct.new $C (i32.const 2) (ref.null $A)))))
    (if (i32.eq (local.get $k) (i32.const 4))
      (then (return (ref.i31 (local.get $seed)))))
    (if (i32.eq (local.get $k) (i32.const 5))
      (then (return (ref.null any))))
    (struct.new $Q (local.get $seed) (i32.const 3)))

  ;; Allocate n * 64 arrays and keep 64 structs alive across collections.
  (func $churn (param $n i32)
    (local $i i32)
    (if (ref.is_null (global.get $keep))
      (then (global.set $keep (array.new $Refs (ref.null any) (i32.const 64)))))
    (loop $l
      (drop (array.new $I32s (local.get $i) (i32.const 32)))
      (array.set $Refs (ref.as_non_null (global.get $keep))
        (i32.and (local.get $i) (i32.const 63))
        (struct.new $A (i32.const 0) (local.get $i)))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (i32.mul (local.get $n) (i32.const 64))))))

  (func $classify (param $x anyref) (result i64)
    (local $sum i64)
    (if (ref.test (ref $A) (local.get $x))
      (then
        (local.set $sum (i64.extend_i32_s (struct.get $A $a (ref.cast (ref $A) (local.get $x)))))
        (call $churn (i32.const 16))
        (call $gc)
        (return (i64.add (local.get $sum)
          (i64.mul (i64.const 3)
            (i64.extend_i32_s (struct.get $A $a (ref.cast (ref $A) (local.get $x)))))))))
    (if (ref.test (ref $B) (local.get $x))
      (then
        (call $gc)
        (return (i64.trunc_f64_s
          (f64.mul (struct.get $B $b (ref.cast (ref $B) (local.get $x))) (f64.const 2))))))
    (if (ref.test (ref $C) (local.get $x))
      (then
        (call $churn (i32.const 4))
        (if (ref.is_null (struct.get $C $next (ref.cast (ref $C) (local.get $x))))
          (then (return (i64.const 1000))))
        (call $gc)
        (return (i64.add (i64.const 2000)
          (i64.extend_i32_s (struct.get $A $a
            (struct.get $C $next (ref.cast (ref $C) (local.get $x)))))))))
    (if (ref.test (ref i31) (local.get $x))
      (then (return (i64.extend_i32_s (i31.get_s (ref.cast (ref i31) (local.get $x)))))))
    (if (ref.is_null (local.get $x)) (then (return (i64.const -7))))
    (if (ref.test (ref $P) (local.get $x))
      (then
        (if (ref.test (ref $Q) (local.get $x))
          (then (return (i64.extend_i32_s (i32.add
            (struct.get $Q $q (ref.cast (ref $Q) (local.get $x)))
            (struct.get $P $p (ref.cast (ref $P) (local.get $x))))))))
        (return (i64.const -9))))
    (unreachable))

  (func (export "classify_seed") (param $seed i32) (result i64)
    (call $classify (call $make (local.get $seed))))

  (func (export "loop_mixed") (param $n i32) (result i64)
    (local $x anyref) (local $i i32) (local $sum i64)
    (local.set $x (call $make (i32.const 0)))
    (loop $l
      (local.set $sum (i64.add (local.get $sum) (call $classify (local.get $x))))
      (if (ref.test (ref $A) (local.get $x))
        (then (local.set $x (call $make (i32.add (local.get $i) (i32.const 1))))))
      (if (ref.test (ref $B) (local.get $x))
        (then (local.set $sum (i64.add (local.get $sum)
          (i64.trunc_f64_s (struct.get $B $b (ref.cast (ref $B) (local.get $x))))))))
      (local.set $x (call $make (i32.add (i32.mul (local.get $i) (i32.const 5)) (i32.const 3))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $sum))

  ;; The `if`'s label is a branch target, so after it `x` may be anything.
  (func (export "guard_branch") (param $seed i32) (param $flag i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (if (i32.eqz (ref.test (ref $A) (local.get $x)))
      (then
        (br_if 0 (local.get $flag))
        (return (i32.const -1))))
    (struct.get $A $a (ref.cast (ref $A) (local.get $x))))

  ;; The arm taken when the test fails must still check its cast.
  (func (export "negated_trap") (param $seed i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (if (i32.eqz (ref.test (ref $A) (local.get $x)))
      (then (return (struct.get $A $a (ref.cast (ref $A) (local.get $x))))))
    (i32.const -1))

  (func (export "guard_return") (param $seed i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (if (i32.eqz (ref.test (ref $A) (local.get $x))) (then (return (i32.const -1))))
    (call $gc)
    (struct.get $A $a (ref.cast (ref $A) (local.get $x))))

  (func (export "guard_br_if") (param $seed i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (block $out
      (br_if $out (i32.eqz (ref.test (ref $A) (local.get $x))))
      (call $churn (i32.const 4))
      (call $gc)
      (return (struct.get $A $a (ref.cast (ref $A) (local.get $x)))))
    (i32.const -1))

  ;; The consequent reassigns `x` and only it reaches the end.
  (func (export "guard_reassign") (param $seed i32) (param $other i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (if (ref.test (ref $A) (local.get $x))
      (then (local.set $x (call $make (local.get $other))))
      (else (return (i32.const -1))))
    (struct.get $A $a (ref.cast (ref $A) (local.get $x))))

  (func (export "inner_loop_reassign") (param $seed i32) (param $other i32) (result i32)
    (local $x anyref) (local $i i32)
    (local.set $x (call $make (local.get $seed)))
    (if (ref.test (ref $A) (local.get $x))
      (then
        (loop $l
          (local.set $x (call $make (i32.add (local.get $other) (local.get $i))))
          (local.set $i (i32.add (local.get $i) (i32.const 7)))
          (br_if $l (i32.lt_u (local.get $i) (i32.const 21))))
        (return (struct.get $A $a (ref.cast (ref $A) (local.get $x))))))
    (i32.const -1))

  (func (export "chain") (param $seed i32) (result i64)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (block $done (result i64)
      (block $onA (result (ref $A))
        (block $onB (result (ref $B))
          (block $onC (result (ref $C))
            (br_on_cast $onA anyref (ref $A) (local.get $x))
            (br_on_cast $onB anyref (ref $B))
            (br_on_cast $onC anyref (ref $C))
            (drop)
            (br $done (if (result i64) (ref.test (ref i31) (local.get $x))
              (then (i64.extend_i32_u (i31.get_u (ref.cast (ref i31) (local.get $x)))))
              (else (i64.const -5)))))
          (call $gc)
          (br $done (if (result i64) (ref.is_null (struct.get $C $next))
            (then (i64.const 300))
            (else (i64.extend_i32_s (struct.get $A $a
              (struct.get $C $next (ref.cast (ref $C) (local.get $x)))))))))
        (br $done (i64.trunc_f64_s (f64.add (struct.get $B $b)
          (struct.get $B $b (ref.cast (ref $B) (local.get $x)))))))
      (call $churn (i32.const 4))
      (call $gc)
      (i64.extend_i32_s (i32.add (struct.get $A $a)
        (struct.get $A $a (ref.cast (ref $A) (local.get $x)))))))

  (func (export "chain_fail") (param $seed i32) (result i64)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (block $notA (result anyref)
      (br_on_cast_fail $notA anyref (ref $A) (local.get $x))
      (call $gc)
      (return (i64.extend_i32_s (i32.add (struct.get $A $a)
        (i32.mul (i32.const 2) (struct.get $A $a (ref.cast (ref $A) (local.get $x))))))))
    (block $notC (param anyref) (result anyref)
      (br_on_cast_fail $notC anyref (ref null $C))
      (drop)
      (if (ref.is_null (local.get $x)) (then (return (i64.const -11))))
      (call $gc)
      (return (i64.add (i64.const 500)
        (i64.extend_i32_u (struct.get $C $tag (ref.cast (ref $C) (local.get $x)))))))
    (drop)
    (if (result i64) (ref.test (ref $B) (local.get $x))
      (then (i64.trunc_f64_s (struct.get $B $b (ref.cast (ref $B) (local.get $x)))))
      (else (i64.const -13))))

  ;; A nullable `br_on_cast_fail` lets null through: the cast must still trap.
  (func (export "cast_after_nullable_fail") (param $seed i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (block $no (result anyref)
      (br_on_cast_fail $no anyref (ref null $C) (local.get $x))
      (drop)
      (return (struct.get $C $tag (ref.cast (ref $C) (local.get $x)))))
    (drop)
    (i32.const -1))

  (func $thrower (param $k i32)
    (if (i32.eqz (i32.rem_u (local.get $k) (i32.const 3)))
      (then (throw $e (local.get $k)))))

  (func (export "exc") (param $seed i32) (param $k i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (i32.add
      (block $h (result i32)
        (return
          (try_table (result i32) (catch $e $h)
            (if (result i32) (ref.test (ref $A) (local.get $x))
              (then
                (call $thrower (local.get $k))
                (call $gc)
                (struct.get $A $a (ref.cast (ref $A) (local.get $x))))
              (else
                (call $thrower (i32.add (local.get $k) (i32.const 1)))
                (i32.const -2))))))
      (if (result i32) (ref.test (ref $B) (local.get $x))
        (then (i32.trunc_f64_s (struct.get $B $b (ref.cast (ref $B) (local.get $x)))))
        (else (i32.const -3)))))

  ;; The handler casts without a test: the try body's test proves nothing there.
  (func (export "exc_trap") (param $seed i32) (param $k i32) (result i32)
    (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (i32.add
      (block $h (result i32)
        (return
          (try_table (result i32) (catch $e $h)
            (if (result i32) (ref.test (ref $A) (local.get $x))
              (then
                (call $thrower (local.get $k))
                (struct.get $A $a (ref.cast (ref $A) (local.get $x))))
              (else
                (call $thrower (i32.add (local.get $k) (i32.const 1)))
                (i32.const -2))))))
      (call $gc)
      (struct.get $A $a (ref.cast (ref $A) (local.get $x)))))

  (func (export "nullable_local") (param $seed i32) (param $n i32) (result i32)
    (local $y (ref null $A)) (local $x anyref) (local $i i32) (local $sum i32)
    (loop $l
      (local.set $x (call $make (i32.add (local.get $seed) (local.get $i))))
      (local.set $y (ref.null $A))
      (if (ref.test (ref $A) (local.get $x))
        (then (local.set $y (ref.cast (ref $A) (local.get $x)))))
      (if (i32.eqz (ref.is_null (local.get $y)))
        (then
          (local.set $sum (i32.add (local.get $sum) (struct.get $A $a (ref.as_non_null (local.get $y)))))
          (call $gc)
          (local.set $sum (i32.add (local.get $sum) (struct.get $A $a (ref.as_non_null (local.get $y)))))))
      (local.set $i (i32.add (local.get $i) (i32.const 1)))
      (br_if $l (i32.lt_u (local.get $i) (local.get $n))))
    (local.get $sum))

  ;; `y` is set and used only in a branch; afterwards it may still be null.
  (func (export "nullable_trap") (param $seed i32) (result i32)
    (local $y (ref null $A)) (local $x anyref)
    (local.set $x (call $make (local.get $seed)))
    (if (ref.test (ref $A) (local.get $x))
      (then
        (local.set $y (ref.cast (ref $A) (local.get $x)))
        (drop (struct.get $A $a (ref.as_non_null (local.get $y))))))
    (call $gc)
    (struct.get $A $a (local.get $y)))

  (func (export "array_i32") (param $len i32) (param $index i32) (result i32)
    (local $array (ref $I32s))
    (local.set $array (array.new $I32s (i32.const 7) (local.get $len)))
    (if (local.get $len)
      (then (array.set $I32s (local.get $array) (i32.sub (local.get $len) (i32.const 1)) (i32.const 42))))
    (call $gc)
    (array.get $I32s (local.get $array) (local.get $index)))

  (func (export "array_i8") (param $len i32) (param $index i32) (result i32)
    (local $array (ref $I8s))
    (local.set $array (array.new $I8s (i32.const 7) (local.get $len)))
    (if (local.get $len)
      (then (array.set $I8s (local.get $array) (i32.sub (local.get $len) (i32.const 1)) (i32.const 250))))
    (array.get_u $I8s (local.get $array) (local.get $index)))

  (func (export "array_i16") (param $len i32) (param $index i32) (result i32)
    (local $array (ref $I16s))
    (local.set $array (array.new $I16s (i32.const 7) (local.get $len)))
    (if (local.get $len)
      (then (array.set $I16s (local.get $array) (i32.sub (local.get $len) (i32.const 1)) (i32.const 65000))))
    (array.get_s $I16s (local.get $array) (local.get $index)))

  (func (export "array_f64") (param $len i32) (param $index i32) (result i64)
    (local $array (ref $F64s))
    (local.set $array (array.new $F64s (f64.const 7) (local.get $len)))
    (if (local.get $len)
      (then (array.set $F64s (local.get $array) (i32.sub (local.get $len) (i32.const 1)) (f64.const 42.5))))
    (i64.trunc_f64_s (f64.mul (array.get $F64s (local.get $array) (local.get $index)) (f64.const 2))))

  ;; Elements that are objects, moved by collections between the stores and
  ;; the loads, read through a nullable local cast to its own type.
  (func (export "array_refs") (param $len i32) (param $index i32) (result i32)
    (local $array (ref null $Refs)) (local $i i32)
    (local.set $array (array.new $Refs (ref.null any) (local.get $len)))
    (block $done
      (loop $l
        (br_if $done (i32.ge_u (local.get $i) (local.get $len)))
        (array.set $Refs (local.get $array) (local.get $i) (call $make (i32.mul (local.get $i) (i32.const 7))))
        (local.set $i (i32.add (local.get $i) (i32.const 1)))
        (br $l)))
    (call $churn (i32.const 2))
    (call $gc)
    (struct.get $A $a (ref.cast (ref $A)
      (array.get $Refs (ref.as_non_null (local.get $array)) (local.get $index)))))
)
"#;

#[derive(Clone, Copy, Debug, PartialEq)]
enum Value {
    A(i32),
    B(f64),
    C(Option<i32>),
    I31(i32),
    Null,
    Q(i32),
}

fn make(seed: u32) -> Value {
    match seed % 7 {
        0 => Value::A(seed as i32),
        1 => Value::B(f64::from(seed)),
        2 => Value::C(Some(seed as i32 + 1)),
        3 => Value::C(None),
        4 => Value::I31(seed as i32),
        5 => Value::Null,
        _ => Value::Q(seed as i32),
    }
}

fn classify(value: Value) -> i64 {
    match value {
        Value::A(a) => 4 * i64::from(a),
        Value::B(b) => (b * 2.0) as i64,
        Value::C(None) => 1000,
        Value::C(Some(next)) => 2000 + i64::from(next),
        Value::I31(v) => i64::from(v),
        Value::Null => -7,
        Value::Q(p) => i64::from(p) + 3,
    }
}

fn loop_mixed(n: u32) -> i64 {
    let mut x = make(0);
    let mut sum = 0i64;
    for i in 0..n {
        sum += classify(x);
        if let Value::A(_) = x {
            x = make(i + 1);
        }
        if let Value::B(b) = x {
            sum += b as i64;
        }
        x = make(i * 5 + 3);
    }
    sum
}

fn chain(seed: u32) -> i64 {
    match make(seed) {
        Value::A(a) => 2 * i64::from(a),
        Value::B(b) => (b + b) as i64,
        Value::C(None) => 300,
        Value::C(Some(next)) => i64::from(next),
        Value::I31(v) => i64::from(v),
        Value::Null | Value::Q(_) => -5,
    }
}

fn chain_fail(seed: u32) -> i64 {
    match make(seed) {
        Value::A(a) => 3 * i64::from(a),
        Value::Null => -11,
        Value::C(_) => 502,
        Value::B(b) => b as i64,
        Value::I31(_) | Value::Q(_) => -13,
    }
}

/// `None`: the call traps; `Some(value)`: it returns `value`.
fn exc(seed: u32, k: u32, trap_in_handler: bool) -> Option<i32> {
    let x = make(seed);
    let caught = |payload: u32| -> Option<i32> {
        let handler = if trap_in_handler {
            match x {
                Value::A(a) => a,
                _ => return None,
            }
        } else {
            match x {
                Value::B(b) => b as i32,
                _ => -3,
            }
        };
        Some(payload as i32 + handler)
    };
    match x {
        Value::A(a) => {
            if k % 3 == 0 {
                caught(k)
            } else {
                Some(a)
            }
        }
        _ => {
            if (k + 1) % 3 == 0 {
                caught(k + 1)
            } else {
                Some(-2)
            }
        }
    }
}

struct Case {
    store: Store<()>,
    instance: Instance,
}

impl Case {
    fn new(engine: &Engine, module: &Module) -> Self {
        let mut store = Store::new(engine, ());
        store.enable_gc_diagnostics();
        let mut linker = Linker::new(engine);
        linker
            .func_wrap("host", "gc", |mut caller: Caller<'_, ()>| caller.gc(None))
            .unwrap();
        let instance = linker.instantiate(&mut store, module).unwrap();
        Self { store, instance }
    }

    fn func<P: wasmtime::WasmParams, R: wasmtime::WasmResults>(&mut self, name: &str) -> TypedFunc<P, R> {
        self.instance.get_typed_func::<P, R>(&mut self.store, name).unwrap()
    }

    fn collections(&self) -> u64 {
        self.store
            .gc_heap_diagnostics()
            .into_iter()
            .find(|(name, _)| *name == "collections")
            .map_or(0, |(_, value)| value)
    }
}

fn trap_of(error: wasmtime::Error) -> Trap {
    *error
        .downcast_ref::<Trap>()
        .unwrap_or_else(|| panic!("expected a trap, got {error:?}"))
}

fn check<P: wasmtime::WasmParams + Copy + std::fmt::Debug, R: wasmtime::WasmResults + PartialEq + std::fmt::Debug>(
    case: &mut Case,
    func: &TypedFunc<P, R>,
    label: &str,
    params: P,
    expected: Result<R, Trap>,
) {
    let actual = func.call(&mut case.store, params).map_err(trap_of);
    assert_eq!(actual, expected, "{label}{params:?}");
}

fn run_all(engine: &Engine) {
    let module = Module::new(engine, WAT).expect("the stress module validates and compiles");
    let mut case = Case::new(engine, &module);

    let classify_seed = case.func::<i32, i64>("classify_seed");
    for seed in 0..400u32 {
        check(&mut case, &classify_seed, "classify_seed", seed as i32, Ok(classify(make(seed))));
    }
    let loop_mixed_fn = case.func::<i32, i64>("loop_mixed");
    for n in [1, 7, 50, 300] {
        check(&mut case, &loop_mixed_fn, "loop_mixed", n, Ok(loop_mixed(n as u32)));
    }

    let guard_branch = case.func::<(i32, i32), i32>("guard_branch");
    let negated_trap = case.func::<i32, i32>("negated_trap");
    let guard_return = case.func::<i32, i32>("guard_return");
    let guard_br_if = case.func::<i32, i32>("guard_br_if");
    let guard_reassign = case.func::<(i32, i32), i32>("guard_reassign");
    let inner_loop_reassign = case.func::<(i32, i32), i32>("inner_loop_reassign");
    let chain_fn = case.func::<i32, i64>("chain");
    let chain_fail_fn = case.func::<i32, i64>("chain_fail");
    let cast_after_nullable_fail = case.func::<i32, i32>("cast_after_nullable_fail");
    let exc_fn = case.func::<(i32, i32), i32>("exc");
    let exc_trap = case.func::<(i32, i32), i32>("exc_trap");
    let nullable_local = case.func::<(i32, i32), i32>("nullable_local");
    let nullable_trap = case.func::<i32, i32>("nullable_trap");
    for seed in 0..42u32 {
        let value = make(seed);
        let a = match value {
            Value::A(a) => Some(a),
            _ => None,
        };
        let s = seed as i32;
        check(&mut case, &guard_branch, "guard_branch", (s, 0), Ok(a.unwrap_or(-1)));
        check(&mut case, &guard_branch, "guard_branch", (s, 1), a.ok_or(Trap::CastFailure));
        check(&mut case, &negated_trap, "negated_trap", s, if a.is_some() { Ok(-1) } else { Err(Trap::CastFailure) });
        check(&mut case, &guard_return, "guard_return", s, Ok(a.unwrap_or(-1)));
        check(&mut case, &guard_br_if, "guard_br_if", s, Ok(a.unwrap_or(-1)));
        for other in [0, 1, 4, 5, 14, 19] {
            let reassigned = match (a, make(other as u32)) {
                (None, _) => Ok(-1),
                (Some(_), Value::A(b)) => Ok(b),
                (Some(_), _) => Err(Trap::CastFailure),
            };
            check(&mut case, &guard_reassign, "guard_reassign", (s, other), reassigned);
            let looped = match (a, make(other as u32 + 14)) {
                (None, _) => Ok(-1),
                (Some(_), Value::A(b)) => Ok(b),
                (Some(_), _) => Err(Trap::CastFailure),
            };
            check(&mut case, &inner_loop_reassign, "inner_loop_reassign", (s, other), looped);
        }
        check(&mut case, &chain_fn, "chain", s, Ok(chain(seed)));
        check(&mut case, &chain_fail_fn, "chain_fail", s, Ok(chain_fail(seed)));
        let after_fail = match value {
            Value::Null => Err(Trap::CastFailure),
            Value::C(_) => Ok(2),
            _ => Ok(-1),
        };
        check(&mut case, &cast_after_nullable_fail, "cast_after_nullable_fail", s, after_fail);
        for k in 0..6u32 {
            check(&mut case, &exc_fn, "exc", (s, k as i32), exc(seed, k, false).ok_or(Trap::CastFailure));
            check(&mut case, &exc_trap, "exc_trap", (s, k as i32), exc(seed, k, true).ok_or(Trap::CastFailure));
        }
        let expected: i32 = (0..20u32)
            .filter_map(|i| match make(seed + i) {
                Value::A(a) => Some(2 * a),
                _ => None,
            })
            .sum();
        check(&mut case, &nullable_local, "nullable_local", (s, 20), Ok(expected));
        check(&mut case, &nullable_trap, "nullable_trap", s, a.ok_or(Trap::NullReference));
    }

    let array_i32 = case.func::<(i32, i32), i32>("array_i32");
    let array_i8 = case.func::<(i32, i32), i32>("array_i8");
    let array_i16 = case.func::<(i32, i32), i32>("array_i16");
    let array_f64 = case.func::<(i32, i32), i64>("array_f64");
    for len in [0i32, 1, 3, 1000, 1 << 16] {
        for index in [0i32, 1, len - 1, len, len + 1, i32::MAX, -1, i32::MIN] {
            let in_bounds = (index as u32) < (len as u32);
            let last = index == len - 1;
            let expect = |value: i32, at_end: i32| {
                if !in_bounds {
                    Err(Trap::ArrayOutOfBounds)
                } else if last {
                    Ok(at_end)
                } else {
                    Ok(value)
                }
            };
            check(&mut case, &array_i32, "array_i32", (len, index), expect(7, 42));
            check(&mut case, &array_i8, "array_i8", (len, index), expect(7, 250));
            check(&mut case, &array_i16, "array_i16", (len, index), expect(7, 65000 - 65536));
            let f64_expected = expect(14, 85).map(i64::from);
            check(&mut case, &array_f64, "array_f64", (len, index), f64_expected);
        }
    }
    let array_refs = case.func::<(i32, i32), i32>("array_refs");
    for len in [1i32, 5, 64] {
        for index in [0i32, 1, len - 1, len, -1] {
            let expected = if (index as u32) >= (len as u32) {
                Err(Trap::ArrayOutOfBounds)
            } else {
                // Element i is make(7 * i): always an A whose field is 7 * i.
                Ok(index * 7)
            };
            check(&mut case, &array_refs, "array_refs", (len, index), expected);
        }
    }

    assert!(case.collections() > 100, "collections ran between tests and casts: {}", case.collections());
}

fn engine(inlining: wasmtime::Inlining, opt_level: OptLevel) -> Engine {
    let mut config = crate::runtime_config();
    config.compiler_inlining(inlining);
    config.cranelift_opt_level(opt_level);
    Engine::new(&config).unwrap()
}

/// The review cases' outcome: their run export's result, or its trap.
fn run_reviewed(engine: &Engine, path: &std::path::Path) -> Result<i32, Trap> {
    let module = Module::from_file(engine, path)
        .unwrap_or_else(|error| panic!("{}: {error:?}", path.display()));
    let mut store = Store::new(engine, ());
    let mut linker = Linker::new(engine);
    // Ferroscript's weak-reference sentinel: an `externref` internalized as
    // an `anyref`, whose header holds the reserved type index.
    linker
        .func_wrap(
            "ferroscript:weak",
            "sentinel",
            |mut caller: Caller<'_, ()>, _: i32, _: f64, _: f64| -> wasmtime::Result<Option<Rooted<AnyRef>>> {
                let host = ExternRef::new(&mut caller, 0u32)?;
                Ok(Some(AnyRef::convert_extern(&mut caller, host)?))
            },
        )
        .unwrap();
    let instance = linker.instantiate(&mut store, &module).unwrap();
    let run = instance
        .get_typed_func::<(), i32>(&mut store, "wasi:cli/run@0.2.1#run")
        .unwrap();
    run.call(&mut store, ()).map_err(trap_of)
}

fn reviewed_cases(engine: &Engine) {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/wasm-cast-review");
    let mut paths: Vec<_> = std::fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| path.extension().is_some_and(|extension| extension == "wat"))
        .collect();
    paths.sort();
    assert!(paths.len() >= 34, "review cases in {}", directory.display());
    for path in paths {
        let text = std::fs::read_to_string(&path).unwrap();
        let expectation = text
            .lines()
            .next()
            .and_then(|line| line.strip_prefix(";; expect: "))
            .unwrap_or_else(|| panic!("{}: no `;; expect:` line", path.display()));
        let expected = match expectation {
            "0" => Ok(0),
            "trap cast failure" => Err(Trap::CastFailure),
            "trap null reference" => Err(Trap::NullReference),
            "trap out of bounds array access" => Err(Trap::ArrayOutOfBounds),
            other => panic!("{}: unknown expectation {other:?}", path.display()),
        };
        assert_eq!(run_reviewed(engine, &path), expected, "{}", path.display());
    }
}

#[test]
fn reviewed_cases_with_inlining() {
    reviewed_cases(&engine(wasmtime::Inlining::Yes, OptLevel::Speed));
}

#[test]
fn reviewed_cases_without_inlining() {
    reviewed_cases(&engine(wasmtime::Inlining::No, OptLevel::Speed));
}

#[test]
fn reviewed_cases_unoptimized() {
    reviewed_cases(&engine(wasmtime::Inlining::No, OptLevel::None));
}

#[test]
fn checks_hold_with_inlining() {
    run_all(&engine(wasmtime::Inlining::Yes, OptLevel::Speed));
}

#[test]
fn checks_hold_without_inlining() {
    run_all(&engine(wasmtime::Inlining::No, OptLevel::Speed));
}

#[test]
fn checks_hold_unoptimized() {
    run_all(&engine(wasmtime::Inlining::No, OptLevel::None));
}

// Repeated native loads must preserve recursion-group member identity and
// cross-group references, including when a group's module indices differ.
// A and B have the same layout but occupy distinct positions in one group.
const REGISTRY_TYPES: &str = r#"
  (rec
    (type $A (struct (field (mut (ref null $B)))))
    (type $B (struct (field (mut (ref null $A))))))
  (type $Base (sub (struct (field i32))))
  (type $Child (sub $Base (struct (field i32) (field i64))))
  (type $As (array (mut (ref null $A))))
  (type $Factory (func (result (ref $A))))
"#;

fn native_registry_artifacts(engine: &Engine) -> (Vec<u8>, Vec<u8>) {
    let provider = format!(r#"(module {REGISTRY_TYPES}
      (func (export "make") (type $Factory) (result (ref $A))
        (struct.new $A (ref.null $B)))
      (func (export "wrong") (result (ref $B))
        (struct.new $B (ref.null $A))))"#);
    let consumer = format!(r#"(module
      (type $padding (array i64))
      {REGISTRY_TYPES}
      (import "provider" "make" (func $make (type $Factory)))
      (func (export "check") (result i32)
        (local $a (ref $A)) (local $as (ref $As))
        (local.set $a (call $make))
        (local.set $as (array.new $As (local.get $a) (i32.const 1)))
        (i32.add
          (i32.add
            (ref.test (ref $A) (local.get $a))
            (i32.shl (ref.test (ref $B) (local.get $a)) (i32.const 1)))
          (i32.add
            (i32.shl (ref.test (ref $Base)
              (struct.new $Child (i32.const 3) (i64.const 5))) (i32.const 2))
            (i32.shl (ref.test (ref $A)
              (array.get $As (local.get $as) (i32.const 0))) (i32.const 3))))))"#);
    (
        Module::new(engine, provider).unwrap().serialize().unwrap(),
        Module::new(engine, consumer).unwrap().serialize().unwrap(),
    )
}

fn check_native_registry_pair(engine: &Engine, provider: &[u8], consumer: &[u8]) {
    // SAFETY: both byte slices were serialized by this test using a compatible
    // engine. They are private immutable bytes, not arbitrary native input.
    let provider = unsafe { Module::deserialize(engine, provider) }.unwrap();
    let consumer = unsafe { Module::deserialize(engine, consumer) }.unwrap();
    let mut store = Store::new(engine, ());
    let source = Instance::new(&mut store, &provider, &[]).unwrap();
    let make = source.get_func(&mut store, "make").unwrap();
    let wrong = source.get_func(&mut store, "wrong").unwrap();
    assert!(Instance::new(&mut store, &consumer, &[wrong.into()]).is_err(),
        "same-layout recursion-group members must not match");
    let linked = Instance::new(&mut store, &consumer, &[make.into()]).unwrap();
    drop(provider);
    drop(consumer);
    store.gc(None).unwrap();
    assert_eq!(linked.get_typed_func::<(), i32>(&mut store, "check").unwrap()
        .call(&mut store, ()).unwrap(), 13);
}

#[test]
fn native_registry_reloads_preserve_recursive_types() {
    let engine = engine(wasmtime::Inlining::No, OptLevel::None);
    let (provider, consumer) = native_registry_artifacts(&engine);
    // With a live anchor, the repeated groups hit the registry. Without it,
    // each iteration also exercises unregistration and fresh registration.
    for anchored in [true, false] {
        let anchor = anchored.then(|| {
            // SAFETY: the artifact was produced above by this engine.
            unsafe { Module::deserialize(&engine, &provider) }.unwrap()
        });
        for _ in 0..3 {
            check_native_registry_pair(&engine, &provider, &consumer);
        }
        drop(anchor);
    }
    // Registration uses the actual receiving engine's type indices.
    let other_engine = self::engine(wasmtime::Inlining::No, OptLevel::None);
    check_native_registry_pair(&other_engine, &provider, &consumer);
}

#[test]
fn native_registry_concurrent_registration_and_drop() {
    let engine = engine(wasmtime::Inlining::No, OptLevel::None);
    let (provider, consumer) = native_registry_artifacts(&engine);
    let barrier = std::sync::Barrier::new(4);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                barrier.wait();
                for _ in 0..6 {
                    check_native_registry_pair(&engine, &provider, &consumer);
                }
            });
        }
    });
}

// Passive element initialization calls ref.func once for every element,
// including duplicate and imported references. The startup path must select
// the same code as later exports/ref.func, without changing function identity.
const STARTUP_FUNCREFS: &str = r#"(module
  (type $F (func (param i32) (result i32)))
  (import "host" "add3" (func $host (type $F)))
  (import "wasm" "add4" (func $foreign (type $F)))
  (table (export "table") 8 funcref)
  (func $add (export "add") (type $F) (param i32) (result i32)
    (i32.add (local.get 0) (i32.const 1)))
  (func $hidden (type $F) (param i32) (result i32)
    (i32.add (local.get 0) (i32.const 2)))
  (global $same (ref $F) (ref.func $add))
  (global $started (export "started") (mut i32) (i32.const 0))
  (elem (i32.const 0) func $add $add $host $foreign)
  (elem $passive (ref $F)
    (ref.func $hidden) (ref.func $add) (ref.func $hidden) (ref.func $foreign))
  (func $start
    (table.init $passive (i32.const 4) (i32.const 0) (i32.const 4))
    (global.set $started (i32.add
      (i32.add
        (call_indirect (type $F) (i32.const 10) (i32.const 0))
        (call_indirect (type $F) (i32.const 10) (i32.const 2)))
      (i32.add
        (call_indirect (type $F) (i32.const 10) (i32.const 4))
        (call_indirect (type $F) (i32.const 10) (i32.const 7))))))
  (start $start)
  (func (export "run") (param $index i32) (param $value i32) (result i32)
    (call_indirect (type $F) (local.get $value) (local.get $index)))
  (func (export "same") (result (ref $F)) (global.get $same))
  (func (export "hidden") (result (ref $F)) (ref.func $hidden))
  (func (export "host_ref") (result (ref $F)) (ref.func $host))
  (func (export "foreign_ref") (result (ref $F)) (ref.func $foreign))
  (func (export "drop") (elem.drop $passive))
  (func (export "copy") (param i32)
    (table.init $passive (i32.const 4) (i32.const 0) (local.get 0))))"#;

#[test]
fn native_startup_funcrefs_preserve_identity_and_imports() {
    for exports_only in [false, true] {
        let mut config = crate::runtime_config();
        config.compiler_inlining(wasmtime::Inlining::No);
        config.cranelift_opt_level(OptLevel::None);
        config.ferroscript_host_entries_for_exports_only(exports_only);
        let engine = Engine::new(&config).unwrap();
        let provider = Module::new(&engine, r#"(module
          (func (export "add4") (param i32) (result i32)
            (i32.add (local.get 0) (i32.const 4))))"#).unwrap();
        let bytes = Module::new(&engine, STARTUP_FUNCREFS).unwrap().serialize().unwrap();
        let mut foreign_store = Store::new(&engine, 0usize);
        let foreign_host = wasmtime::Func::wrap(&mut foreign_store, |x: i32| x + 3);
        for _ in 0..3 {
            // SAFETY: private bytes serialized above by this engine.
            let module = unsafe { Module::deserialize(&engine, &bytes) }.unwrap();
            let mut store = Store::new(&engine, 0usize);
            let foreign = Instance::new(&mut store, &provider, &[]).unwrap()
                .get_func(&mut store, "add4").unwrap();
            let host = wasmtime::Func::wrap(&mut store, |mut caller: Caller<'_, usize>, x: i32| {
                *caller.data_mut() += 1;
                x + 3
            });
            assert!(Instance::new(&mut store, &module, &[foreign_host.into(), foreign.into()]).is_err());
            assert_eq!(*store.data(), 0, "wrong-store imports must fail before startup");
            let instance = Instance::new(&mut store, &module, &[host.into(), foreign.into()]).unwrap();
            drop(module); // The instance and Store must pin the selected code.
            assert_eq!(*store.data(), 1);
            assert_eq!(instance.get_global(&mut store, "started").unwrap().get(&mut store).unwrap_i32(), 50);
            let table = instance.get_table(&mut store, "table").unwrap();
            let add = instance.get_func(&mut store, "add").unwrap();
            let same = instance.get_typed_func::<(), wasmtime::Func>(&mut store, "same").unwrap();
            let hidden = instance.get_typed_func::<(), wasmtime::Func>(&mut store, "hidden").unwrap();
            let host_ref = instance.get_typed_func::<(), wasmtime::Func>(&mut store, "host_ref").unwrap();
            let foreign_ref = instance.get_typed_func::<(), wasmtime::Func>(&mut store, "foreign_ref").unwrap();
            let run = instance.get_typed_func::<(i32, i32), i32>(&mut store, "run").unwrap();
            let mut pointers = Vec::new();
            for index in 0..8 {
                pointers.push(table.get(&mut store, index).unwrap().unwrap_func().unwrap().to_raw(&mut store));
            }
            assert_eq!(pointers[0], pointers[1]);
            assert_eq!(pointers[0], pointers[5]);
            assert_eq!(pointers[0], add.to_raw(&mut store));
            // Imports are copied into instance-local VMFunctionImport records;
            // their raw addresses need not equal the source handles' addresses.
            assert_eq!(pointers[2], host_ref.call(&mut store, ()).unwrap().to_raw(&mut store));
            assert_eq!(pointers[3], foreign_ref.call(&mut store, ()).unwrap().to_raw(&mut store));
            assert_eq!(pointers[3], pointers[7]);
            assert_eq!(pointers[4], pointers[6]);
            assert_ne!(pointers[0], pointers[4]);
            for _ in 0..8 {
                assert_eq!(same.call(&mut store, ()).unwrap().to_raw(&mut store), pointers[0]);
                assert_eq!(hidden.call(&mut store, ()).unwrap().to_raw(&mut store), pointers[4]);
                for (index, addend) in [1, 1, 3, 4, 2, 1, 2, 4].into_iter().enumerate() {
                    assert_eq!(run.call(&mut store, (index as i32, 20)).unwrap(), 20 + addend);
                }
            }
            // The hidden function has no host entry under exports-only policy;
            // only Wasm calls it. Exported and imported host entries still work.
            assert_eq!(add.typed::<i32, i32>(&store).unwrap().call(&mut store, 30).unwrap(), 31);
            instance.get_typed_func::<(), ()>(&mut store, "drop").unwrap().call(&mut store, ()).unwrap();
            let copy = instance.get_typed_func::<i32, ()>(&mut store, "copy").unwrap();
            copy.call(&mut store, 0).unwrap();
            assert_eq!(trap_of(copy.call(&mut store, 1).unwrap_err()), Trap::TableOutOfBounds);
            assert_eq!(run.call(&mut store, (4, 30)).unwrap(), 32);
        }
        let other_engine = self::engine(wasmtime::Inlining::No, OptLevel::None);
        let mut other_store = Store::new(&other_engine, ());
        assert!(Instance::new(&mut other_store, &provider, &[]).is_err());
    }
}

#[test]
fn native_startup_funcrefs_preserve_traps_and_host_errors() {
    let engine = engine(wasmtime::Inlining::No, OptLevel::None);
    let trapping = Module::new(&engine, r#"(module
      (type $F (func)) (table 1 funcref)
      (func $trap unreachable)
      (elem $passive func $trap $trap)
      (func $start
        (table.init $passive (i32.const 0) (i32.const 1) (i32.const 1))
        (call_indirect (type $F) (i32.const 0)))
      (start $start))"#).unwrap();
    let host_error = Module::new(&engine, r#"(module
      (type $F (func)) (import "host" "fail" (func $fail))
      (table 1 funcref) (elem (i32.const 0) func $fail)
      (func $start (call_indirect (type $F) (i32.const 0)))
      (start $start))"#).unwrap();
    let good = Module::new(&engine, r#"(module
      (func $f (export "f") (result i32) (i32.const 42))
      (elem func $f $f))"#).unwrap();
    let mut store = Store::new(&engine, 0usize);
    let fail = wasmtime::Func::wrap(&mut store, |mut caller: Caller<'_, usize>| -> wasmtime::Result<()> {
        *caller.data_mut() += 1;
        wasmtime::bail!("startup host error")
    });
    for n in 1..=3 {
        assert_eq!(trap_of(Instance::new(&mut store, &trapping, &[]).unwrap_err()), Trap::UnreachableCodeReached);
        let error = Instance::new(&mut store, &host_error, &[fail.into()]).unwrap_err();
        assert!(format!("{error:#}").contains("startup host error"));
        assert_eq!(*store.data(), n);
        let instance = Instance::new(&mut store, &good, &[]).unwrap();
        assert_eq!(instance.get_typed_func::<(), i32>(&mut store, "f").unwrap().call(&mut store, ()).unwrap(), 42);
    }
}

#[test]
fn native_registry_borrowed_singletons_preserve_full_keys() {
    let engine = engine(wasmtime::Inlining::No, OptLevel::None);
    // Flat and Frozen have no indexed references but differ in field mutability.
    // BrandA/B also have none, but their distinct positions in a multi-member
    // recursion group must prevent a singleton-key shortcut.
    let types = r#"
      (type $Flat (struct (field (mut i32)) (field anyref)))
      (type $Frozen (struct (field i32) (field anyref)))
      (rec (type $BrandA (struct (field i64)))
           (type $BrandB (struct (field i64))))
      (type $Identity (func (param i32 anyref externref funcref)
                            (result i32 anyref externref funcref)))"#;
    let provider = Module::new(&engine, format!(r#"(module {types}
      (func (export "flat") (result (ref $Flat))
        (struct.new $Flat (i32.const 20) (ref.i31 (i32.const 7))))
      (func (export "brand") (result (ref $BrandA))
        (struct.new $BrandA (i64.const 5)))
      (func (export "wrong_brand") (result (ref $BrandB))
        (struct.new $BrandB (i64.const 5)))
      (func (export "identity") (type $Identity)
        (param i32 anyref externref funcref) (result i32 anyref externref funcref)
        (local.get 0) (local.get 1) (local.get 2) (local.get 3)))"#))
        .unwrap().serialize().unwrap();
    let consumer = Module::new(&engine, format!(r#"(module
      (type $padding (array f64)) {types}
      (import "p" "flat" (func $flat (result (ref $Flat))))
      (import "p" "brand" (func $brand (result (ref $BrandA))))
      (import "p" "identity" (func $identity (type $Identity)))
      (func (export "check") (result i32)
        (local $value (ref $Flat))
        (local.set $value (call $flat))
        (if (ref.test (ref $Frozen) (local.get $value)) (then unreachable))
        (if (ref.test (ref $BrandB) (call $brand)) (then unreachable))
        (struct.set $Flat 0 (local.get $value) (i32.const 35))
        (call $identity
          (struct.get $Flat 0 (local.get $value))
          (struct.get $Flat 1 (local.get $value))
          (ref.null extern) (ref.null func))
        (drop) (drop)
        (i31.get_s (ref.cast (ref i31)))
        (i32.add)))"#)).unwrap().serialize().unwrap();
    for anchored in [false, true] {
        // SAFETY: both immutable artifacts were serialized above by this engine.
        let anchor = anchored.then(|| unsafe { Module::deserialize(&engine, &provider) }.unwrap());
        for _ in 0..3 {
            let provider = unsafe { Module::deserialize(&engine, &provider) }.unwrap();
            let consumer = unsafe { Module::deserialize(&engine, &consumer) }.unwrap();
            let mut store = Store::new(&engine, ());
            let source = Instance::new(&mut store, &provider, &[]).unwrap();
            let flat = source.get_func(&mut store, "flat").unwrap();
            let brand = source.get_func(&mut store, "brand").unwrap();
            let wrong_brand = source.get_func(&mut store, "wrong_brand").unwrap();
            let identity = source.get_func(&mut store, "identity").unwrap();
            assert!(Instance::new(&mut store, &consumer,
                &[flat.into(), wrong_brand.into(), identity.into()]).is_err());
            let linked = Instance::new(&mut store, &consumer,
                &[flat.into(), brand.into(), identity.into()]).unwrap();
            drop(provider);
            drop(consumer);
            store.gc(None).unwrap();
            assert_eq!(linked.get_typed_func::<(), i32>(&mut store, "check").unwrap()
                .call(&mut store, ()).unwrap(), 42);
        }
        drop(anchor);
    }
}

/// Native artifacts deserialize immutable name pools before linking. Atom IDs,
/// the serialized format, and later mutable insertion must stay compatible.
#[test]
fn native_string_pool_packed_storage() {
    use wasmtime_environ::{Atom, StringPool, prelude::TryClone};
    let input = vec!["", "東京", "alpha", "a\0b", "🦀"];
    let bytes = postcard::to_allocvec(&input).unwrap();
    let mut pool: StringPool = postcard::from_bytes(&bytes).unwrap();
    let compact_clone = pool.try_clone().unwrap();
    assert_eq!(postcard::to_allocvec(&compact_clone).unwrap(), bytes);
    for (index, text) in input.iter().enumerate() {
        let atom = pool.get_atom(text).unwrap();
        assert_eq!(atom.index(), index);
        assert_eq!(&pool[atom], *text);
    }
    assert_eq!(pool.get_atom("missing"), None);
    const ADDED: usize = 4096;
    for index in 0..ADDED {
        assert_eq!(
            pool.insert(&format!("added-{index}")).unwrap().index(),
            input.len() + index
        );
    }
    for (index, text) in input.iter().enumerate() {
        assert_eq!(pool.insert(text).unwrap().index(), index);
    }
    let encoded = postcard::to_allocvec(&pool).unwrap();
    let cloned = pool.try_clone().unwrap();
    drop(pool);
    assert_eq!(postcard::to_allocvec(&cloned).unwrap(), encoded);
    let restored: StringPool = postcard::from_bytes(&encoded).unwrap();
    assert_eq!(postcard::to_allocvec(&restored).unwrap(), encoded);
    assert_eq!(restored.len(), input.len() + ADDED);
    assert!(format!("{restored:?}").contains("alpha"));
    let bytes = postcard::to_allocvec(&vec!["b", "a", "b", "", "a", ""]).unwrap();
    let duplicates: StringPool = postcard::from_bytes(&bytes).unwrap();
    assert_eq!(duplicates.len(), 3);
    assert_eq!(duplicates.get_atom("b").unwrap().index(), 0);
    assert_eq!(duplicates.get_atom("a").unwrap().index(), 1);
    assert_eq!(duplicates.get_atom("").unwrap().index(), 2);
    let empty: StringPool =
        postcard::from_bytes(&postcard::to_allocvec(&Vec::<String>::new()).unwrap()).unwrap();
    assert_eq!(empty.len(), 0);
    let invalid: Atom = postcard::from_bytes(&postcard::to_allocvec(&u32::MAX).unwrap()).unwrap();
    assert_eq!(empty.get(invalid), None);
}
