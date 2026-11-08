# PLB lane handoff

Scope: binarytrees only, plus the requested small numeric TypeScript hint control.
Started from `test262/trunk` at `30743a65`; original baseline is `cd125dc2`.

Implemented the explicit follow-up engine fix: linked `run --mode js` now
attaches collected hints before oxc lowering. Linked `compile` and layout-record
compilation do too. Cached units include a streamed digest of every hint field;
empty hints preserve the existing JS key. Native-code caching remains by Wasm
bytes; `--mode js` on .ts does not use the JS-only source-native shortcut.

The side table and attachment map live only through compilation. No hint table
is copied to a debug string or rooted globally. Disk entries share the existing
bounded FileStore budget. Specialization keeps its existing guards, fallback,
size cap and profitability checks. Linked units use inline guards; typed-call
rewrites require the whole-module dispatch table. A repeated-call measurement
exposed a 2.16× slowdown from always-fallback typed calls; this path is now disabled
for linked units, including unreachable separate entries. Hinted TS compiles eagerly so lazy bodies
cannot lose the table; JS keeps its original eager/lazy/tiered paths.

`bench/plb/binarytrees-native.ts` is a separately labelled **attempt**, with a
typed node class and unchanged tree shapes, per-node allocation and recursion.
It remains unsupported; no native execution score is claimed. The runner now
labels this candidate `ferro-native`, retaining upstream attempts as
`ferro-native-original` and `ferro-native-annotated`. Deno verifies its output
at 6, 10, 15 and 18. See `docs/plb-comparison.md` for exact blocker messages and
rough work estimates. No native-subset engine work was attempted.

Validation: the CLI regression checks specialization, string fallback, both
hinted/unhinted cache population orders, cache hits, and changed hints with the
same emitted JS. Existing JS native-cache, hint-fallback and whole-module typed-dispatch tests pass.
Test262 selection for the integrator: `language/expressions/addition` (95/95
variants pass unoptimized and optimized). Linked minimal, binarytrees JS and
Zoo Richards Wasm match main byte for byte (3,774 / 11,975 / 61,043 bytes).
Full Zoo/perf/checkpoint gates are intentionally left to the integrator.

Measurements: binarytrees/18 hints cut user instructions 2.79%, median peak RSS
282.9 → 262.6 MiB, faults 61,066 → 56,342 and wall 5.910 → 5.736 s within one
candidate build. At 15 RSS is 93.4 → 84.0 MiB. The numeric call control shows
no meaningful final improvement (2.909196G / 2.910282G instructions; 151.19 /
153.00 ms cold wall). All 100 final dynamic benchmark executions match output.

Risks: see the comparison document. Host load was 15.39–38.08, with 9/10 sets over 16;
CPU 14 was locked through both documented aliases. Candidate is the prescribed
agent `test262` profile, whereas the main probe is a release build; compare
hints on/off within one build and use instruction counts for runtime evidence.
Broader absolute compile-time comparisons require the integrator's release
build. Hint guards are existing code; enabling them can increase unit size.

Next step: land the hint propagation fix and have the user decide whether
recursive nullable object types/classes belong in the strict native subset.
Do not substitute typed arrays or change the benchmark's allocation workload.
