# Native TypeScript compilation reuse

Branch `agent/native-ts`; merged `test262/trunk` at `9d0c741c`. Source cache:
`a985d3d8`; this follow-up adds shared-runtime linking and fixes retirement.
The earlier classes, nullable values and recursive layouts (`575c1932`) remain
accepted. Native rejection still requires explicit `--mode js` for broader syntax.

## Behavior and cost

Native `run` now links the ordinary cached runtime by default. `--link whole`
retains whole linking; `compile` stays portable/whole unless `--link runtime`
is selected. `compile_native` preserves its API/output; `compile_native_linked`
and `run_native_program` expose linked compilation and cached execution.

The `unit-native-ts-v2` domain hashes source text, executable/compiler/runtime
identity, whole/runtime selection and engine compatibility (including fuel).
It cannot reuse checked-JS entries. Hits map immutable Wasmtime code without
checking, lowering, emitting or copying Wasm. Misses serialize one module.
Files share the existing private 512 MiB unit budget, atomic rename/security
checks and old-build retirement. Invalid or unavailable storage is a miss.
No process-wide Module/source retention or request bookkeeping is added.

Retirement uses the base executable token; unit-only suffixes would incorrectly
delete current shared runtime files. The CLI regression primes a JS runtime
and asserts every runtime file survives native publication. Native-only emission
also skips unused per-function WAT listings; comparison APIs still produce them.

`ferroscript precompile --target native` works for native units. A fresh private
cache contains only the native program entry after the distribution-backed run;
no private runtime compilation is needed. The generic compiler/runtime and the
lazy unit format/cache identity are unchanged.

## Validation

Encoder-checked native syntax: 22 full-suite passes plus the new focused linked
null-exception test (23 total); retained: 6 passes; focused cache CLI: 1 pass.
Coverage includes recursive class layouts, nullable strings, existing examples,
null exceptions after alias mutation, source edits, corrupt/unavailable caches,
mode separation, whole/runtime `.wasm` loading, fuel and runtime preservation.
Binarytrees output agrees at 6, 15 and 18; PLB checks fixtures plus independent
Node/Deno oracles. `agents.py check` and `git diff --check` pass.

No local checkpoint gate or Test262 run. Lane-check smoke selections:
`language/statements/class`, `language/expressions/class`; Test262 does not
invoke the strict native frontend.

## Measurements

Release settings, CPU 14 under both documented locks, three fresh-process samples.
Wall/RSS/faults and instructions are medians; instructions are separate perf runs
with output rechecked. Host load was high; instruction counts are the firmer
evidence. Cold below retains the shared runtime and clears script/native units;
warm primes the same source outside the measured fresh process. Full summary:
[native-ts-cache.json](benchmarks/native-ts-cache.json).

The previous binary already cached Wasmtime code by Wasm hash: its warm path
still repeated TypeScript checking/lowering. Source caching removes that work;
shared-runtime linking reduces the first compile of a new source.

| Stage | Input | Engine | Wall s | Peak MiB | Minor faults | G instructions |
| --- | ---: | --- | ---: | ---: | ---: | ---: |
| before-cold | 15 | ferro-native | 1.915 | 109.3 | 20,088 | 16.226 |
| before-cold | 18 | ferro-native | 2.162 | 153.9 | 36,441 | 24.355 |
| before-warm | 15 | ferro-native | 0.152 | 85.5 | 13,134 | — |
| before-warm | 18 | ferro-native | 0.633 | 142.8 | 29,950 | — |
| after-cold | 15 | ferro-native | 0.093 | 53.8 | 5,808 | 1.065 |
| after-cold | 15 | ferro-ts-hints | 0.623 | 69.8 | 9,222 | 10.522 |
| after-cold | 15 | ferro-js | 0.648 | 71.6 | 10,699 | 10.810 |
| after-cold | 15 | quickjs-ng | 0.821 | 31.3 | 7,562 | 13.727 |
| after-cold | 15 | deno | 0.159 | 89.5 | 11,577 | 1.349 |
| after-cold | 18 | ferro-native | 0.676 | 115.9 | 21,747 | 10.597 |
| after-cold | 18 | ferro-ts-hints | 6.415 | 250.6 | 56,007 | 110.749 |
| after-cold | 18 | ferro-js | 6.518 | 262.9 | 59,743 | 116.009 |
| after-cold | 18 | quickjs-ng | 14.235 | 259.3 | 65,954 | 145.178 |
| after-cold | 18 | deno | 0.938 | 256.1 | 54,575 | 11.264 |
| after-warm | 15 | ferro-native | 0.065 | 24.9 | 3,221 | 0.893 |
| after-warm | 15 | ferro-ts-hints | 0.611 | 49.3 | 7,390 | 10.344 |
| after-warm | 15 | ferro-js | 0.565 | 47.5 | 8,749 | 10.643 |
| after-warm | 18 | ferro-native | 0.670 | 86.0 | 19,169 | 10.424 |
| after-warm | 18 | ferro-ts-hints | 6.270 | 228.4 | 54,182 | 110.570 |
| after-warm | 18 | ferro-js | 6.139 | 237.9 | 57,791 | 115.843 |

Warm native beats QuickJS-NG and Deno in all four measured columns at both
inputs. Input-18 warm wall time does not improve over the old warm binary;
sample ranges overlap. Its RSS falls from 142.8 to 86.0 MiB.

Separate diagnostic native phases, milliseconds. These enable GC counters,
which add execution overhead; they are separate from the normal timed runs:

| Stage | Input | TS/Wasm preparation | Wasmtime program compile | Execute |
| --- | ---: | ---: | ---: | ---: |
| after-cold | 15 | 27.7 | 5.1 | 47.2 |
| after-cold | 18 | 33.8 | 5.0 | 743.4 |
| after-warm | 15 | 0.0 | 0.0 | 45.4 |
| after-warm | 18 | 0.0 | 0.0 | 735.1 |

All five runnable existing examples emit byte-identical whole Wasm and stdout.
Instructions with one common execution host (before → after):

- `hybrid.ts`: 15,620,938 → 15,618,751.
- `loop.ts`: 15,621,482 → 15,619,504.
- `records.ts`: 15,622,570 → 15,623,752.
- `retained.ts`: 15,700,410 → 15,696,972.
- `roundtrip.ts`: 15,620,477 → 15,620,792.

`navier-stokes.ts` retains its pre-existing allocation-length bounds rejection.

## Remaining costs and next step

A completely empty runtime cache now has a larger first-install cost. A runtime
distribution or `--link whole` avoids building the full shared runtime.
Input-6 diagnostic `empty-runtime`: 4.619 s, 248.9 MiB, 65,968 minor faults.
Input-6 diagnostic `empty-whole`: 1.779 s, 102.4 MiB, 18,325 minor faults.
Input-6 diagnostic `precompiled-runtime`: 0.050 s, 46.2 MiB, 3,959 minor faults.

Native cold sources still pay checking, proofs, baseline acquisition and unit
emission. Execution still allocates GC trees; peak RSS includes code, retained
heap capacity and garbage, and is not a live-data census. No tree/GC policy
change is included. Next: integrator gates, then consider selecting whole linking
when no native runtime is ready, using the first-install measurements above.
Profile execution/GC before changing allocation policy. Raw evidence stays under
`target/native-cache/`; nothing was pushed.
