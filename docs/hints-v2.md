# hints-v2: making TypeScript hints pay off in `--mode js`

Lane goal: hinted generic code (Bowser running sourcemapped TypeScript with
`--mode js`) should be several times faster than untyped code, by selecting
representations behind guards with exact JS semantics. Background and the
existing facts: docs/typescript-hints.md.

## Results (instructions:u, runtime precompiled, cached unit unless noted)

PLB nbody `6.ts` with `bodies[i]!` (tsrs enables `noUncheckedIndexedAccess`),
100k `advance` steps; copies in `target/hv2/` (not committed). Output checked
(`-0.169075164` / `-0.169079859`).

| Build | hinted | `--no-type-hints` |
| --- | ---: | ---: |
| main `8b7618cf` (probe `ferroscript-main`) | 5.028 G | 4.794 G |
| session start (merge `9b659950`) | 4.642 G * | 4.651 G * |
| + inline pair helpers (`d4f053d7`) | 4.219 G * | 4.651 G * |
| + inline split reads and stores (`e38980ac`) | 3.865 G * | 4.651 G * |
| + typed copy only, inline boxes (`df1edbc4`) | 3.126 G | 4.342 G |
| + const reads, unboxed branch tests (next commit) | 2.815 G | 4.085 G |

\* measured without the unit cache (each run recompiled; about 0.55 G of
compile for hinted, 0.3 G unhinted), so only differences within those rows
compare. Hints went from 5% *slower* than none on main to 31% faster.

Cold (empty unit cache), 7 steps: main 423 M hinted / 408 M unhinted; branch
543 M / 425 M. The hinted unit is 30.2 KB Wasm (main 20.8 KB) and compiles in
24 ms in Wasmtime (main 16 ms): inline fast paths cost code. Unhinted output
is unaffected by the hinted-only changes.

Other workloads (main -> branch, hinted / unhinted, cached): spectral-norm
7.ts at 1000: 58.26 G / 70.17 G -> 31.81 G / 35.26 G (mostly trunk's
typed-array work); binarytrees 1.ts at 15: 9.81 G / 10.41 G -> 9.20 G / 9.93 G.

## What changed (this session)

1. **Inline pair helpers** (`addition_pairs.rs` `Helper::inline`,
   `inline_calls`; `numeric_locals.rs` `inline_pair_calls`). A pair helper
   call costs 20-30 instructions of frame setup around one f64 op, and
   Wasmtime never inlines into callers over its 2,000-byte sum threshold
   (`vendor/wasmtime/src/compile.rs`), which hinted loop bodies always
   exceed. Hinted bodies take the helper's checks and op on scratch locals
   (`$fs_inline_*`) and call it only when the checks fail.
2. **Inline property sites** (`lookups.rs` `inline_split_at`,
   `inline_store_at`). numeric_locals adds `$fs_inline_site` (i32) to hinted
   bodies; the read-site pass expands split reads (cell shape id at +24,
   slot at +28, Number value) and replacing stores (slot hint at +0, key and
   all-default attributes) there. Structured instructions only.
3. **Typed copy only** (`type_hints.rs` `TYPED_COPY`). An inline entry is
   guard, `if (block $fs_typed_copy ...)`, original rest. Inlining applies
   only inside the labelled block (`$fs_inline_copy` marks such functions);
   separate typed functions inline everywhere. `constant_numbers.rs` leaves
   hinted bodies' `struct.new $Number` inline (no small-integer pool call).
4. **Const reads** (`global_records.rs` `const_function`; translator
   `global_const_names` in `vendor/jawsm/src/{lib,oxc}.rs`). Reads of the
   script's own top-level `const` call `$fs_global_const_<name>`, which keeps
   the value in a global once a read returns it. Exact: an initialized const
   never changes; TDZ reads throw in the runtime; `undefined` is not cached;
   redeclaration is rejected (also in the REPL). Applies to all code. Not
   done for deferred lazy batches (their translator lacks the names).
5. **Unboxed branch tests** (`late_cleanup.rs` `boolean_i32`): `f64.lt
   ref.i31 call $cast_ref_to_i32_bool` and the other f64/i32/i64 compares
   now drop the box and call, as i32 compares already did. All code.

Tests: `tests/modules.rs` hint tests (8) pass after each step; `cargo test
--lib` passed after step 2; `tests/js/global-const-read-cache.js` (TDZ,
undefined, mutation, global property of the same name, assignment, closures,
shadowing, eval).

## Where nbody's time goes now (hinted, `FERROSCRIPT_PERF_MAP=1`)

Before steps 4-5: body 43%, `fs_get_numeric_index` 6.6% (`bodies[j]`),
`fs_pair_local_box` 6.3% and `fs_lazy_box` 3.1% (pair values boxed for
stores), global reads ~14% (`bodies` through `fs_global_read`; `Math` through
`fs_global_read_8320`, `variablemap_get`, `get_variable_slow`),
`fs_read_method_at` 3.6% (`Math.sqrt`), `fs_read_named_property_at` 3.2%.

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

1. Land steps 4-5 (perf gate run in progress at handoff).
2. Global object reads in loops (`Math`): cache the record per name in
   hinted bodies; `Math.sqrt` method read (`fs_read_method_at`).
3. Inline the pair value box for stores (`fs_pair_local_box`) and
   `fs_get_numeric_index` for dense Arrays in the typed copy.
4. Shrink inline sequences (one cast via `br_on_cast` text, shared miss
   paths) to win back cold compile time; consider loop-only inlining.
5. Lever 1 representation per the analysis above; lever 3 (pre-shaped
   construction).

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
