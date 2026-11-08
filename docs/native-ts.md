# Native TypeScript compilation reuse

Branch `agent/native-ts`; session merged `test262/trunk` (`78d65466`).
The strict subset additions (`fccac379`, `dc90084b`, `575c1932`), source cache
(`a985d3d8`) and cached-runtime linking (`231257ea`) remain on this branch.
Native rejection still requires explicit `--mode js` for broader syntax.

## Current deliverable

Default native runs reuse an existing whole source entry first. Otherwise they
reuse a linked source entry only when its runtime maps successfully, or choose
shared-runtime linking for a new source if compatible runtime code is ready.
An absent, incompatible or corrupt runtime selects whole linking. An explicit
`--link runtime` still prepares a missing runtime; `--link whole` still forces
whole linking. `compile` remains portable/whole by default.

`run_native_program` preserves explicit boolean linking; the CLI's default uses
`run_native_program_auto`. The runtime mapped during selection is moved into
execution, avoiding a second mapping and runtime-ID conversion. Source/config
hashing runs once, both source domains share the existing private 512 MiB bound,
and no process-wide source/Module cache or readiness state is added. Readiness
is checked each invocation; source/engine/executable identity still invalidates
code. A whole source entry remains preferred if a runtime becomes ready later.

The linked warm path reuses its runtime ID without decoding the manifest. A
new linked source reads the manifest and validates the runtime image for
readiness, then repeats that work when compiler metadata is acquired. This is
a remaining cold preparation cost; the image is mapped without copying Wasm.
No generic compiler, native IR, Wasm representation, unit format or runtime
allocation policy changes are included. Host execution accepts an optional
preloaded runtime; ordinary JS callers keep the existing load path.

## Validation

Three focused CLI tests pass in release settings: native source-cache replay,
automatic linking, and the ordinary JS native-code cache. They cover recursive
nullable classes, both explicit link modes, source edits, corrupt/unavailable
storage, fuel compatibility and strict-mode rejection. A fresh private cache
uses a prepared distribution without creating private runtime artifacts.
Binarytrees output matches the exact oracle at 6, 15 and 18. All five runnable
existing examples emit byte-identical whole Wasm and stdout; instruction counts
with a common execution host follow below. Navier–Stokes retains its existing
allocation-length bounds rejection. `agents.py check` and `git diff --check` pass.

No checkpoint gate or Test262 suite run. Lane-check smoke selections:
`language/statements/class`, `language/expressions/class`; Test262 does not
exercise the strict native frontend itself.

## Measurements

CPU 15 under both documented locks; three normal fresh-process samples and
three separate `perf stat -e instructions:u` samples per row; medians shown.
Release settings use `agent-cargo.sh` plus worktree-local profile overrides
(the wrapper fixes its profile and rejects `--release`). The measured binary
is this worktree’s `target/release/ferroscript`; source/binary identities and
all rows are recorded in [native-ts-auto.json](benchmarks/native-ts-auto.json).
Before is the previous accepted cache/linking binary (`231257ea` snapshot).
The shared main probe (`8b7618cf`) rejects this program: unknown type alias.

Empty removes the entire private cache; cold retains a ready shared runtime
and clears source units; warm primes the source without a prepared runtime;
runtime-warm primes both. Comparators are fresh processes; Ferro source
entries are primed. RSS is process peak, including code, retained capacity
and garbage. Host timing noise remains; instruction counts are firmer evidence.
Deno input 18 was repeated eight times because RSS was bimodal: 254.0–548.7 MiB; its median is shown.

Empty-cache wall time falls 60% at 15 and 57% at 18; peak RSS falls 58% and
46%, and minor faults fall 68% and 55%.

| Binary / stage | Input | Wall s | Peak MiB | Minor faults | G instructions |
| --- | ---: | ---: | ---: | ---: | ---: |
| before/empty | 15 | 4.189 | 264.5 | 65,342 | 42.060 |
| before/empty | 18 | 4.965 | 289.0 | 81,136 | 51.602 |
| before/cold | 15 | 0.088 | 52.9 | 5,803 | 1.056 |
| before/cold | 18 | 0.642 | 115.3 | 21,748 | 10.588 |
| before/warm | 15 | 0.057 | 23.3 | 3,236 | 0.884 |
| before/warm | 18 | 0.581 | 85.5 | 19,170 | 10.415 |
| after/empty | 15 | 1.676 | 111.8 | 20,979 | 16.361 |
| after/empty | 18 | 2.116 | 156.8 | 36,407 | 25.695 |
| after/cold | 15 | 0.084 | 61.3 | 6,006 | 1.062 |
| after/cold | 18 | 0.642 | 118.4 | 22,087 | 10.594 |
| after/warm | 15 | 0.055 | 20.1 | 2,389 | 0.918 |
| after/warm | 18 | 0.580 | 88.6 | 19,737 | 10.249 |
| after/runtime-warm | 15 | 0.059 | 27.8 | 3,195 | 0.884 |
| after/runtime-warm | 18 | 0.602 | 89.3 | 19,134 | 10.415 |
| ferro-ts-hints | 15 | 0.524 | 48.6 | 7,404 | 10.335 |
| ferro-ts-hints | 18 | 5.981 | 229.6 | 54,183 | 110.561 |
| ferro-js | 15 | 0.523 | 51.4 | 8,726 | 10.634 |
| ferro-js | 18 | 5.884 | 242.7 | 57,745 | 115.834 |
| quickjs-ng | 15 | 0.823 | 31.3 | 7,571 | 13.717 |
| quickjs-ng | 18 | 12.230 | 259.2 | 65,979 | 145.159 |
| deno | 15 | 0.131 | 88.1 | 11,522 | 1.347 |
| deno | 18 | 0.877 | 396.1 | 90,389.0 | 11.245 |

Diagnostic phases below enable counters, adding execution overhead; they are
separate from normal wall/RSS samples and do not reset those measurements.
Zero preparation/compile means a source hit; runtime mapping is separate.

| Stage | Input | TS/Wasm prepare ms | Program compile ms | Execute ms |
| --- | ---: | ---: | ---: | ---: |
| empty | 15 | 97.0 | 1437.5 | 46.8 |
| empty | 18 | 92.3 | 1462.6 | 565.4 |
| cold | 15 | 31.5 | 4.2 | 50.4 |
| cold | 18 | 38.3 | 4.4 | 767.2 |
| warm | 15 | 0.0 | 0.0 | 47.4 |
| warm | 18 | 0.0 | 0.0 | 567.6 |
| runtime-warm | 15 | 0.0 | 0.0 | 49.3 |
| runtime-warm | 18 | 0.0 | 0.0 | 572.7 |

Byte-identical examples, execution-host instructions before → after:

- `hybrid.ts`: 15,623,724 → 15,623,745.
- `loop.ts`: 15,625,247 → 15,626,679.
- `records.ts`: 15,626,660 → 15,624,738.
- `retained.ts`: 15,702,867 → 15,702,209.
- `roundtrip.ts`: 15,622,340 → 15,623,368.

Warm linked instruction counts are effectively unchanged. Automatic cold
readiness adds about 6.3M instructions (0.6% at input 15); the duplicate
manifest/image validation remains a small cold cost. Whole/linked GC layouts differ:
whole warm uses 3.9% more instructions at 15 and 1.6% fewer at 18 than linked.
No execution improvement is attributed to the selector itself. Historical
source-cache/linking measurements remain in `benchmarks/native-ts-cache.json`.
Raw commands, samples and logs remain under `target/native-auto/`. Nothing
was pushed.

## Risks and next step

Without a prepared runtime, a new source still pays whole-module Wasmtime
compilation. The change avoids paying the larger shared-runtime installation
cost for that source. Distributing `ferroscript precompile` output is still the
fastest first native run. A whole source hit avoids recompilation even when a
runtime becomes ready later, and may have a different memory floor from a linked
unit. Heap/GC execution costs are unchanged. The integrator should run its
checkpoint and merge gates; profile allocation before changing tree/GC policy.
