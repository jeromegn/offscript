# hints-v2: making TypeScript hints pay off in `--mode js`

Lane goal: hinted generic code (Bowser running sourcemapped TypeScript with
`--mode js`) should be several times faster than untyped code, by selecting
representations behind guards with exact JS semantics. Background and the
existing facts: docs/typescript-hints.md.

## Results (instructions:u, runtime precompiled, cached unit)

Programs in `target/hv2/x/` (not committed): PLB nbody `6.ts` with
`bodies[i]!` (tsrs enables `noUncheckedIndexedAccess`), 100k steps;
spectral-norm `7.ts` at 1000 (`.js`: the same with types stripped);
binarytrees `1.ts` at 15; `.js` rows run the upstream JS with the input
inlined. Runner: `target/hv2/xeng.sh CLI NAME` (CPU 23).

| Program | TS hints | TS no hints | JS | QuickJS-NG | V8 jitless |
| --- | ---: | ---: | ---: | ---: | ---: |
| nbody | **2.61 G** | 4.08 G | 4.00 G | 3.81 G | 4.05 G |
| spectral-norm | 31.81 G | 35.26 G | 35.18 G | 43.27 G | **31.13 G** |
| binarytrees | **5.97 G** | 7.31 G | 7.22 G | 13.72 G | 6.14 G |

Main `8b7618cf` (probe): nbody 5.03 G hinted / 4.79 G unhinted; spectral
58.26 G / 70.17 G; binarytrees 9.81 G / 10.41 G. Native TypeScript rejects
all three upstream programs on this build and on main (nbody: interface;
binarytrees: return types; `bench/plb/binarytrees-native.ts` gets "checked
type disagrees" here, "unknown type alias" on main); see the native-ts
lane for its own figures. Instruction counts across engines are not wall
time: V8's and QuickJS's instructions per op differ from Wasmtime code's.

nbody steps (100k, hinted; rows with * ran without the unit cache, so only
differences within them compare): merge 4.642 G* -> pair helpers 4.219 G*
-> property sites 3.865 G* -> typed copy only 3.126 G -> const reads and
branch tests 2.815 G -> pair boxes 2.691 G -> element reads 2.612 G.
Class `Vec.add` loop (1M, `target/hv2/ctor.ts`): 2.405 G -> 2.050 G.

Cold (empty unit cache), nbody 7 steps: main 423 M hinted; branch 581 M.
The hinted unit is about 45% larger and compiles about 50% longer in
Wasmtime: inline fast paths cost code. Unhinted output is unaffected by the
hinted-only changes and 0.1-0.2% smaller from shaped literals.

## What changed (this session)

1. **Inline pair helpers** (`addition_pairs.rs` `Helper::inline`,
   `inline_calls`; `numeric_locals.rs` `inline_pair_calls`). A pair helper
   call costs 20-30 instructions of frame setup around one f64 op, and
   Wasmtime never inlines into callers over its 2,000-byte sum threshold
   (`vendor/wasmtime/src/compile.rs`). Hinted bodies run the helper's checks
   and op on scratch locals (`$fs_inline_*`), calling it when they fail. A
   call followed by `return` stays (numeric returns need it).
2. **Inline property sites** (`lookups.rs` `inline_split_at`,
   `inline_store_at`): the read-site pass expands split reads and replacing
   stores in functions with the `$fs_inline_site` local.
3. **Typed copy only** (`type_hints.rs` `TYPED_COPY`): an inline entry's
   typed copy is a block labelled `$fs_typed_copy`; inlining applies there
   (`$fs_inline_copy` marks such functions). Other functions of a typed
   program inline throughout when they loop or have at most 300
   instructions (`inline_everywhere`). Their boxes stay `struct.new`
   (`constant_numbers.rs`), so `call_protocol::duplicable` accepts that.
4. **Pair boxes and dense element reads** inline (`inline_box`,
   `inline_element`).
5. **Const reads** (all code; `global_records.rs`): reads of the script's
   own top-level `const` cache the value in a per-name global once a read
   returns it (TDZ still throws; `undefined` never cached).
6. **Unboxed branch tests** (all code; `late_cleanup.rs` `boolean_i32`).
7. **Shaped literals** (all code; `oxc.rs` `oxc_shaped_literal`,
   `wasm.rs` `fs_new_literal`): literals of 1-6 plain named data properties
   evaluate values into locals, then one call makes the object with a shape
   from a 256-entry cache by key sequence. Per-site globals were tried and
   dropped: unit globals must not collide with the runtime's.

Tests: `tests/modules.rs` hint tests (10, including
`hinted_inline_fast_paths_keep_untyped_behavior` and
`typed_programs_inline_small_methods_exactly`, which assert the inline
paths were generated); `tests/js/global-const-read-cache.js`,
`tests/js/object-literal-shapes.js`; full tests/js (564) and `cargo test
--lib` (460) pass. Perf gate vs main passes (splay -12.4% instructions).

## Where the time goes now

- nbody (hinted): the body itself 54%; `Math.sqrt` about 11% (`Math`
  record read, `fs_read_method_at`, `fs_intrinsic_sqrt_1_split`); the
  `bodies` const reader 3%; initial field reads 2.4%.
- `Vec.add` loop: variable lookups of `Vec` inside its own method about
  16% (`get_variable`: the top level is opaque to the binding pass because
  its scope goes to `$oxc_outer_class_scope`); `fs_call_scalar` 13% (the
  constructor call) and `fs_call_scalar1` 8% (the method call);
  `create_object` 8%; `is_new_target`, `fs_should_defer_receiver_allocation`,
  `fs_require_constructor` together 7%.
- binarytrees: `fs_new_literal` (mostly allocation) and the checksum
  recursion; about 300 instructions per literal iteration (main 707).

## Lever 1 and the native layout (not built yet; analysis)

Native records (`src/lower.rs` `record_type`): `$fs_record_N`, a flat struct
of the shape's fields, f64 for `number`, mutable for classes, no header. A
record reaching generic code (`escapes`, `src/shapes.rs`) is a generic object
instead. Generic objects: `$Object` = `$PropertyMap` (9 fields: key_filter,
entries, size, interner, identity, shape, values, own_prototype, value),
compact properties in `values: [mut anyref]` by shape slot, Numbers boxed.

Measured: once the hit paths are inline, a hinted field read is a shape
check, two loads, a Number cast and a load; a write adds one nursery box.
Boxing is now a few percent of nbody; call overhead was most of it. So the
representation change is second-order for speed today, but it is what lets
native islands and generic code share objects. A shared layout would be
`(sub $Object (struct <the 9 fields> (field (mut f64))...))`. Required:

- Generic side: `$Object`/`$PropertyMap` become non-final, still identical
  so they stay one type; measure `ref.test $Object` (subtype check instead of
  exact). A typed slot needs a marker in `values` and every reader of
  `$PropertyMap $values` (about 67 in `vendor/jawsm/src/wasm.rs`, plus
  `lookups.rs`, `element_reads.rs`, `compact_properties.rs`, construction)
  must read the struct field; writes of non-numbers transition the slot back.
- Native side: records carry the 48-byte header (shape, shared empty values
  array, prototype); field access is unchanged (`struct.get` on the
  subtype); an escaping record is the same object, so no copy.

## Next steps

1. Class self-references (`Vec` inside `Vec`'s methods): resolve the inner
   class binding statically, or cache it per site; then direct calls for
   `new C(...)` with a known class (as `fs_direct_target` does for calls).
2. `Math.sqrt` and other intrinsic calls in loops: inline the code-index
   guard and `f64.sqrt` in typed copies.
3. Shrink inline sequences (one cast via `br_on_cast`, shared miss paths)
   to win back cold compile time.
4. Lever 1 representation per the analysis above.

## Notes

- Release CLI: `scripts/cargo.sh build --release --locked --offline --bin
  ferroscript -j 8`; `agent-cargo.sh` forces the test262 profile.
- Measuring: `FERROSCRIPT_CACHE_DIR` must be absolute and its `runtimes`
  directory 0700 or created by ferroscript; otherwise nothing is cached and
  every run recompiles. Key precompiled dirs on the binary's hash.
- `src/lookups.rs` replaces the DSL bodies of `set_property_value_at` and
  friends (`site_paths`); edit there, not in `vendor/jawsm/src/wasm.rs`.
- WAT of a unit: `FERROSCRIPT_UNITS_WASM_DUMP=DIR`, then a wasmprinter-based
  printer (`target/hv2/watp`, scratch).
