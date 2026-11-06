# Lazy tier-0 emission and fixed preparation cost

## Current deliverable

Base: `c644e527`. This change removes redundant compiler-thread runtime setup,
then avoids copying runtime bodies and running native passes for guarded data-only
classic scripts. It does not touch Boa, validation, catalog ownership, or widen
first-call emission. The previous checkpoint still defers 13,349 of base.js's
15,451 functions (86.4%); its receipt remains `docs/benchmarks/lazy-emit.json`.

## Matched preparation measurements

Instructions in millions, medians of three independent source-cold processes:

| Script | Source bytes | Before | After | Reduction |
| --- | ---: | ---: | ---: | ---: |
| Synthetic inline | 100 | 53.577 | 8.867 | 83.5% |
| dom-shim.js | 9,395 | 101.736 | 55.956 | 45.0% |
| base.js | 2,658,706 | 7,820.468 | 7,732.084 | 1.1% |

`examples/tier0_prepare`, agent `test262` build profile, Bowser quick compiler,
CPU 11, `instructions:u`, one compiler/Rayon thread. Fixed runtime, engines,
shared entry and file reads are outside `total`; snapshot/cache-key generation,
front end, native module lookup and linking are inside. No execution is timed.
This profile differs from the integrator's release checkpoint; compare only the
matched columns above. Host activity makes wall times unsuitable for a claim.
No checkpoint gate or new QuickJS measurement was run.

[Compact receipt](benchmarks/lazy-emit-fixed-cost.json) includes all samples.
Unit bytes are unchanged: inline 781, dom-shim 11,576, base.js 1,584,377.
The dom-shim target of less than 10M instructions is **not reached**.

## Profile and cost model

Initial phase windows on CPU 10 (one process per window, millions):

| Phase | ~100-byte inline | dom-shim |
| --- | ---: | ---: |
| Complete preparation | 53.597 | 101.692 |
| Runtime generation on the second thread | 9.602 | 9.593 |
| Runtime installers on that thread | 5.390 | 5.398 |
| Fork runtime view | 4.298 | 4.277 |
| Parse / native shell | 0.124 | 8.556 |
| Native lowering | 0.182 | 14.566 |
| Lexical locals / bindings | 0.091 | 3.506 |
| Early setup encoding | 0.863 | 4.161 |

Generation/install are only part of the roughly 36M instructions spent creating
the second thread's runtime view (also fingerprinting and other initialization).
Moving a warmed snapshot compilation onto its caller's compiler stack removed
that work. It is a cold-worker cost, not a cost paid on every sequential request
already reusing a warm worker. The old probe warmed its fixed runtime on the
outer compiler thread, then dispatched snapshot compilation to another worker.

Even warm preparation cloned the runtime's read-only bodies before knowing
whether any native code survived. Native suspension/numeric/string/table and
call-protocol passes also built metadata and scanned the runtime for a script
that would ultimately use the precompiled shared entry. These costs recur per
unit. Deferring body copies and bypassing those passes brings the approximately
100-byte floor from 17.8M (thread reuse alone) to 8.9M instructions.

## Guards, ownership and compatibility

A compiler-stack marker is set only inside the two existing 16 MiB compiler
thread entry points. `compile_lazy_script_snapshot` reuses that thread when
available and no caller layout session is active; ordinary callers still use
the bounded idle-worker pool. Other
compiler APIs retain their worker isolation, including snapshot layout sessions.
The new regression captures phases on a warmed target compiler thread, checks
that no runtime generation/install occurs, and compares its Wasm/data/names
exactly with an isolated worker's output.

The native-pass bypass requires no unit initializer, no table entries, exactly
the existing eight-instruction script recipe entry, and no other native
function definition. Unknown shapes, native islands/helpers, and runtime
overrides retain the general path. The guard shares the entry recognizer with
the final emitter. Binding/setup passes still run; they rewrite unit definitions.
If native code remains, runtime bodies detach before native optimizations can
derive helpers sharing nested instructions, and before table lowering writes
runtime code. Completed script preparation still owns fresh descriptors/data.
There is no unit format change; the tiered lazy identity remains v49.

No new cache, queue, source retention or Store root was introduced. One boolean
per compiler thread records stack eligibility. Data-only preparation avoids
private copies of the 18 read-body runtime functions and the native-pass
metadata. It also avoids an additional worker/runtime view when the caller is
already a compiler thread. No process RSS reduction is claimed. The cloned
module still owns runtime types/globals/names and function indexes until it is
dropped: the fork alone costs about 4.3M instructions even for the tiny script.

## Validation / integration

- New JS fixture: separate factory identities, captured parameters, global
  aliasing and mutation; ordinary whole-module execution passes in both variants.
- Filtered independent corpus: small-script-preparation, linked-units and
  eval-roots; 6 cases each at infinity and threshold 2; both compiler variants.
- Compiler-context artifact equivalence test; shared-entry completion/strictness,
  exceptions and reentry tests; native reuse across realms: passed.
- Test262 threshold 2: 469/469 in `language/statements/variable` and
  `built-ins/Function/prototype/toString`, unoptimized and shipping optimization.
- `scripts/agents.py check --path .` and `git diff --check`: passed.

Lane-check directories: `language/statements/variable`,
`built-ins/Function/prototype/toString`. Useful fallback coverage:
`language/expressions/class`, `language/statements/generators`, `language/eval-code`.

Next: share immutable runtime-view metadata instead of cloning it per unit;
replace native-shell lowering/setup construction with direct catalog creation
metadata. Dom-shim still spends at least 23M instructions in parsing and native
lowering alone in this build. Further lazy-body guard expansion will not remove
those costs. Coordinate direct catalog work with agent/oxc-frontend; validation
and Boa removal remain in that lane. Integrator owns checkpoint gates.
