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

Matrix total 281.25G -> 264.80G (-5.85%). Against main 9ac4339f: mandreel
-18.5%, zlib -21.7%, gbemu -7.2%, earley-boyer -10.8%, pdfjs -6.2% (these
include trunk changes since the frozen probe).

### get_variable (5.3% of matrix guest instructions)

Almost all of it was mandreel: one `eval(next)` in `Mandreel_flushTimeouts`
made `FunctionCatalog`'s dynamic flag propagate to the script root, so every
global read in the whole script (`heap32`, `uint`, ...) walked
`get_variable` instead of `fs_global_get` / per-name records. A direct eval
can only add `var` bindings to its own function's environments (class code is
strict, so class computed keys and initializers cannot leak). Now:

- `FunctionCatalog::global_resolution`: whole-script bailout only for `with`
  or an eval attributed to the script function itself.
- jawsm `oxc_body_with_fields`: in a script with nested evals
  (`eval_subtrees`), a function whose own parameters/body (classes there
  included) hold a direct eval drops the global proof for its subtree.
- lazy selection keeps eval functions and every descendant eager.
- tests/js/eval-scoped-global-names.js puts its evals in a Function body (the
  whole-module harness cannot lower direct eval); it fails if the check is
  disabled. Tier 0 is unchanged and still bails per script.

### Direct calls (call_protocol `direct_calls`)

- Units get their own `fs_local_direct_target` (from `localize_budget`), so
  Wasmtime can inline the guard instead of an imported call.
- A numeric consumer's call (`fs_call_scalar_split`) to a body without a
  numeric return now goes direct too: the ordinary scalar body, then the
  unit's result split. Before, `uint()` in `uint(a) >= uint(b)` always took
  the generic frontend.
- `operand_slices`: each operand is the shortest run ending with its value,
  with multi-value calls counted correctly (`stack_effect` caps call results
  at one), and the rewrite replaces exactly those instructions. The generic
  slicer attached a lazy pair's `local.set` to the next operand, which
  shifted every slice after a previous call left its two results on the
  stack: mandreel's second `uint(...)` of each comparison never went direct.
- Pair-local reads (`fs_lazy_box` + companion set, `fs_pair_local_box`) are
  duplicable operands.

## Measured, not landed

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

## Slow checks (21:20, release build)

Runtime `.cwasm` from the runtime-loop profile and from release are
byte-identical (all 9 files), so loop numbers hold for release. Against the
current main CLI (exact instructions): page 0.3439G -> 0.3393G (-1.3%),
richards -0.9%, deltablue -1.8%; start-up 26.1M vs 26.3M, flat across this
lane's builds (a build-feature difference). vs-quickjs (CPU 22, 3 reps,
shared host): page peak RSS 66.0 MB and 11.3k faults, as main. Zoo scores
were not run this session.

## Coordination notes

- runtime-arrays: typed-array element reads cost ~320 instructions each
  (above); fs_get_numeric_index / fs_typedarray_get_f64_fast top mandreel.
- Tier 0 leaks a `var` from an eval inside a strict class computed key
  (`--tiered` prints 42 for the K case that script mode gets right as 2).
  Pre-existing; not in this family.

## Next

1. (runtime-calls) remaining call costs: budget enter/leave and argument
   boxing (~50 per non-pooled Number argument).
2. Global readers' accessor test (~10 of ~30 instructions; readers are ~15%
   of mandreel by samples): needs every in-place data->accessor conversion
   (`create_get_property_str` and siblings, defineProperty flag rewrites) to
   bump `fs_global_read_epoch` for the global object. Audit first.
3. typescript/gbemu: fs_read_named_property_at is 22% of each; look at
   miss rates per path rather than the hit path.
