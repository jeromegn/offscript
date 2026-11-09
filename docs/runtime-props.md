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

**Sampling caveat.** Per-helper attribution needs thousands of samples;
skid piles samples on stall points, and for small workloads helper deltas
of a few hundred M are noise (even between runs of one binary). Judge by
exact process counts. The loop strips `FERROSCRIPT_*` variables from the
workloads' environment, so experiment switches must be compiled in.
`FERROSCRIPT_UNITS_DUMP=DIR` (an existing directory, with a fresh
`FERROSCRIPT_CACHE_DIR`) writes each compiled unit's WAT;
`objdump -d --disassemble='wasm[0]::function[N]::NAME'` on the precompiled
runtime `.cwasm` (it carries symbols) shows Cranelift's code.
Micro tools under target/props (not committed): `micro.sh LABEL js N`,
`prof2.sh LABEL WORKLOAD` (perf-map profile), `offsets.py`, `callers.py`,
`steady.py PROBE CPU names` (the Zoo tiering gate with a runtime-loop
`tier0_steady`). Use absolute FERROSCRIPT_CACHE_DIR paths.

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

### Sessions 1-3 in brief

- get_variable: only `with` or an eval in the script function itself bails
  the whole script (tests/js/eval-scoped-global-names.js). Global readers
  (src/global_records.rs): hit only, miss through a funcref.
- Cranelift saves callee-saved registers for the whole function (no
  shrink-wrapping), so cold paths with many live values tax every hit.

### Session 3: units call the runtime across modules

Units import the runtime's entries, which Wasmtime never inlines across
modules. Loop sites of large functions (700+ WAT instructions,
`global_records::INLINE_CALLER_SIZE`) take global reads, named reads and
stores inline (`src/lookups.rs inline_loop_reads`); small functions call
the unit-local entries `$fs_unit_read_at` / `$fs_unit_store_at`, which
Wasmtime inlines (own hit, dictionary entry hint, else the runtime's).
The program unit of a tiered program does not take them (page +2.3%
compile); its tier-up batches do (session 4). Store sites get a
dictionary mark from set_property_value_miss (cell offset 24 = -1).
Raw WAT in unit functions makes `local_slots` treat the whole function as
opaque, so inline sites are AST instructions. `flat_body` joins lines: no
`;;` comments in its input (the text path fails to parse).

## Measured, not landed
- **First values array sized from the transition chain** (session 4):
  5-/7-field micros -7%/-13%, but typescript +8k faults and earley-boyer
  +3.4% (exact length) or typescript +3.5% (rounded sizes). Needs a
  per-constructor record of final sizes (runtime-alloc's area).
- **call_ref to fs_compact_value from site paths**: the call protocol
  treats an unknown `call_ref` as entering code (typescript +3.6G); raw
  `call_ref`s in runtime code need `call_protocol::enters_code`.
- **Runtime entry splits** (hit-only entries tail-calling the full body):
  Cranelift still saves 4-5 registers in the small entries (raytrace
  +2%, gbemu up to +10.5%).
- **Unit-local method entry**: richards -1.4%, but deltablue +0.9%,
  raytrace +0.8%, nbody +1.2% (most method sites take other paths).
- **Session 5 policy variants**: see Session 5 notes.

## Evidence for a Wasmtime lane (not changed here)

- Inlining: the sum-size test (2,000 CLIF values) precedes the small-callee
  rule, so large callers inline nothing, and nothing is inlined across
  modules (a unit's runtime calls). Session 3 works around both in WAT.
- Every `ref.test`/`br_on_cast` is ~10 instructions (null and i31 tests, GC
  heap base and expected type id reloaded from vmctx, no fused branch).
- Small functions with a tail call still save rbx, r12-r15.

## Slow checks (02:30, release build of c12f86ee)

Exact instructions against the main probe: mandreel -24.8%, richards
-18.3%, earley-boyer -15.0%, deltablue -10.1%, gbemu -9.3%, box2d -6.4%,
typescript -6.0%; splay +0.8%, nbody +1.0%. The page is bimodal (~450M or
~455M in any build): compare repeated runs, not one.

## Coordination notes

- runtime-arrays: typed-array element reads cost ~320 instructions each
  (above); fs_get_numeric_index / fs_typedarray_get_f64_fast top mandreel.
- Tier 0 leaks a `var` from an eval inside a strict class computed key
  (`--tiered` prints 42 for the K case that script mode gets right as 2).
  Pre-existing; not in this family.

## Session 5 notes (2026-11-09)

Session total vs its start (906032d0, exact, fixed-work matrix): gbemu
-7.60%, plb-nbody -4.67%, box2d -3.51%, typescript -0.94%, splay -0.21%,
crypto -0.16%; raytrace +0.05%, page flat (5 reps: 449.9M, its low mode).
The ad1050af tiering-gate failure (richards +13.4%) was fixed by 2b655fc3:
richards eager vs tier 2 is -0.00% at HEAD, deltablue +0.24%, raytrace
+0.43%, splay +0.95%, crypto -0.03%.

- **Integrator:** `steady.py` navier-stokes fails with "1 compilations
  inside the steady window" at HEAD *and* at the session start (906032d0,
  runtime-loop `tier0_steady`). Pre-existing, from the trunk merge.
- Wasmtime's inliner stops at caller + callee > 2,000 CLIF values, so a
  medium function with many loop sites (nbody's `advance`, ~400 WAT
  instructions, 33 sites) called most unit entries out of line. Gate by
  split/store sites only: counting plain reads cost earley-boyer/gbemu
  +0.5% (polymorphic misses); inlining only splits/stores *grew* the
  function so Wasmtime inlined fewer of the rest (nbody +2.65%, splay
  +0.34%): when a function goes inline, all its loop sites must.
- Routing inline misses or large functions' other sites through the unit
  entries (`local_site_calls` on inline blocks) was worse (splay +0.76%,
  raytrace +0.32%): the entry repeats the own test.
- gbemu's hot loops (function-998, -967) run on the dictionary-mode
  emulator object; `perf record --call-graph fp --user-callchains` with
  the perf-map shim attributes callers (target/props/callers.py).
- The tarnik AST has no `br_on_cast`: inline sites pay `ref.test` +
  `ref.cast` (~20 instructions per type test pair).
- Perf-gate output size is `ferroscript compile` (whole program): these
  unit-path changes leave it byte-identical.

## Next

1. gbemu: fs_read_named_property_at is still 1.1G (14%); the rest comes
   from sites with a recorded own shape that see the dictionary (the
   inline test misses at the shape) and from small functions'
   fs_unit_read_at tail calls. set_property_value_miss 5.6%.
2. Add path cost (raytrace 16.5%, earley-boyer 13.3% self in
   fs_set_property_add_at): split the grow/allocation path out.
3. fs_read_method_at monomorphic hit (~85 instructions): deltablue 17.7%,
   richards 13.7%.
4. Split reads in small functions call the imported fs_property_split_at
   (no unit-local split entry); a local one inlined by Wasmtime may help
   small numeric functions (spectral-norm/raytrace style).
5. Zoo scores and a release build were not run this session.
