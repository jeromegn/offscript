# GC allocation and write-barrier fast paths

Lane E2. Codegen changes in the vendored Wasmtime translator
(`vendor/wasmtime-internal-cranelift/src/func_environ/gc.rs`, `gc/copying.rs`)
and one in `vendor/wasmtime-environ/src/gc/copying.rs`. Stock Wasm-GC: the
`.wasm` that Ferroscript emits is unchanged and still runs on upstream
Wasmtime; only the machine code Wasmtime generates for it differs. The
copying, mark-compact and generational collectors share these paths
(`CopyingCompiler`); the DRC and null collectors are untouched.

## What changed

1. **Constant object sizes.** Every `struct.new` (and an array of constant
   length, including `array.new_fixed`) has its aligned size computed at
   compile time and its header's object size stored as a 32-bit immediate
   (`movl $0x30, 8(obj)`), instead of an `i64` constant that x64 first
   materializes in a register. The bump pointer is stored as the low half of
   the 64-bit end that the capacity check compared (`istore32`), instead of
   an `ireduce` that the optimizer turned into a second 32-bit addition.
   One or two instructions per allocation.

2. **Fresh arrays are initialized without checks.** `alloc_uninit_array_raw`
   (a `GcCompiler` hook with a default that returns no address, so the DRC
   and null compilers are unaffected) hands back the native address the
   inline allocation computed. A fresh array is non-null, exactly `len`
   long and inside the GC heap (the fast path checked the bump region's
   end; the libcall returns a valid object), so:
   - `array.new_fixed` stores each element at a constant offset from that
     address, without the per-element null check, length load and bounds
     check of `array_elem_addr` (funcref elements keep the checked path:
     their interning is a libcall);
   - `array.new` and `array.new_default` fill through `fill_fresh_array`,
     which is `emit_raw_array_or_table_fill`'s fill (`memset`, the inline
     zero words for at most 128 bytes, or a loop of initializing stores)
     without `translate_entity_fill`'s null check, length load and bounds
     check, and without the defensive heap-range check, which cannot fail
     for an object just allocated. Funcref arrays keep the general fill.
   `FERROSCRIPT_FRESH_ARRAY_INIT=0` restores the checked paths.

3. **Dynamic array sizes checked on the slow path only.** A dynamic-length
   array's size is `len * elem_size + base_size` in 64 bits, which cannot
   overflow. The fast path's bump-region check (`bump + aligned <= end`,
   64-bit) fails for any size that does not fit in 32 bits, and the slow
   path traps with `TRAP_ALLOCATION_TOO_LARGE` when the size is above
   `u32::MAX` before calling `gc_alloc_raw`. That replaces the two overflow
   traps (`imul` high bits, `uadd_overflow_trap`) on every allocation. The
   traps are the same: sizes above `u32::MAX` trap `AllocationTooLarge`,
   sizes that fit but round past it fail in the libcall as before.
   `FERROSCRIPT_WIDE_ARRAY_SIZE=0` restores `emit_array_size`.

4. **Fewer card marks (generational collector).**
   - A store of a value that is never a heap reference gets no card mark:
     bottom types, `i31ref` fields, a constant that is null or has a
     `VMGcRef::NOT_IN_HEAP_BITS` bit, and an `or` with such a constant
     (`ref.i31`, small-integer immediates). A minor collection only follows
     heap references from marked cards.
   - `elide_fresh_card_marks` (a post-pass in `hoist_loop_array_lengths`,
     before `FunctionBuilder::finalize`) removes the card mark of a
     `struct.set`/`array.set` into an object the function allocated inline
     when no path from the allocation to the store, without re-entering the
     allocation, contains a call. Collectors observe the heap only at
     safepoints (calls: allocation slow paths, libcalls, Wasm calls, epoch
     and fuel checks), so such a store is, to every collector, part of the
     object's initialization, which compiled code already does without
     barriers: a young object is traced when a minor collection promotes it,
     one allocated directly in the old space has all its cards marked by the
     host until the next collection, and incremental marking traces objects
     allocated since its last slice at its next one. The search is bounded
     (64 blocks backwards from the store); a loop around the store counts
     its whole block. `FERROSCRIPT_FRESH_CARD_MARKS=1` keeps every mark.

5. **`InlineTraceInfo::decode`/`encode` are `#[inline]`.** The collectors
   (another crate) called `decode` once per traced object.

The runtime's compiled code (`runtime-v24-script` cwasm) shrinks from 11.30 to
11.15 MB of `.text` (−1.3%); 6,292 card-mark stores become 5,629.

## Not done: inline `is_subtype`

The brief proposed an inline supertype display for `ref.test`/`ref.cast`
against non-final types (`$Object` tested on `$Array`, `$Function`, ...).
Ferroscript's output has no non-final types: the runtime module declares
974 types and no `sub`, `$Array` is not a subtype of `$Object` (they are
unrelated final structs), and every concrete test is already the inline
comparison `is_subtype` emits for a final target. The compiled runtime,
tier-0 modules and the largest compiled units contain **zero** calls to
`wasmtime_builtin_is_subtype` (and 11,312 to `gc_alloc_raw`). An inline
display would only help author Wasm-GC modules with non-final hierarchies
(Kotlin, Dart, Java); it needs an engine-wide, never-reallocated table per
`VMSharedTypeIndex` (registered types only, written under the registry's
lock) and its address in `VMCopyingHeapData` (`vmtypes.rs`, outside this
lane), for a check of one bounds compare, one load and one compare when the
target's depth (known at compile time from the module's types) is below the
display's width. Left as a follow-up for when such modules matter.

## Measurements

Test262-profile CLIs (`scripts/agent-cargo.sh build`: opt-level 2, no LTO),
base `7372aec58` against this branch, `perf stat -e instructions:u`, median
of 3 warm runs of `ferroscript run X.js` (linked runtime, private native-code
cache per binary and collector), the N-iteration run minus the same program
with N = 0 (so compilation and setup cancel out), default generational
collector, CLI default heap. Workloads: `bench/gc/*.js`, two stress programs
(`barrier`: old objects given young references under minor collections;
`dispatch`: `typeof`/`Array.isArray`/`instanceof` dispatch over ten kinds of
value), the perf gate's Zoo drivers, and `bench/workloads` apps. Collection
counts are identical before and after for every workload.

| Workload | Before M instr | After M instr | Change | Full + minor collections |
| --- | ---: | ---: | ---: | ---: |
| gc-closures | 841.2 | 828.1 | -1.55% | 0 + 24 |
| gc-iterators | 1,354.7 | 1,329.3 | -1.88% | 0 + 22 |
| gc-json | 731.5 | 728.7 | -0.39% | 0 + 10 |
| gc-map_set | 1,633.6 | 1,608.7 | -1.53% | 1 + 14 |
| gc-numbers | 1,132.6 | 1,118.6 | -1.24% | 0 + 34 |
| gc-object_arrays | 3,146.4 | 3,098.5 | -1.52% | 19 + 30 |
| gc-objects | 917.2 | 887.0 | -3.30% | 0 + 38 |
| gc-strings | 864.4 | 836.3 | -3.25% | 0 + 19 |
| gc-tree | 4,039.5 | 3,938.3 | -2.50% | 4 + 68 |
| barrier | 2,631.1 | 2,570.4 | -2.31% | 2 + 67 |
| dispatch | 4,955.5 | 4,679.0 | -5.58% | 0 + 0 |
| zoo-raytrace | 813.4 | 806.8 | -0.81% | 0 + 8 |
| zoo-richards | 639.2 | 639.2 | +0.01% | 0 + 0 |
| zoo-navier-stokes | 1,317.3 | 1,309.6 | -0.59% | 0 + 13 |
| zoo-deltablue | 841.6 | 838.3 | -0.39% | 0 + 1 |
| zoo-splay | 546.3 | 524.3 | -4.04% | 3 + 3 |
| zoo-crypto | 625.9 | 623.6 | -0.37% | 0 + 0 |
| app-json | 2,407.5 | 2,363.0 | -1.85% | 4 + 12 |
| app-objects | 813.6 | 799.4 | -1.75% | 0 + 6 |
| app-classes | 531.8 | 527.6 | -0.79% | 0 + 4 |
| app-vdom | 1,306.1 | 1,283.3 | -1.74% | 1 + 11 |
| app-functional | 778.6 | 764.6 | -1.79% | 0 + 11 |
| app-mapset | 1,063.5 | 1,062.9 | -0.05% | 0 + 6 |
| app-templating | 1,186.3 | 1,174.0 | -1.04% | 0 + 17 |
| tooling-acorn | 3,861.1 | 3,834.0 | -0.70% | 3 + 4 |
| tooling-babel-parser | 4,558.6 | 4,533.6 | -0.55% | 3 + 11 |
| geometric mean | | | -1.60% | |

Other collectors (11 of the workloads, same method): copying −2.47%
geometric mean (gc-objects −3.2%, gc-strings −3.2%, dispatch −6.1%, splay
−4.1%, app-json −2.5%, acorn −0.6%), mark-compact −2.52% (gc-objects −3.3%,
dispatch −6.1%, splay −4.1%, app-json −2.6%, acorn −0.6%).

By change (generational, geometric mean over the 26): 1 and 2 with the
defensive check kept −1.10%, then the rest of 2 and the card marks
−0.19%, then the 64-bit array size −0.24%, then `decode` −0.17% on the 9 collection-heavy workloads
(gc-tree −0.58%, gc-object_arrays −0.46%). The fresh-object card elision
alone is −0.27% on crypto and within 0.01% elsewhere; it is kept because it
removes the barrier from the constructor pattern of other Wasm-GC
toolchains (`struct.new_default` followed by `struct.set` of each field).
`decode` is likely inlined already in release builds (thin LTO); the
measured gain is the test262 profile's.

gc-json and app-mapset went up after step 2 (+0.86%, +0.43%): the smaller
functions moved under Wasmtime's inlining limit
(`inlining_sum_size_threshold`, 2,000), so `fs_json_grow`, the cold growth
path, was inlined into the hot `fs_json_push`, whose frame then saves one
more callee-saved register and spills on its fast path. Later steps recover
both (−0.39% and −0.05% in the end). That is the inliner's
size cliff (in `compile.rs`, outside this lane), not this code; a hint
that keeps cold callees out of line would fix it.

## Checks

- `tests/gc_fast_paths.rs` (all three collectors, 1 MiB heap): fresh
  `array.new`/`array.new_default`/`array.new_fixed` of i8, i16, i32, i64,
  f32, f64, references and funcrefs, 21 lengths from 0 to 70,000 around the
  word and 128-byte boundaries, parameter and constant fill values (zero,
  repeated byte, other), on heap memory dirtied by dead arrays; neighbours
  unchanged; `AllocationTooLarge` traps for sizes of exactly 2^32 and above,
  errors for the largest that fit. Old and fresh objects given young values
  across minor collections: a store after a call, a store before a call in
  the same loop (only the first iteration follows the allocation without a
  call), fresh arrays in the nursery and in the old space, a fresh struct,
  and null/`i31` stores. With `no_safepoint_between` forced to `true`
  (a mutant build) the store-before-call case fails on the generational
  collector; it passes as built.
- `tests/js/gc-fresh-objects.js`: the same at the JavaScript level (arrays
  of every length to 140, strings, closures, old objects given young
  values, a large fresh array), passing with each collector.
- `scripts/agent-cargo.sh test --lib`: 805 passed, 0 failed (60 ignored).
  `FERROSCRIPT_JS_VARIANTS=default,unoptimized` `js_regressions`: 2,026
  passed, 0 failed. `scripts/agents.py check --path .` passes (it warns
  that `tests/gc_fast_paths.rs` adds a test binary: these are Wasm-level
  checks of the vendored Wasmtime on all three collectors, which a
  `tests/js` script cannot select).
- A cold compile of the runtime (`run` of `print(1)` with an empty cache)
  takes 101.1 G instructions against 104.6 G (−3.3%): less IR to optimize,
  and the post-pass does not show.
