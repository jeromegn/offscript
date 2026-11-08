# Native TypeScript classes, nullable values and recursive types

Branch `agent/native-ts`, base `aca8f7c0`. Classes: `fccac379`; nullable values:
`dc90084b`; final step adds recursive layouts and binarytrees acceptance.
Strict native rejection still requires explicitly selecting `--mode js`.
The generic compiler, runtime helpers, unit format and cache identity are unchanged.

Classes use nominal fixed layouts with mutable Wasm GC fields. Constructors
return a fully initialized struct; methods are direct native functions with an
explicit receiver. Arguments and constructor values evaluate once in source
order. Aliases share the original reference. Existing plain records retain
immutable fields and scalar replacement, including nested initializer order.

`T | null` supports numbers, strings, records, classes and fixed buffers, strict
null equality, local narrowing, calls and returns. Reference unions use nullable
GC references. Nullable numbers box on entry to the union and unwrap to f64 on
proven numeric paths. Generic boundaries translate null to/from the runtime's
i31 sentinel. Native local proofs eliminate redundant guards; mutable field
narrowing is not trusted. Null dereferences throw catchable JavaScript TypeErrors.
Field writes evaluate RHS effects before checking a nullable receiver.

Schemas contain finite graph IDs. Parsing reserves named record/class layouts;
instantiation memoizes cyclic provenance nodes before visiting children. Cycle
checks require a nullable edge in every record cycle. Structural comparison is
coinductive for plain records; classes stay nominal. Representation groups select
one layout, and dependency SCCs become Wasm `rec` groups. Recursive types never
qualify for scalar replacement. Acyclic layouts retain their emission path.

Limits: constructors must assign each declared field exactly once in straight
line code and cannot read/expose `this` during initialization. Classes must
precede executable top-level statements. Inheritance, accessors, static/private/
modified/optional members, field initializers, class exposure to the generic
runtime, nullable collections, and `T | undefined` are rejected. Recursive alias
indirection without an available record/class placeholder remains unsupported.

The unchanged PLB acceptance source is now in `bench/plb/binarytrees-native.ts`.
The harness replaces `Deno.args[0]` with its string argument. Numeric conditionals,
JS left shifts and unary string-to-number conversion complete that path. Decimal
string literals fold at compile time; other strings use the existing conversion
helper, which still allocates its numeric result. Native mode does not implement
Deno's argument API itself.

## Validation

Optimized, encoder-checked `native_syntax`: 20 passes; `retained`: 6 passes.
Focused library tests pass for SCC cross edges/dependency ordering and compact
scalar DAG sharing. Tests include mutable aliases, methods, constructor order,
nullable primitive/reference boundaries, catchable null read/write errors,
recursive class cycles, equivalent recursive record aliases, and rejection cases.
Binarytrees matches exact expected output at 6, 15 and 18; the latter outputs
agree with fixture-validated Node and Deno oracles. Only argument substitution is
performed. `scripts/agents.py check --path .` and `git diff --check` pass.

Test262 selections for lane-check: `language/statements/class` and
`language/expressions/class` as generic-path smoke checks. Test262 does not invoke
the strict native frontend. No checkpoint gate or local Test262 run was made.

## Measurements

Release CLI, CPU 15 under both documented flock aliases, three samples. Wall,
peak RSS and minor faults are medians from the unchanged PLB harness;
instructions are separate three-run `perf stat -e instructions:u` medians with
output rechecked. Runtime caches remain warm; script/native-unit caches are
cleared each invocation. Host load exceeded 16: timing is noisy, while instruction
counts are stable. Full numbers and fingerprints: [native-ts.json](benchmarks/native-ts.json).

| Input | Engine | Wall s | Peak MiB | Minor faults | G instructions |
| --- | --- | ---: | ---: | ---: | ---: |
| 15 | Native | 1.806 | 116.2 | 19,654 | 16.225 |
| 15 | TS with hints | 0.620 | 87.8 | 11,370 | 10.585 |
| 15 | JavaScript | 0.614 | 80.0 | 10,462 | 10.505 |
| 15 | QuickJS-NG | 0.921 | 31.4 | 7,562 | 13.727 |
| 15 | Deno | 0.151 | 91.1 | 11,464 | 1.355 |
| 18 | Native | 2.236 | 160.9 | 36,325 | 24.355 |
| 18 | TS with hints | 6.291 | 274.6 | 60,581 | 112.142 |
| 18 | JavaScript | 6.399 | 266.6 | 59,686 | 112.093 |
| 18 | QuickJS-NG | 12.775 | 259.3 | 65,932 | 145.168 |
| 18 | Deno | 0.873 | 259.4 | 54,474 | 11.211 |

At 18, native beats QuickJS-NG on all four measured axes. At 15, it loses on
all four. Deno still wins wall time and instructions at both sizes.

Five runnable `examples/*.ts` produce byte-identical Wasm and identical stdout
against main `30743a65`. With the same release execution host, instructions are:

| Example | Main | Final |
| --- | ---: | ---: |
| hybrid | 14,927,239 | 14,926,949 |
| loop | 14,932,537 | 14,930,220 |
| records | 14,931,752 | 14,937,807 |
| retained | 15,033,969 | 15,002,168 |
| roundtrip | 14,955,657 | 14,929,990 |

Spread is below 0.22% with identical code. `examples/navier-stokes.ts` has the
same pre-existing `addFields` allocation-length bounds rejection in both builds.
The initial comparison mixing release and test-profile hosts was discarded.

## Cost review and next step

Each class allocation creates one GC struct; field loads/stores and calls stay
inside Wasm. There is no method table, descriptor map, wrapper, persistent cache
or added host crossing. Null is a reference value, without a per-null allocation.
Graph/memo/SCC metadata lives for one compilation and does not expand with the
runtime tree. Canonical layout propagation avoids a redundant temporary vector.
Only nullable local IDs enter the compiler's narrowing sets.

Separate diagnostic samples attribute 1.69/1.74 s to Wasmtime compilation at
15/18, versus 0.052/0.603 s executing top-level tree code. Frontend/backend Wasm
preparation takes 0.101/0.093 s. Native still links the whole runtime on every
cold invocation; cached-runtime linking for native modules is the next prototype
to measure, rather than assuming the small-input loss is tree execution.

At 18 the diagnostic GC heap has 70.1 MiB capacity/residency and 24.1 MiB
currently allocated after execution; this includes garbage, not a post-GC live
census. File-backed residency is about 43 MiB; anonymous residency reaches
116.7 MiB before store release and falls to 46.4 MiB afterwards. Compilation,
retained heap capacity and live data are distinct remaining costs. Broader heap
policy changes need a live-data census and repeated measurements. Raw local
artifacts remain under `target/native-ts/`; nothing was pushed.
