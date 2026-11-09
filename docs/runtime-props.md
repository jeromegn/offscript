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

**Sampling caveat (measured).** Per-helper attribution is only trustworthy
for helpers with thousands of samples. With instruction-event skid, samples
pile up on stall points: in a 3M-iteration loop one prologue instruction of
`fs_call_scalar_split` took 40 of 74 samples (1G "instructions") while the
whole loop executes ~0.3G there. For small workloads (gbemu, raytrace,
richards) helper deltas of a few hundred M are noise; judge changes by exact
process counts. Fixed-period sampling (`-c`) is throttled at the host's
8,000 samples/s limit.

For per-operation costs, use loop variants measured exactly
(`perf stat -e instructions:u`, 3M iterations, minus an empty-loop baseline).
`FERROSCRIPT_UNITS_DUMP=DIR` writes each compiled unit's WAT;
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

Earlier session: matrix total 281.25G -> 264.80G (-5.85%). Against main 9ac4339f: mandreel
-18.5%, zlib -21.7%, gbemu -7.2%, earley-boyer -10.8%, pdfjs -6.2% (these
include trunk changes since the frozen probe).

### get_variable (5.3% of matrix guest instructions, session 1)

Mandreel's one `eval(next)` made every global read in the script walk
`get_variable`. Now only `with` or an eval in the script function itself
bails the whole script; a function whose own body holds a direct eval drops
the global proof for its subtree (`FunctionCatalog::global_resolution`,
jawsm `oxc_body_with_fields`). tests/js/eval-scoped-global-names.js.

### Direct calls (6498f4e9, now runtime-calls' area)

Unit-local `fs_local_direct_target` guard; numeric consumers of plain
bodies go direct; `operand_slices` slices operands exactly (a lazy pair's
`local.set` used to shift every later slice); pair-local reads are
duplicable operands (kept through the trunk merge 7ba54430).

### Global readers (src/global_records.rs), session 2

- Wasmtime inlines a small local callee even through `return_call`, so a
  hit/miss split by tail call was folded back (no change). The miss goes
  through an immutable funcref global and `call_ref` instead (one global
  and one function per name; mandreel's unit +0.6%).
- `take_record` keeps the runtime cache's record only for a data property.
  Records never turn into accessors in place without an epoch change:
  redefinitions replace the record (`fs_global_read_replace` bumps it), and
  the four in-place conversions in `create_get_property` and siblings
  (apparently unused, but exported) now bump `fs_global_read_epoch`.
  tests/js/global-reader-data-records.js covers accessor <-> data changes.
- Reader hit now: stack check (6), frame (5), epoch (4), record (5).
  mandreel's readers: 8.73G -> 5.95G sampled self.

### Named reads (src/lookups.rs `site_paths`)

The runtime's entries are generated WAT (`site_paths`), not the DSL stubs
in wasm.rs. Cranelift saves callee-saved registers in the prologue for the
whole function (no shrink-wrapping), so cold paths with many live values
make every hit pay ~10 instructions. Splitting helps only when the entry's
own live set is small, and the tail callee must exceed Wasmtime's
250-byte callee ceiling or it is inlined back.

## Measured, not landed

- **call_ref to fs_compact_value from the site paths** (to stop its getter
  call being inlined): no change in saves, and the call protocol's graph
  treats an unknown `call_ref` as observing the protocol, which unmarked
  most callees (`fs_call_scalar_explicit` +3.6G on typescript). Any raw
  `call_ref` in runtime code needs `call_protocol::enters_code` to know it.
- **set_property_value_at add path split out** (tail call to a helper):
  entry still saved 4; raytrace +2.1%, earley-boyer +2.2%.
- **fs_read_method_at split** (entry: dictionary + direct holder): entry
  still saved 4; deltablue +1.9%, raytrace +1.3%.

- **Hit-only entries for fs_read_named_property_at / set_property_value_at**
  (tail-call the full body on a miss). Minimal entry: richards -4.4%, box2d
  -1.2%, but gbemu +10.5% (its big objects are dictionaries), typescript
  +4.9%. With dictionary and slot-hint paths in the entry: gbemu +3.1%,
  raytrace +4.4%. Reverted. Cause: Cranelift still saves 4-5 callee-saved
  registers even in the 12-instruction store entry, so the split only adds
  a tail call.

## Per-operation costs (exact, evalown build)

| Operation (in a loop) | Instructions |
| --- | ---: |
| guarded direct call to an empty global function `id()` | ~90 |
| same, passing a non-pooled number `id(i)` | ~141 (+51 for fs_box_number) |
| `uint(i)` (mandreel's helper) | ~334 |
| typed array read `heap32[i & 1023]` | ~320 (runtime-arrays: fs_get_numeric_index + fs_typedarray_get_f64_fast) |

The direct call's ~90: inline per-name global reader (~20, epoch through an
imported global, accessor test), the imported `fs_direct_target` guard (~40
with the call), budget enter/leave (~10), loop and assignment.

## Evidence for a Wasmtime lane (not changed here)

- `compile.rs` inlining heuristic checks caller+callee size >
  `inlining_sum_size_threshold` (2000) before the small-callee rule, so large
  functions inline nothing. Mandreel's per-name global readers
  (`fs_global_read_N`, ~30 instructions) cost 6.4G self (12% of mandreel)
  because Bullet's sort functions exceed the threshold.
- Every `ref.test`/`br_on_cast` is ~10 instructions: null test, i31 test,
  GC heap base reloaded from vmctx, type id load, expected id loaded from the
  vmctx type table, `sete/movzx/test/jne` instead of a fused branch.
- Small functions with a tail call still save rbx, r12-r15.

## Slow checks (23:40, release build of 246616eb, exact instructions)

Against main 3759cba8 (3 reps for page/start-up): page 0.3386G -> 0.3380G,
faults 7.3k -> 7.0k; start-up 26.1M flat, faults 1.06k -> 1.01k; typescript
-2.8%. Full matrix -12.1% (mandreel -21.6%, earley-boyer -13.4%, zlib
-11.3%, pdfjs -10.8%, gbemu -8.5%; includes trunk work since 9ac4339f).
Zoo scores were not run this session.

## Coordination notes

- runtime-arrays: typed-array element reads cost ~320 instructions each
  (above); fs_get_numeric_index / fs_typedarray_get_f64_fast top mandreel.
- Tier 0 leaks a `var` from an eval inside a strict class computed key
  (`--tiered` prints 42 for the K case that script mode gets right as 2).
  Pre-existing; not in this family.

## Next

1. get_property_or_array_value (6.3G, zlib 4.0G): the hot path is its
   typed-array branch (fs_typedarray_get_f64_fast + boxing), i.e.
   runtime-arrays' area; recorded for them.
2. fs_global_read_N still 5.95G on mandreel: the remaining cost is the
   non-inlined call frame. Inlining the hit at loop sites in WAT would trade
   unit size (perf gate: output +2%) for ~10 instructions per read.
3. set_property_value_at (2.1G) and fs_read_method_at (1.2G): saves come from
   register pressure, not calls; try fewer live locals (reuse locals across
   paths) rather than splits.
