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

Session 1: matrix total 281.25G -> 264.80G (-5.85%). Against main 9ac4339f: mandreel
-18.5%, zlib -21.7%, gbemu -7.2%, earley-boyer -10.8%, pdfjs -6.2% (these
include trunk changes since the frozen probe).

### Sessions 1-2 in brief

- get_variable: only `with` or an eval in the script function itself bails
  the whole script; a function with its own direct eval drops the global
  proof for its subtree (tests/js/eval-scoped-global-names.js).
- Global readers (src/global_records.rs): hit only, miss through a funcref
  (`call_ref`, never inlined); records hold data properties only, and every
  in-place accessor conversion bumps `fs_global_read_epoch`.
- Runtime read entries are generated WAT (src/lookups.rs `site_paths`).
  Cranelift saves callee-saved registers for the whole function (no
  shrink-wrapping), so cold paths with many live values tax every hit.

### Session 3: units call the runtime across modules

Units import `fs_read_named_property_at`, `set_property_value_at` and the
rest, so Wasmtime can never inline them (cross-module), and a unit's global
reader is inlined only into callers under the 2,000-byte sum threshold.
Each hit paid a call, the entry's frame and stack check. Three fixes, all
unit-only (whole modules keep their output size; they already install
their own read entry):

- **Loop sites of large functions** (700+ WAT instructions,
  `global_records::INLINE_CALLER_SIZE`): global reads, named reads and
  named stores take the hit inline (`inline_read`, `inline_split_at`,
  `inline_store_at`, all `src/lookups.rs inline_loop_reads`). A per-name
  hit epoch (`$fs_global_record_N_hit`) is current only with a data record,
  so the inline global read is one compare and a load. Inline named reads
  first test that the site recorded an own shape (dictionary sites: one
  load, then the call); store sites get a dictionary mark from
  set_property_value_miss (cell offset 24 = -1, unused by stores).
  Inlining every global read site instead of loop sites only: mandreel
  -0.26% more for +31% unit cwasm; not worth it.
- **Unit-local read entry** (`$fs_unit_read_at`, `local_read_entry`): small
  functions call a ~150-byte unit function (own hit by shape id, dictionary
  entry hint, else `return_call` to the runtime's), which Wasmtime inlines.
  Without the dictionary path gbemu's opcode functions regressed +1.7%;
  with it gbemu -1.0%. Not for tiered programs, which compile units while
  running: page +2.3% instructions from the extra inlining.
- Computed reads: get_property_or_array_value keeps only Number-key Array
  and typed-array paths; the general body is a separate function.

Raw WAT in unit functions makes `local_slots` treat the whole function as
opaque, so the inline sites are AST instructions. `flat_body` joins lines:
no `;;` comments in its input (the text path fails to parse).

## Measured, not landed
- **First values array sized from the transition chain** (session 4): the
  shape's most recent transitions predict a constructor's later fields
  (5- and 7-field micros -7% and -13%, no 4 -> 6 regrowth), but shared
  prefixes continue into longer branches than most objects reach.
  Exact length (cap 24): typescript -1% instructions but +8k faults,
  earley-boyer +3.4% (more GC). Rounded to the policy sizes 4/6/12:
  typescript +3.5% and +11k faults, raytrace +1.7%. Needs a per-site or
  per-constructor record of final sizes (object creation: runtime-alloc).

- **call_ref to fs_compact_value from the site paths**: no change in
  saves, and the call protocol treats an unknown `call_ref` as entering
  code (`fs_call_scalar_explicit` +3.6G on typescript); any raw `call_ref`
  in runtime code needs `call_protocol::enters_code` to know it.
- **Runtime entry splits** (store add path, method entry, hit-only read and
  store entries tail-calling the full body): Cranelift still saved 4-5
  callee-saved registers in the small entries, so each split only added a
  tail call (raytrace/earley-boyer +2%, gbemu up to +10.5%).
- **Unit-local method entry** (own dictionary entry + direct-prototype
  holder record, else the runtime's fs_read_method_at): richards -1.4%,
  but deltablue +0.9%, raytrace +0.8%, nbody +1.2%, typescript +0.2%.
  Reverted: most method sites take the runtime's other paths, so the
  inlined test is mostly overhead.

## Evidence for a Wasmtime lane (not changed here)

- Inlining: the sum-size test (2,000 CLIF values) precedes the small-callee
  rule, so large callers inline nothing, and nothing is inlined across
  modules (a unit's runtime calls). Session 3 works around both in WAT.
- Every `ref.test`/`br_on_cast` is ~10 instructions (null and i31 tests, GC
  heap base and expected type id reloaded from vmctx, no fused branch).
- Small functions with a tail call still save rbx, r12-r15.

## Slow checks (02:30, release build of c12f86ee, exact instructions)

Against the main probe (includes trunk work since it was frozen): mandreel
-24.8%, richards -18.3%, earley-boyer -15.0%, pdfjs -11.8%, zlib -11.6%,
deltablue -10.1%, binarytrees -9.5%, gbemu -9.3%, navier-stokes -7.6%,
box2d -6.4%, typescript -6.0%, crypto -4.4%, spectral-norm -4.5%, raytrace
-1.5%, regexp -0.8%; splay +0.8%, nbody +1.0%; page +0.6% (the page moves
+-1.3% between my builds with no tiered change), start-up 26.1M +0.15%.
Preparation (tier0_prepare, Bowser and CLI): base.js 864.7M -> 862.6M,
typescript.js 1276.3M -> 1273.7M. Zoo scores were not run.

## Coordination notes

- runtime-arrays: typed-array element reads cost ~320 instructions each
  (above); fs_get_numeric_index / fs_typedarray_get_f64_fast top mandreel.
- Tier 0 leaks a `var` from an eval inside a strict class computed key
  (`--tiered` prints 42 for the K case that script mode gets right as 2).
  Pre-existing; not in this family.

## Session 4 notes (02:35-03:50)

- **Zoo tiering gate** (`bench/tier0/steady.py`) compares threshold 2
  with eager *in the same build*: speeding up eager units alone fails it.
  Unit-level wins must reach tier-up batches too (2b655fc3).
  `target/props/steady.py PROBE CPU names` reruns it for a few drivers
  with a runtime-loop-profile `tier0_steady` (6-60 s build).
- Per-operation costs (micro, exact): a non-growing constructor add ~177
  instructions (fs_set_property_add_at ~120 of them: prologue saves,
  prototype cast, watch epoch, card-marking stores); first add ~320
  (values array); each regrowth ~+200. `new` of an empty constructor
  ~530 (call protocol, runtime-calls). Monomorphic `o.m()` ~605 per
  loop iteration, `o.x` ~156. Top-level script loops cost ~2,400 per
  iteration (per-iteration `let` bindings, variablemap_get,
  get_variable_slow): absent from the matrix except plb-nbody.
- Micro tools under target/props (not committed): `micro.sh LABEL js N`
  (N vs 0 iterations, exact), `prof.py LABEL js` (perf-map profile).
  Use absolute cache paths: a relative FERROSCRIPT_CACHE_DIR recompiles
  the runtime on every run (43G instructions). Kernel sampling caps at
  3,000/s, so per-offset profiles need long runs.

## Next

1. Add path cost (raytrace 12.9%, earley-boyer 11.8%, typescript 8.3%
   self in fs_set_property_add_at): split the grow/allocation path out so
   the common add saves fewer registers; or an add fast path in the
   unit-local store entry if it fits Wasmtime's 250-value callee budget.
2. fs_read_method_at monomorphic hit (~85 instructions: 5 register saves,
   the target spilled, two Object casts): deltablue/richards ~14% self.
3. fs_property_split_at (box2d 10.6%, nbody 6.5%) and fs_unit_read_at
   out of line (earley-boyer 17.5%: Wasmtime stops inlining after a few
   sites per function).
4. get_property_or_array_value's typed-array branch (zlib, mandreel) is
   runtime-arrays' area.
