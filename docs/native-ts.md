# Native TypeScript cold compilation

Branch `agent/native-ts`; code `4c86895c`, after trunk merge `e1c7e0f9`. The main
probe `ferroscript-main-8b7618cf` rejects the acceptance source with `unknown type
alias`; measurements compare this lane’s merged baseline with its release CLI.

## Change and cost

An empty native cache compiled 1,938 runtime helpers for five program functions.
Closed native programs now start without the JavaScript prelude or unrelated
built-in installation. Primitive helpers and intrinsic Error/TypeError/RangeError
objects remain; catchable null errors retain their constructors and prototypes.
Escaping records use the complete runtime; linked units keep their existing path.

Reachability retains exports, global function initializers, direct calls,
`ref.func` values and every active table element, preserving indices and aliases.
For the closed path, finishing takes module ownership and removes dead functions
before walking compiler passes. The final pass also removes newly dead helpers.
String `+` uses the IR’s number/string proof and small formatting adapters; both
operands run before conversion. Native classes, recursive layouts, scalar and
bounds proofs, rejection behavior and Wasmtime settings stay unchanged.

The graph borrows names, queues each definition once and allocates nothing per
call edge. Its map/queue end with the compile. Moving the AST releases dead bodies
before encoding; no process cache or retention root is added. Existing versioned
source/runtime caches retain their 512 MiB bound. Fixed globals, types and static
data still survive reachability; numeric formatting still boxes a number.

## Validation

24 native syntax tests, three CLI source/runtime/cache tests and one reachability
unit test pass. Binarytrees output matches at 6, 15 and 18. The new concat case
covers operand effects, both operand orders, Unicode, NaN, infinity and negative
zero. Native binary/text encoder comparison passes; a JS smoke emits identical
Wasm. All five runnable examples match stdout and use fewer instructions; the
Navier–Stokes allocation-length rejection is unchanged. Agent check and diff
check pass. No checkpoint gates, full corpus or Test262 runs were started.

Test262 has no strict-native frontend coverage. Optional merge-queue smoke paths:
`language/statements/class` and `language/expressions/class`.

## Measurements

CPU 15 under both documented flocks; three fresh-process samples and separate
`instructions:u` counts. Release-equivalent ThinLTO/opt-level-3 builds use
`agent-cargo.sh` profile overrides because its fixed profile rejects `--release`.
The candidate is this worktree’s `target/release/ferroscript`; its embedded source
identity matches the committed compiler bytes. Compact identities/numbers are in
[native-ts-cold.json](benchmarks/native-ts-cold.json); raw data stays in
`target/native-cold/`. Small RSS differences are not treated as wins.

Cold removes the private cache and disables a precompiled distribution. Cached
primes the source (whole module). Wall values below are medians; MiB is peak RSS.
Input 15 was repeated in alternating before/after order after a noisy first batch.

| Input | Stage | Wall s, before → after | Peak MiB, before → after | Faults, before → after | G instructions, before → after |
| ---: | --- | ---: | ---: | ---: | ---: |
| 15 | cold | 1.495 → 0.318 | 112.9 → 65.6 | 19,497 → 8,128 | 16.352 → 3.623 |
| 15 | cached | 0.057 → 0.057 | 19.7 → 18.5 | 2,400 → 2,296 | 0.918 → 0.922 |
| 18 | cold | 2.205 → 0.843 | 156.1 → 104.4 | 36,593 → 19,374 | 25.686 → 12.393 |
| 18 | cached | 0.566 → 0.521 | 87.3 → 63.2 | 19,777 → 13,896 | 10.249 → 9.689 |

Cold preparation/compilation instructions, after subtracting the cached process,
fall about 82.5%. Cached input-15 instructions rise 0.34%; input 18 falls 5.5%.
Cached execution time is flat at 15 and lower at 18; no universal speedup is claimed.

Separate instrumented cold medians (ms; these do not add to uninstrumented wall).
Check/IR includes scalar replacement; the finish remainder includes startup/drop:

| Input | Check + IR | Wasm preparation / finish | Wasmtime | Execution only |
| ---: | ---: | ---: | ---: | ---: |
| 15 | 11.7 | 39.1 | 276.5 | 47.4 |
| 18 | 10.9 | 33.2 | 248.2 | 520.4 |

Cached execution-only medians are 49 ms at 15 and 510 ms at 18.

The same split for examples and a pure spectral-norm numeric probe: triangular
`A(i,j) = 1 / ((i+j)*(i+j+1)/2+i+1)`, summed over a 100×100 grid:

| Source | Frontend ms | Wasm / finish ms | Wasmtime ms |
| --- | ---: | ---: | ---: |
| hybrid.ts | 12.7 | 41.0 | 255.7 |
| loop.ts | 12.1 | 34.8 | 255.1 |
| records.ts | 13.5 | 91.6 | 1453.5 |
| retained.ts | 11.6 | 34.2 | 263.4 |
| roundtrip.ts | 16.0 | 35.9 | 256.0 |
| spectral-numeric.ts | 10.8 | 34.2 | 325.4 |

Wasm falls from 512,151 to 134,517 bytes. Runtime/helper bodies fall from 397,293
to 76,516 bytes (1,938 → 402 functions); the five program bodies are 523 bytes
(544 before). Remaining body bytes are still 99.3% helpers. Instruction sampling
attributes about 22% to register allocation, 6% to safepoints and 7% to lowering;
these are symbol self samples, with incomplete stacks, not inclusive pass timings.
One Wasmtime compilation thread was active (`RAYON_NUM_THREADS=1`, one CPU).

Single-pass allocation, no optimization and their combination were evaluated on
the prior candidate. Cached instructions rose 6–45%; the experiments were removed.
Function parallelism is already enabled; multi-core chunking and lazy helper
compilation were not changed in this single-core session.

PLB output-checked reference comparison (shared runtime ready; source units cold).
Instructions are separate single samples of the same sources/cache policy.

| Engine | Input | Wall s | Peak MiB | Faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| ferro-native | 15 | 0.080 | 60.5 | 5,936 | 1.059 |
| ferro-ts-hints | 15 | 0.512 | 76.4 | 9,171 | 10.513 |
| ferro-js | 15 | 0.519 | 78.5 | 10,638 | 10.800 |
| quickjs-ng | 15 | 0.719 | 31.2 | 7,562 | 13.719 |
| deno | 15 | 0.125 | 90.0 | 11,536 | 1.316 |
| ferro-native | 18 | 0.568 | 121.2 | 21,940 | 10.591 |
| ferro-ts-hints | 18 | 5.347 | 254.5 | 55,892 | 110.739 |
| ferro-js | 18 | 5.486 | 267.1 | 59,674 | 116.000 |
| quickjs-ng | 18 | 9.579 | 259.3 | 65,933 | 145.169 |
| deno | 18 | 0.842 | 536.1 | 125,692 | 11.145 |

Deno input-18 RSS varies substantially across its three samples; the table shows
the median, not a stable memory floor.

## Remaining target

The repeated empty-cache input-15 total is 318 ms: the 300 ms target is missed by
18 ms. Wasmtime’s remaining helpers dominate. A ready shared runtime already
puts source-cold input 15 below 100 ms; shipping matching `precompile` output
therefore meets that first-run goal. An empty distribution needs a smaller native
helper boundary or a precompiled native-only runtime. Fixed globals/data and
whole-module inlining/ABI compatibility need profiling before that partition.
The integrator should run lane-check and the merge gates. Nothing was pushed.
