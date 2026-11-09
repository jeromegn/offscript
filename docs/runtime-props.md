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
| 41616df6 | global reads in loops of large unit functions: hit inline (hit epoch, no null test) | mandreel -3.44%, binarytrees -0.46%, earley-boyer -0.30%, richards -0.22%; mandreel unit wasm +3.9% |
| 842d7738 | get_property_or_array_value: Number-key Array/typed-array entry, general body called | mandreel -0.72%, gbemu -0.46%, zlib -0.41%, deltablue -0.30% |
| f01c0ea1 | unit named reads in loops of large functions: own hit inline (`inline_split_at`) | box2d -2.05%, typescript -0.41%, raytrace -0.38%, gbemu +0.46% |
| e49558c9 | unit named stores in loops of large functions: own store inline; dictionary store sites marked (cell offset 24 = -1) | box2d -0.93%, typescript -0.19%, gbemu flat |
| ab16cc9f | unit-local read entry `$fs_unit_read_at` (own hit, dictionary hint) inlined into small functions; not for tiered programs | richards -9.5%, deltablue -4.8%, binarytrees -3.9%, earley-boyer -2.3%, typescript -1.7%, gbemu -1.0%, crypto -0.5%, box2d -0.4%; nbody +0.9%, splay +0.5% |
| c12f86ee | unit-local store entry `$fs_unit_store_at`; adds go to the runtime's add path (`fs_set_property_add_at`), other misses to set_property_value_miss | typescript -1.06%, richards -2.2%, deltablue -0.6%, box2d -0.3%; earley-boyer +0.8%, splay +0.6%, raytrace +0.5%, nbody +0.5% |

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

- **Unit-local method entry** (own dictionary entry + direct-prototype
  holder record, else the runtime's fs_read_method_at): richards -1.4%,
  but deltablue +0.9%, raytrace +0.8%, nbody +1.2%, typescript +0.2%.
  Reverted: most method sites take the runtime's other paths, so the
  inlined test is mostly overhead.

## Per-operation costs (exact, session 1)

Guarded direct call to an empty global function ~90 instructions (+51
boxing a non-pooled Number argument); mandreel's `uint(i)` ~334; typed
array read `heap32[i & 1023]` ~320 (runtime-arrays' helpers).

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

## Next

1. The store entry still costs earley-boyer/splay/raytrace about +0.6%
   (constructor adds pay the local receiver test, then the runtime's add
   function): an add path in the local entry, if it fits 250 bytes.
2. Typescript's remaining named-read cost is polymorphic sites
   (fs_read_other_shape_at, the miss): a second shape in the cell.
3. Wasmtime's inlining size is CLIF values (callee <= 250, caller + callee
   <= 2,000, the caller growing with each inline), so a small function
   with many reads stops inlining the local entry after a few sites:
   typescript still runs 0.87G of `fs_unit_read_at` out of line. Unit
   machine code grew up to +17% for some units (tiered programs are not
   affected).
4. get_property_or_array_value's typed-array branch (zlib, mandreel) is
   runtime-arrays' area.
