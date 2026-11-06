# Preparation wall: compact per-function preparation

Branch `agent/prep-wall`, based on requested main checkpoint `06c35bd3`.
The session preserves the pre-existing Cargo.lock ordering change in `6ef4f8ac`
and merges main in `a98891a1`. No gates, adapters or agent scripts were edited.

## Result

Dom-shim falls from 3.699M to 3.257M instructions (12.0% lower), but
still costs 1.32x QuickJS-NG (2.460M): **the parity target is not met**. Every
other measured script improves against the same-run baseline. The YouTube sum
falls 4.4%; base.js is 0.60x QuickJS and TypeScript 0.68x.

Release probes, CPU 12, one compiler thread, three paired repetitions per
configuration. `bench/tier0/prepare-measure.py` uses acknowledged perf windows,
`--events instructions:u,cycles:u,page-faults --phases=total --details=none`.
Fixed runtimes, engines and file I/O are excluded; sources use fresh caches and
Stores. Reference is the post-merge baseline; candidate is the final code.
Builds/tests finished before the final measurements. Other host lanes were active;
cycles are secondary and do not establish a wall-time improvement. No checkpoint
measurements, Zoo gates or Test262 runs were performed by this lane.

| Source | Baseline M instructions | Final M instructions | Change | QuickJS-NG M |
| --- | ---: | ---: | ---: | ---: |
| base.js | 1001.754 | 959.191 | -4.25% | 1587.880 |
| dom-shim.js | 3.699 | 3.257 | -11.96% | 2.460 |
| inline0.js | 51.303 | 49.652 | -3.22% | 137.039 |
| inline1.js | 12.885 | 11.873 | -7.85% | 36.895 |
| inline2.js | 2.581 | 2.281 | -11.62% | 4.822 |
| intersection-observer.min.js | 2.177 | 2.073 | -4.77% | 3.165 |
| network.js | 6.375 | 6.003 | -5.83% | 9.077 |
| scheduler.js | 3.652 | 3.400 | -6.90% | 5.139 |
| spf.js | 17.643 | 16.516 | -6.39% | 25.448 |
| web-animations-next-lite.min.js | 18.201 | 17.302 | -4.94% | 35.321 |
| webcomponents-sd.js | 28.199 | 26.654 | -5.48% | 45.752 |
| typescript.js | 1617.542 | 1532.022 | -5.29% | 2250.812 |
| **YouTube sum** | **1148.470** | **1098.203** | **-4.38%** | **1892.997** |

Bowser medians for the same acknowledged total windows (cycles in millions):

| Source | Cycles baseline -> final | Page faults baseline -> final |
| --- | ---: | ---: |
| dom-shim.js | 3.384 -> 3.139 | 46 -> 45 |
| base.js | 1285.920 -> 1287.036 | 27395 -> 26597 |
| typescript.js | 1935.441 -> 1800.684 | 39532 -> 38096 |

## Changes and individual receipts

- `de3a63e1`: optional `PROBE_REPEAT` repeats preparation in fresh realms for
  phase-window sampling; startup stays outside the window.
- `cafb68a8`: ordinary named declarations use bulk 12-byte creation records and
  `NamedSiteClosure`. Expressions needing private self-bindings, generators and
  async functions retain general recipes. Dom-shim: 3.697M -> 3.640M instructions.
  The fixed runtime Wasm grew 55 bytes. Cache identity is
  `tier0-direct-named-creation-v70`.
- `c4f963f4`: linked programs share immutable owned/encoded function and batch
  tables, copy only relocated free keys, and defer native identity encoding and
  hashing until needed. Dom-shim: 3.640M -> 3.589M; base: 1009.3M -> 995.5M;
  TypeScript: 1607.9M -> 1579.0M. Rebinding retains one root, not a chain.
- `8571b78c`: short ASCII static names stay inline; prefixes of at most 512 names
  seed the request-local key cache. Larger prefixes keep on-demand lookup;
  non-ASCII/lone-surrogate names retain the exact previous UTF-16 fallback.
  Dom-shim: 3.588M -> 3.503M; base -0.07%; TypeScript +0.07% (noise scale).
- `bc842931`: compact strings for catalog/emitter names and compact direct
  placement stubs. Dom-shim: 3.502M -> 3.342M; base: 994.8M -> 967.3M;
  TypeScript: 1584.1M -> 1547.5M.
- `9923bbb0`: reuse the island walk for creation/layout facts, skip unused
  arguments scans for arrows/script roots, keep simple binding-name lists on
  the stack, and bypass name searches for raw addresses beyond the name region.
  Dom-shim: 3.341M -> 3.305M; base: 967.3M -> 957.9M; TypeScript: 1550.6M ->
  1535.3M. The previous independent layout scan remains a test-only oracle.
- `4df6eeb5`: one temporary name record supplies canonical resolution,
  filtering and bulk registration; indexed lookups' hashes are reused, including
  during index rebuild. Unindexed runtimes retain lazy hashing and their lookup
  fallback. Dom-shim: 3.298M -> 3.262M (-1.1%); inline0 -2.4%;
  base +0.11% and TypeScript -0.04% (noise scale).

Individual receipts compare adjacent release binaries in separate runs; use the
final paired table above for cumulative effects. Raw receipts, perf recordings
and logs are uncommitted under `target/prep-wall/s7/`.

## Cost and memory review

Baseline `perf record` sampled 2,000 dom-shim preparations (3,686 instruction
samples, no losses). Allocator/free routines accounted for roughly one fifth of
samples; relocation, direct setup and name lookup were visible recurring costs.
A final 1,000-preparation recording has 3,251 samples, no losses; `_int_malloc`
is 5.1%, relocation 4.9%, direct emit 3.2%, and link-metadata encoding 2.9%.
A midpoint phase measurement attributed about 0.58M instructions to root emission,
0.87M to direct setup, and 0.66M to oxc parse plus scopes.

Actual 64-bit layouts: native LazyStub 96 bytes, direct Stub 16 bytes; Body 496,
PreparedBody/Leaf 16 each; CompactString 24. Emitter names retain their former
24-byte entry size while short names avoid heap buffers. Catalog names grow
from 16-byte Box handles to 24-byte inline strings; long names retain heap data.
Capacity accounting charges actual heap capacity and excludes inline storage.
Linked views retain one unlinked program root, including its original free keys,
and conservatively charge it in registry accounting. Name-registration bookkeeping
uses one vector instead of two vectors duplicating slices. Temporary buffers/key
caches are preparation/link scoped; source ownership stays tied to units and
linked programs. No process cache or queue was added.

Named creation also avoids interpreting a recipe frame at execution, but this
session does not measure that runtime allocation benefit. Native descriptor
hashing is deferred work: the first promotion/publication pays it. Peak RSS and
JS heap effects were not independently remeasured; the integrator measures them.
Dom-shim unit Wasm: 11,008 -> 11,008 bytes; shared script native text:
4,096 -> 4,096 bytes. These exclude the separately cached fixed runtime.

## Validation and integration

- New `tier0-named-site-closures.js` checks identity, constructor/prototype
  behavior, exact source, arity, captured scopes, strictness and native fallbacks.
  Its ordinary js_regressions case passes.
- Focused linked corpus: 14 cases at infinity/2; later 30 cases at threshold 2
  with the old/new layout-fact oracle, zero failures. Infinity selections used
  `FERROSCRIPT_CHECK_ENCODE=1`.
- Focused independent corpus: 10 cases at threshold 2 and final infinity
  (optimized/unoptimized), including Unicode/lone-surrogate keys, zero regressions.
- Final Rust checks: indexed/unindexed canonical aliases; owned/encoded bound
  metadata and unchanged cache bytes; lazy native identity family/separation.
  Native batch reuse across Stores also passes. Layout test confirms sizes above.
- `git diff --check` and `scripts/agents.py check --path .` pass.

Test262 selections for lane-check: `language/statements/function`,
`language/expressions/function`, `language/expressions/arrow-function`,
`language/expressions/object`, `language/statements/variable`,
`language/statements/try`, `language/statements/using`, `language/eval-code`.

Remaining risks are the shared layout-fact walk, native cache identity laziness
and canonical-name relocation; the retained oracle and focused tests cover the
changed cases, not the full integration campaign. The next step is the integrator's
lane-check and merge-queue checks. For another performance session, profile the
final preparation path and investigate a packed direct data/name builder that
avoids WatModule's per-name segments and duplicate lookup representations. The
phase counts above support that investigation; its benefit is not measured here.
