# runtime-props lane: property and variable access, call protocol

Family (integrator, 21:00): property and variable access only: named reads
and writes (fs_read_named_property_at, set_property_value_at and their
misses, fs_property_split_at), get_property_or_array_value,
set_property_or_array_value, get_variable and global reads, method lookup
(fs_read_method_at). The call protocol moved to runtime-calls and object
creation/shapes/strings to runtime-alloc; the direct-call commit below was
finished before the split, and its notes are for runtime-calls.

## Measuring

`scripts/runtime-loop.sh --label NAME` (runtime-loop profile, ~35-95 s build)
runs the 20-workload fixed-work matrix on CPUs 20-29 with the runtime
precompiled. Exact process instructions (`perf stat`) are the metric; the
per-helper columns come from 997 Hz instruction sampling.

Per-helper sampling is noisy for small workloads (skid piles samples on
stall points); judge by exact process counts. The loop strips
`FERROSCRIPT_*` from workloads, so switches must be compiled in.
`FERROSCRIPT_UNITS_DUMP=DIR` (with a fresh `FERROSCRIPT_CACHE_DIR`) writes
units' WAT; `objdump -d --disassemble='wasm[0]::function[N]::NAME'` on the
precompiled runtime `.cwasm` (several per dir; pick the one with the
symbol) shows Cranelift's code. Tools under target/props (not committed):
`micro.sh LABEL js N` (instructions per iteration), `prof2.sh LABEL
WORKLOAD [period]`, `offsets.py`, `callers.py`, `steady.py`.

## Results (exact instructions, fixed-work matrix)

| Commit | Change | Effect |
| --- | --- | --- |
| d77992f6 | direct eval bailout scoped to the eval's function subtree | mandreel -7.1%, earley-boyer -10.5%, pdfjs -6.2%; get_variable 10.5G -> ~0 over the matrix |
| 8893d70d | get_property_or_array_value: Number keys on Array/typed array first | mandreel -7.4%, zlib -4.0%, gbemu -4.4%, pdfjs -2.5%, deltablue -1.9%; matrix -4.2% |
| aa2f0dc5 | eval proof dropped only below functions with their own eval | neutral; precise and tested |
| 6498f4e9 | direct calls: unit-local guard, numeric consumers of plain bodies, operand slicing | mandreel -0.94%, page ~-1%, PLB binarytrees -1.2%, spectral-norm -1.6%; `uint(i)` 334 -> 219, `s + id(i)` 292 -> 196, `id()` 90 -> 76 instructions per call |

| d50e93cf | global readers: hit only; miss through a funcref (`call_ref`), which Wasmtime cannot inline | mandreel -2.4%, page guest ~-1%; reader hit ~50 -> ~32 instructions |
| f599745b | global records hold data properties only; reader drops the accessor test | mandreel -3.5%, richards -1.5%, earley-boyer -2.0%, binarytrees -2.2% |
| bdab9cce | runtime fs_read_named_property_at: own hit split from the other-shape paths | richards -2.3%, gbemu -1.8%, deltablue -1.3%, earley-boyer -1.1%, typescript -0.9%, box2d -0.9% |
| 41616df6 | global reads in loops of large unit functions: hit inline (hit epoch, no null test) | mandreel -3.44%, binarytrees -0.46%, earley-boyer -0.30%, richards -0.22%; mandreel unit wasm +3.9% |
| 842d7738 | get_property_or_array_value: Number-key Array/typed-array entry, general body called | mandreel -0.72%, gbemu -0.46%, zlib -0.41%, deltablue -0.30% |
| f01c0ea1 | unit named reads in loops of large functions: own hit inline (`inline_split_at`) | box2d -2.05%, typescript -0.41%, raytrace -0.38%, gbemu +0.46% |
| e49558c9 | unit named stores in loops of large functions: own store inline; dictionary store sites marked (cell offset 24 = -1) | box2d -0.93%, typescript -0.19%, gbemu flat |
| ab16cc9f | unit-local read entry `$fs_unit_read_at` (own hit, dictionary hint) inlined into small functions; not for tiered programs | richards -9.5%, deltablue -4.8%, binarytrees -3.9%, earley-boyer -2.3%, typescript -1.7%, gbemu -1.0%, crypto -0.5%, box2d -0.4%; nbody +0.9%, splay +0.5% |
| c12f86ee | unit-local store entry `$fs_unit_store_at`; adds go to the runtime's add path (`fs_set_property_add_at`), other misses to set_property_value_miss | typescript -1.06%, richards -2.2%, deltablue -0.6%, box2d -0.3%; earley-boyer +0.8%, splay +0.6%, raytrace +0.5%, nbody +0.5% |
| 56f97afc | add path: on a transition-key mismatch, the shape hint table's first probe (every instance starts at one empty shape whose recent transition flips when constructors alternate) | raytrace -0.60%, deltablue -0.46%, typescript -0.42%, earley-boyer +0.13%; alternating-constructor micro 2,536 -> 1,947 per iteration |
| 2b655fc3 | tier-up batches take the unit-local read/store entries (fixes the failed Zoo tiering gate) | tiered vs eager: richards +13.5% -> -0.1%, deltablue +5.9% -> 0.0%; page ~+5.8M (tier-up compile, +0.5% of the gate's cold page) |
| f3001104 | polymorphic inherited reads: `fs_read_chain_direct` reads the holder at the chain cache record's hint; method sites send unrecorded shapes to `fs_read_method_other_shape` | richards -1.9%, deltablue -0.5%, raytrace -0.4%, typescript -0.35%, pdfjs +0.13%; 4-class polymorphic call 1,016 -> 759 (monomorphic 605) |
| 80bd286e | split reads (`o.x` feeding arithmetic) at loop sites of large functions inline (`inline_split_at`) | box2d -2.37% |
| 433d1a7c | functions under 700 instructions with 8+ split/store loop sites take all loop sites inline; dictionary-marked inline stores call set_property_value_miss directly | plb-nbody -4.83%, gbemu -1.71%, box2d -1.13%, splay -0.15%, crypto -0.15% |
| 1bb2391d | inline reads at sites without a recorded own shape: a dictionary's entry hint inline | gbemu -4.29%, typescript -0.97%; page +0-0.17% (compile) |
| a2522bd4 | inline stores at dictionary-marked sites: the entry hint store inline | gbemu -1.77%; plb-nbody +0.16% |
| c2d5d63a | fs_read_method_at: non-Object receivers tail-call `fs_read_method_nonobject` (smaller body) | deltablue -0.73%, richards -0.61%, typescript -0.24%; pdfjs +0.17%, raytrace +0.11% |
| 56252f22 | fs_read_method_at: holder cache before the own hint; unrecorded shapes tail-call `fs_read_method_hint_at` | deltablue -1.07%, richards -0.10%, typescript -0.07% |

### Design in brief

- get_variable: only `with` or an eval in the script function itself bails
  the whole script. Global readers (src/global_records.rs): hit only, miss
  through a funcref.
- Units import the runtime's entries, which Wasmtime never inlines across
  modules. Loop sites of large functions (700+ WAT instructions,
  `global_records::INLINE_CALLER_SIZE`) take global reads, named reads and
  stores inline (`src/lookups.rs inline_loop_reads`); small functions call
  the unit-local `$fs_unit_read_at` / `$fs_unit_store_at`, which Wasmtime
  inlines. Tiered programs' program units do not take them (compile cost);
  their tier-up batches do. Store sites get a dictionary mark from
  set_property_value_miss (cell offset 24 = -1). Inline sites are AST
  instructions (raw WAT makes `local_slots` treat the function as opaque);
  no `;;` comments inside `flat_body` input.
- Cranelift saves callee-saved registers for the whole function (no
  shrink-wrapping), so cold paths with many live values tax every hit.

## Measured, not landed
- **First values array sized from the transition chain** (session 4):
  5-/7-field micros -7%/-13%, but typescript +8k faults and earley-boyer
  +3.4% (exact length) or typescript +3.5% (rounded sizes). Needs a
  per-constructor record of final sizes (runtime-alloc's area).
- **call_ref to fs_compact_value from site paths**: the call protocol
  treats an unknown `call_ref` as entering code (typescript +3.6G); raw
  `call_ref`s in runtime code need `call_protocol::enters_code`.
- **Runtime entry splits** of named reads: Cranelift still saves 4-5
  registers in the small entries (raytrace +2%, gbemu up to +10.5%).
- **Unit-local method entry**: richards -1.4%, but deltablue +0.9%,
  raytrace +0.8%, nbody +1.2% (most method sites take other paths).
- **fs_read_method_at entry split** (session 6; hit paths in a small entry
  that tail-calls the full body, renamed `fs_read_method_full`), vs s6base:
  - depth-1 hint only: richards -1.6%; deltablue +0.8%, raytrace +1.1%,
    nbody +1.3% (dictionary `Math`, depth-2 methods pay both bodies).
  - + dictionary own entry + holder cache (255 instructions, 3 spills):
    deltablue -3.5%, richards -1.5%; raytrace +1.1%, nbody +1.4%, crypto
    +0.6%, pdfjs +0.6%, gbemu +0.35%. Mixed, not landed.
  - + compact own slot, or + the whole direct-holder block (566
    instructions, 5 spills): the hit gains vanish (deltablue -1.5/-1.8%,
    richards 0/-0.5%), raytrace/pdfjs still +0.5-0.7%.
  Every path added to the entry raises register pressure on all of them.
- **Add path grow split** (session 6; `fs_add_grown` tail call so the add
  path makes no ordinary call): neutral (earley-boyer +0.6%); Cranelift
  still saves rbx, r12-r15 in fs_set_property_add_at (pressure, not calls).

## Evidence for a Wasmtime lane (not changed here)

- Inlining: the sum-size test (2,000 CLIF values) precedes the small-callee
  rule, so large callers inline nothing, and nothing is inlined across
  modules (a unit's runtime calls). Session 3 works around both in WAT.
- Every `ref.test`/`br_on_cast` is ~10 instructions (null and i31 tests, GC
  heap base and expected type id reloaded from vmctx, no fused branch).
- Small functions with a tail call still save rbx, r12-r15.

## Slow checks (02:30, release build of c12f86ee)

Against the main probe: mandreel -24.8%, richards -18.3%, earley-boyer
-15.0%, deltablue -10.1%, gbemu -9.3%, box2d -6.4%, typescript -6.0%;
splay +0.8%, nbody +1.0%. The page is bimodal (~450M or ~455M).

## Coordination notes

- runtime-arrays: typed-array element reads cost ~320 instructions each
  (above); fs_get_numeric_index / fs_typedarray_get_f64_fast top mandreel.
- Tier 0 leaks a `var` from an eval inside a strict class computed key
  (`--tiered` prints 42 for the K case that script mode gets right as 2).
  Pre-existing; not in this family.

## Session 5 notes (2026-11-09)

- Integrator: `steady.py` navier-stokes fails with "1 compilations inside
  the steady window" at 906032d0 too (pre-existing, from a trunk merge).
- Wasmtime's inliner stops at caller + callee > 2,000 CLIF values: when a
  function's loop sites go inline, all of them must (splitting only
  splits/stores grew nbody's `advance`, +2.65%). Routing inline misses
  through the unit entries repeats the own test (splay +0.76%).
- gbemu's hot loops run on the dictionary-mode emulator object;
  `perf record --call-graph fp --user-callchains` with the perf-map shim
  attributes callers (target/props/callers.py).
- The tarnik AST has no `br_on_cast`: inline sites pay `ref.test` +
  `ref.cast` (~20 instructions per type test pair).

## Session 6 notes (2026-11-09, s6base = 1f706038)

Session total (exact, fixed-work matrix): deltablue -1.79%, richards
-0.71%, typescript -0.30%, nbody -0.15%, box2d -0.06%, crypto -0.06%;
pdfjs +0.13%; page flat (5 reps: 0.4499G low mode vs 0.4505G, faults
7.2-7.3k). Correctness: tests/js `method` (12), `class` (41), `string`
(31), `prototype` (12), `primitive` (2) pass; polymorphic/own/dictionary
method micro matches main. Shrinking fs_read_method_at's body pays where
an entry split did not: cold paths moved out by tail call stop taxing
the hit paths' registers without a second test on misses.


- `new V(i,1,2)` with an empty body: 627 instructions (require_constructor,
  new site, create_object, three fs_box_number, the call): runtime-calls /
  runtime-alloc. First `this.x =` add: +318 (allocates the 4-slot values
  array); adds 2-3: +181 each; adds 4-5: +300 each (grow 4 -> 6 plus copy
  with a card mark per element).
- fs_set_property_add_at's hit path: ~110 machine instructions (20 are
  stack check and register saves); allocation is an inline bump.
- `p.get1()` monomorphic method call: 442 per call; fs_call_scalar_flip +
  fs_call_scalar0_split are 65%, fs_read_method_at 7% (~30): the call
  protocol is runtime-calls' (told via this doc).
- deltablue's fs_read_method_at (19%): ~36% of its samples in the
  direct-holder block, ~34% in the entry/object test, the rest in the
  holder-cache and other-shape paths. Sampling: the host caps perf at
  3 kHz; use a 1M period and a 10-20x driver (target/props/prof2.sh with
  inputs/*40.js) for in-function offsets.

## Next

1. Method reads: keep shrinking fs_read_method_at's body (done: non-Object
   cases, own hint/other shape). Candidates: the direct holder's key-hint
   refill and accessor sub-paths; the same treatment for
   fs_read_named_property_at's and set_property_value_at's runtime bodies.
   Attribute raytrace's and pdfjs's method-site paths first.
2. gbemu: fs_read_named_property_at is still 1.1G (14%); sites with a
   recorded own shape see the dictionary; set_property_value_miss 5.6%.
3. Add path: the first add's values allocation (+137 over later adds) is
   the largest piece left; sizing needs a per-constructor record
   (runtime-alloc's area; see "First values array" above).
4. Split reads in small functions call the imported fs_property_split_at
   (no unit-local split entry).
5. Zoo scores and a release build were not run in sessions 5-6.
