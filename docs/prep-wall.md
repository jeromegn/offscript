# Inline symbolic-name indices during emission

Branch `agent/prep-wall`, based on `9ac4339f` after merging `test262/trunk`.

## Change and cost model

`Emitter::name_index` previously allocated a hash table for every nonempty
body, hashed even the first spelling, and grew the table as names accumulated.
The fault-site report attributes 89 base.js faults to name-index hash capacity
in its older diagnostic capture; that is attribution, not a projected saving.

The emitter now borrows its first eight distinct spellings in inline slots.
Lookup preserves the original insertion-order operand indices. A ninth distinct
name materializes the existing foldhash map, reserves for all nine names, and
seeds it once. Subsequent operations use the normal map path. Annex B checks
and non-simple parameter/body binding lookups use the same index abstraction.

This removes hash-table allocations for bodies with one through eight names
and the early table growth for larger bodies. Inline lookup compares at most
eight strings. The tradeoff is 128 bytes of borrowed inline slots plus enum
metadata per live emitter and bounded linear comparisons before promotion.
There are no new owned name strings, source copies, caches or host/Wasm calls.
All borrowed roots and map capacity die with the emitter. The body's existing
owned names, fixups, bytecode and their insertion order remain unchanged.
Unit format, payload bytes and cache identity are unchanged.

## Validation

- Filtered threshold-2 corpus, `FERROSCRIPT_CHECK_ENCODE=1`: eight cases,
  68 interpreter entries, 38 native compilations, zero failures. Filters:
  `tier0-name-indices,tier0-block-functions,tier0-duplicate-parameters,`
  `tier0-parameter-tdz`. Both default and unoptimized cases run in this corpus.
- Final selection with `FERROSCRIPT_AGENT_TEST_OPTIMIZED=1`: eight cases,
  70 interpreter entries, ten native compilations, zero failures (after adding
  the exact-eight-name boundary case).
- Ordinary whole-module `js_regressions -- tier0-name-indices`: one passed.
- New regression repeats properties before/after the inline threshold, includes
  Unicode names and block shadowing, and checks non-simple parameters with a
  body function and captured variable.

Logs: `target/prep-wall-name-focused.log`, `target/prep-wall-name-final.log`,
`target/prep-wall-name-js-final.log`.
`git diff --check` and `scripts/agents.py check --path .` pass.
An initial command placed the filter before `--`; the wrapper started the full
library suite. That process was stopped and is not counted as validation.

## Measurement and handoff

No checkpoint measurements or gates were run, following the lane instructions.
The sub-0.13-second base.js target is **not established** by this change.
Expected benefit is fewer allocation/growth operations during reachable emission;
wall time, user/sys, process faults, peak RSS and generated code size need the
integrator's measurements. Compare main and candidate, then QuickJS-NG's
compile-only probe, with nine alternating runs for base.js and typescript.js.
The lane-check measurements should decide whether the inline threshold pays
for its extra comparisons and stack storage on ordinary workloads.

Integrator Test262 directories: `language/expressions/property-accessors` and
`language/statements/block`. Focused regressions also cover parameter bindings.

Remaining fault paths: individually allocated canonical UTF-16 placement names,
final staged-to-packed payload copy, raw segment buffers, and guest-memory
linking. Emission's owned long body names and bytecode growth also remain.
The final public name directory still requires independent owned byte vectors;
removing their allocations needs a broader ownership/API change. An earlier
exact-size early-packing prototype increased instructions and did not improve
RSS (recorded in the preceding lane session); it was not reintroduced here.
Next step: integrator lane-check, including the requested timing/RSS/fault
comparison, then merge queue if the candidate is a measured win.
