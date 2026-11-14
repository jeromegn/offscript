# Console

Ferroscript's console predates the web-global work: commit `522c697f` introduced the real global object and the guarded direct `console.log` lowering. This change fixes its coercive argument writer and replaces the old console JavaScript prelude with native runtime functions. `print(value)` uses the same safe writer; uncaught-exception reporting retains its existing separate writer and exit behavior.

All Console namespace methods are own, writable, enumerable, configurable functions, work detached from their receiver, and stringify through the native-function path. The console global remains writable/configurable and has the standard empty intermediate prototype. There is no new option or import: embedders can replace the global or individual methods. Console remains present in every runtime variant.

| Methods | Stream / behavior |
| --- | --- |
| log, info, debug, dirxml | stdout; formatted arguments |
| warn, error | stderr; formatted arguments |
| trace | stderr; formatted message followed by native captured stack |
| assert | stderr only for a falsy condition; `Assertion failed` prefix |
| dir | stdout; inspect first value; safely read data-only depth option |
| table | stdout; bounded text table; optional array of column names |
| count, countReset | named counters; missing reset warns on stderr |
| group, groupCollapsed, groupEnd | stdout labels; two-space indentation on every line |
| time, timeLog, timeEnd | named monotonic timers; missing/duplicate labels warn on stderr |
| clear | resets group indentation; redirected output has no screen-clearing escape |

`fd_write` is the existing host boundary, fd 1 versus fd 2. There is no finer host-level enum. The CLI enables streaming by default and routes fd 1/2 to the process stdout/stderr. Library runs with streaming disabled collect both into their output buffer. Messages may span writes, at most 64 iovecs and 8 KiB of staged text per write; top-level strings stream without truncation. Native stack formatting uses the existing stack host contract and its bounded caches. Trace captures at most 20 frames and ignores the mutable Error.stackTraceLimit property. Console timers use the same microsecond-coarsened monotonic clock as `performance.now`, including `JAWSM.setPerformanceClock({now,timeOrigin})`. With performance disabled they use shared-host operation 9 directly, or a stationary zero clock when unavailable. With performance enabled but no clock host/hook, timer methods print a clock-unavailable warning. Read `performance` once before installing its lazily exposed clock hook. No second hook is added.

## Safe inspection

The formatter is implemented in Wasm, alongside the native value records and bounded UTF-8 writer. It never invokes value conversion hooks, accessors, proxy traps, iterators or custom inspection callbacks. String and number arguments bypass the object inspector entirely. The writer no longer copies a converted-argument array or pre-scans all arguments for objects. Inspection state exists only for a call; no inspected value is cached or retained afterward. Counters and timers allocate maps on first use, with at most 1,024 distinct labels of at most 256 code units; ending the last timer releases its map.

Strings at top level are raw, nested strings quoted. Symbols use their internal descriptions, BigInts have `n`, and negative zero is preserved. Internal records provide arrays, typed arrays, ArrayBuffer byte lengths, Map/Set contents, Date/invalid Date, RegExp, boxed primitives and Promise state. Weak collections and WeakRef stay opaque. Own enumerable string and symbol keys are shown; ordinary non-enumerables are omitted. Accessor descriptors print `[Getter]`, `[Setter]` or `[Getter/Setter]`. Error formatting reads native captured/cached stacks or an own string-valued stack without calling its getter, includes cause and enumerable extra properties. Constructor names are obtained only from data descriptors. Lazy function names are read directly, without creating their descriptor maps or prototype objects. Proxies, including revoked/callable proxies, print `Proxy {}` without reading the target or traps.

Default depth is 2. The independent traversal budget is 512 values, at most 100 displayed items per container and 1,024 scanned property/table slots; a single key, nested string, symbol description or cached stack is limited to 4,096 units. Very large BigInts become `[BigInt]`. `dir` depth is bounded to 0–8. Tables show at most 100 rows, 20 data columns and 40 units per data cell (column names are limited to 4,096). Groups saturate at 32 levels. These bounds apply before materializing collections of keys, and path references are cleared on return. Raw top-level strings are the deliberate streaming exception to output-size limits. Rope reads walk the bounded-depth rope without flattening it, including streaming raw ropes. Static property names are read in place before clipping, and array inspection reads individual numeric cells without boxing the complete backing array. Typed-array inspection reads at most eight raw backing bytes per displayed element, avoiding the ordinary element getter's whole-backing conversion for cross-width views.

The [Console standard Logger](https://console.spec.whatwg.org/#logger) substitutions support `%s`, `%d`, `%i`, `%f`, `%o`, `%O`, `%c` and `%%`. Symbols are safe for `%s` and yield NaN for numeric conversions; `%d` of BigInt retains `n`. Primitive numeric conversions use the engine's standard conversion/parser functions. CSS is consumed and ignored. Substitution work is bounded to 65,536 format/output units and 1,024 arguments; larger format strings or argument lists are printed without substitution. Extra arguments stream normally. Numeric substitutions of strings longer than 65,536 units yield NaN.

## Deliberate differences from Node

The Console standard leaves presentation to implementations. This is not `util.inspect` compatibility:

- Objects passed to `%s` are inspected, and to numeric substitutions yield NaN; labels use a safe object placeholder (and BigInt labels retain `n`). Node can invoke user conversions. Custom inspection and `dir` getter options are ignored. `dir` currently supports only a data-valued depth option.
- `%o` and `%O` share default depth 2 and enumerable-property behavior. There are no ANSI colors, hidden-property expansion, or proxy target display.
- Nested quoting uses single/double quotes and Unicode control escapes; identifier-key recognition is ASCII. Custom Symbol.toStringTag labels are ignored.
- Circular references use `[Circular]`, without numbered anchors. Arrays use one item per line past an 80-unit threshold, rather than Node's column packing. Width counts UTF-16 units, not terminal display columns; argument prefixes do not affect wrapping.
- RegExp shows its stored pattern/flags; literal-source escaping can differ from Node.
- ArrayBuffers show byteLength without a hex dump; external byte storage is opaque. Extra own properties on most exotic values and functions are omitted. Sparse holes are printed separately. Ordinary property-map order is preserved rather than sorting integer-like object keys. Property-map elision counts can include hidden/deleted slots; Map/Set elision uses a generic `... more items` marker.
- Class-shaped functions are recognized by their own non-writable prototype descriptor. Mutating descriptors can therefore affect this diagnostic label.
- Tables use bounded, left-aligned text cells; they do not expand Map/Set entries or invoke accessors. Screen clearing is a no-op beyond resetting indentation. Missing/duplicate counter/timer warnings are synchronous plain stderr diagnostics, without Node's process warning prefix.
- Stacks use engine locations, and a host without stack support gets an explicit `<console.trace>` frame. Error extra-property braces use the ordinary compact layout, with non-enumerable cause appended after enumerable extras. Timer text always uses milliseconds with at most three fractional digits.

## Validation and cost

Baseline: CLI built from `origin/main` at `a7789ecf`; final runtime source:
`29d38a4e`, including the final origin/main fetch/header-policy merge. The
baseline remains the origin/main revision at task start, so the final presence
comparison also includes those merged changes. Node is pinned to 24.16.0 at
`/nix/store/zvj0hl7rhh0ccr5vkcg3ijs3xm3sgyac-nodejs-24.16.0/bin/node`.
`console-format.js` and `console-api.js` stdout comes directly from Node.
Implementation-defined safety cases have a separate original golden; trace
text also has CLI assertions for real source frames and output streams.

The five reported expressions now print:

```text
Symbol(x)
a Symbol(Symbol.iterator) 1n null undefined { s: Symbol(p) } [ Symbol(q) ]
Symbol(f) Symbol(g)
[Object: null prototype] {}
{ toString: [Function: toString] }
```

The null-prototype object with an own `a: 1` prints
`[Object: null prototype] { a: 1 }`; the expression `Object.create(null)`
itself has no `a` property. Neither object conversion hooks nor accessors run.

All five console regression files pass native, threshold-2 tiered and
interpreter-only execution: **15/15 runs**. The final capped foreground checks
pass: **801 JS regressions**, **545 library tests (26 ignored)**, **24 CLI tests**,
and the agent workflow guard. The existing CLI exit/output tests continue to
pass. The library lazy-state probe confirms counter/timer maps remain null
after an empty script. No Test262 suite was run. Commands/status/durations:
[checks.json](console/checks.json). Local detailed logs are under `target/console/`.

Presence uses fourteen alternating warm visits per executable, CPU 16,
tiered mode at the default threshold, with 0.2 ms `/proc` RSS sampling.
Compilation/warmup is excluded. RSS values are sampled lower bounds; small
page differences are noisy and no memory reduction is claimed. Major faults:
page-presence: baseline 2, candidate 0; empty-presence: baseline 3, candidate 40.

| Measurement | Main | Console fix | Change |
| --- | ---: | ---: | ---: |
| Runtime Wasm bytes | 2,177,573 | 2,188,464 | +10,891 |
| Native runtime text bytes | 10,334,208 | 10,395,648 | +61,440 |
| Canonical runtime types | 1,022 | 1,022 | 0 |
| Warm page instructions | 144,036,274.5 | 143,912,672 | -0.0858% |
| Warm page faults | 5,070.5 | 5,086.5 | +16 |
| Warm page sampled peak RssAnon KiB | 18,414 | 18,438 | +24 |
| Empty tiered script instructions | 29,490,974.5 | 29,451,836.5 | -0.1327% |
| Empty tiered script faults | 1,484 | 1,520.5 | +36.5 |
| Empty tiered script sampled peak RssAnon KiB | 4,466 | 4,476 | +10 |

Both instruction costs satisfy the maximum +0.05% presence budget. The old
console IIFE's execution/allocation is removed; native own method wrappers
exist at startup, while formatter state and counter/timer maps are created
only on use. All helper signatures and GC representations reuse existing
canonical types. Fixed code-image cost grows, as measured separately above.
Raw samples: [page](console/page-presence.json),
[empty](console/empty-presence.json).

Call cost subtracts a 100,000-call process from an otherwise equivalent
200,000-call process: 100,000 additional calls after an initial warmup batch.
Numbers are medians of five alternating repeats on CPU 16. Native
`ferroscript run` and Node both stream stdout to `/dev/null`, including their
respective transport machinery. Ferroscript compilation is excluded through
warm disk caches. Node's JIT work occurs in both processes; subtraction largely
removes initial JIT cost rather than treating a fresh V8 process as fully warm.

| Instructions per additional call | Main | Console fix | Node 24.16.0 |
| --- | ---: | ---: | ---: |
| string | 5,263.95 | 5,253.86 | 7,391.93 |
| number | 4,783.01 | 4,766.05 | 11,553.15 |

String change: -0.1918%;
number change: -0.3547%.
Neither hot path regresses. Reproduce with `benchmarks/console/calls.py`;
raw counters are in [call-cost.json](console/call-cost.json). Presence uses
`benchmarks/web-builtins/presence.py`, substituting an empty script for page.js
for the empty comparison. Run these inside the memory-capped scopes described
in `docs/agent-workflow.md`.

The bounds concern inspection bookkeeping/generated representations. Hosts own
output collection, whose retained buffer can grow with emitted bytes when
streaming is disabled. Untruncated raw strings stream from existing rope
storage without allocating another full backing. Presence RSS is measured;
worst-case payload peak memory is not. Temporary strings, descriptors and
tables still allocate/copy within the explicit budgets.
