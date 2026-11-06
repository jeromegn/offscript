# Preparation wall: packed direct data and names

Branch `agent/prep-wall`, based on `6ee1fc6e`. Code head `e0ae6b5f`.
No gates, adapters, agent scripts or campaign/progress files were changed.

## Result

Dom-shim falls from **3.261M to 2.654M instructions (-18.61%)**. It is
**1.079x QuickJS-NG (2.460M): the parity target is not met**, with about
0.194M instructions left to remove. Every other measured source improves.
The YouTube sum improves 6.31%; base.js improves 6.45%, TypeScript 8.02%.

Release probes, CPU 12, one compiler thread, three paired repetitions per
configuration, fresh source caches/Stores and cached fixed runtimes. Used
`bench/tier0/prepare-measure.py --events instructions:u,cycles:u,page-faults
--phases=total --details=none`. Table: Bowser configuration, median instructions.
Fixed runtime/engine preparation and file I/O are outside acknowledged windows;
script execution is excluded. Own builds/tests finished before final measurement.
Other host lanes remained active: cycle minima do not establish a wall-time win.
No checkpoint gates, page-load measurements, Zoo or Test262 runs were performed.

| Source | Baseline M instructions | Final M instructions | Change | QuickJS-NG M |
| --- | ---: | ---: | ---: | ---: |
| base.js | 959.258 | 897.419 | -6.45% | 1587.878 |
| dom-shim.js | 3.261 | 2.654 | -18.61% | 2.460 |
| inline0.js | 49.635 | 47.037 | -5.23% | 137.039 |
| inline1.js | 11.874 | 11.384 | -4.12% | 36.895 |
| inline2.js | 2.283 | 2.270 | -0.56% | 4.822 |
| intersection-observer.min.js | 2.070 | 1.995 | -3.64% | 3.165 |
| network.js | 5.995 | 5.706 | -4.82% | 9.077 |
| scheduler.js | 3.405 | 3.236 | -4.98% | 5.139 |
| spf.js | 16.513 | 15.597 | -5.54% | 25.448 |
| web-animations-next-lite.min.js | 17.289 | 16.523 | -4.43% | 35.321 |
| webcomponents-sd.js | 26.658 | 25.153 | -5.65% | 45.752 |
| typescript.js | 1532.116 | 1409.294 | -8.02% | 2250.811 |
| **YouTube sum** | **1098.240** | **1028.974** | **-6.31%** | **1892.995** |

Bowser secondary counters (least of three cycle samples; TypeScript repeated,
least of six; page faults are medians from the full comparison):

| Source | Min cycles M, before -> final | Page faults, before -> final |
| --- | ---: | ---: |
| dom-shim.js | 2.691 -> 2.247 | 46 -> 39 |
| base.js | 1110.948 -> 1079.716 | 26543 -> 25250 |
| typescript.js | 1397.814 -> 1569.871 | 38075 -> 38095 |

TypeScript's repeat confirms the instruction reduction, but its best cycle count
remains 12.3% higher on this busy host. Treat this as an unresolved performance
risk requiring a quiet repeat; no wall-time improvement is established. The
integrator owns RSS/page-load and Zoo measurements.

## Changes

- `4cef7c69`: append direct data into its final buffer; transfer lookup keys as
  name records, patch bytecode by address, and trim retained buffer capacity.
  Borrow UTF-16 bytes during lookup and allocate only misses. Dom-shim 3.260M
  -> 3.082M; base 959.149M -> 936.479M; TypeScript 1532.177M -> 1507.235M.
- `ce146e0d`: stream link sections without intermediate payload buffers, combine
  name-use tables, search only canonical aliases, and stop hoisting at expressions.
  Dom-shim 3.079M -> 2.924M; base -3.8%; TypeScript -4.4%.
- `f2bdf32a`: reuse binding/property keys for inferred function names; omit the
  second name-setting operation after direct named declaration creation.
  Dom-shim 2.928M -> 2.776M; base -0.37%; TypeScript -2.3%.
- `dfe377ed`: roots with at least eight binding/declaration entries use packed
  records and a shared runtime helper. Its four passes preserve validation before
  mutation and the old ordering; smaller roots retain general recipes.
  Dom-shim 2.781M -> 2.697M; base/TypeScript flat within 0.02%.
- `e0ae6b5f`: roots without classes skip unused island/layout facts. Root bindings
  are extracted and release flags cleared during direct setup; class/non-root
  cases keep the full walk. The isolated guard saves 1.4% on dom-shim. Alias
  storage starts on demand, initially at most 64 entries, then grows with hits.

Individual receipts compare adjacent binaries in separate runs. Use the table
for cumulative effects. Unit cache identity is `tier0-packed-script-bindings-v72`.
Raw receipts and logs are uncommitted under `target/prep-wall/s8/`.

## Cost and memory

Final dom-shim phase windows (two paired repetitions, Bowser, M instructions):
root emission 0.463 -> 0.318; direct setup 0.820 -> 0.560;
oxc catalog 0.272 -> 0.269; linking 0.377 -> 0.234.
Dom-shim unit Wasm shrinks 11,008 -> 9,584 bytes; shared native entry text stays
4,096 bytes. Cached fixed runtime Wasm grows 1,502,265 -> 1,502,605 bytes (+340).

Packed placement removes per-name segment buffers, their cloned lookup keys and
its segment patch index. Final payload capacity is trimmed before retention.
Names still have independent bytes in the payload and public name records;
raw body buffers still copy into the payload, whose construction grows
geometrically. Lookup maps and temporary vectors live only through preparation
or linking. The single use-flag table has wider entries than the old wanted set,
so many-unused-name cases can trade temporary table space for fewer lookups.
There is no new process cache, queue or JS root. Peak RSS was not remeasured;
the integrator must measure resident effects rather than infer them from traffic.
Bulk declaration loops also replace interpreted recipe work at execution, and
omitting repeated function naming avoids transient String wrappers; those runtime
allocation effects are expectations, not measurements from this session.

Keep the complete static-name prefix: cold property/binding names must be
canonical before a Map can intern their text. Dropping the prefix needs a
correct general canonicalization fallback; packing alone does not provide it.

## Validation and integration

- Packed direct data versus segments/full root-walk oracle: exact payload bytes,
  name addresses, relocations, lazy sites and directory records match. Fixtures
  include empty/Unicode/lone-surrogate names, nested closures and class contexts.
- Streamed custom sections match the retained legacy encoder byte for byte.
- Indexed/unindexed canonical aliases pass, including a final capacity-only check.
- New `tier0-packed-data-names.js` passes ordinary unoptimized js_regressions;
  it covers exact key ordering, cold Map/static-key collisions, identity and names.
- Encode-checked focused corpora: **66 optimized/unoptimized cases**, zero failures:
  independent infinity/2 and linked threshold 2, 22 cases each. Includes names,
  lazy emission, shared leaves, globals/TDZ, tagged templates, regexps and patterns.
- `git diff --check` and `scripts/agents.py check --path .` pass.

Test262 selections for lane-check: `language/statements/function`,
`language/statements/variable`, `language/expressions/function`,
`language/expressions/assignment`, `language/expressions/object`,
`language/expressions/class`, `built-ins/Map`.

The main remaining risks are global declaration ordering and the guarded root
facts bypass. General recipes/full walks and byte-comparison oracles remain.
Next: integrator lane-check, merge-queue Test262 and perf checks. For another
performance session, profile the remaining direct setup (0.560M): threading catalog
IDs into creation records could remove span indexing and remapping tables.
That benefit is unmeasured; retain the source-range fallback and validate page
execution as well as compile-only preparation. Root emission still costs 0.318M.
