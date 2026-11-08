# Streaming preparation: remove unused planning

Session base: merged `test262/trunk` at `3419e172`. Streaming remains automatic
at 64 KiB and above, with whole-file fallback and env-gated diagnostics.
Wire format and tiered cache identity are unchanged.

## Change and cost

`ListEmitter::statement` no longer walks each non-function statement with
`islands::Plan` or fills its declaration/site maps. The streaming transaction
cannot publish native helper ordinals: direct operations need no plan, and a
helper request still fails before publication and selects whole-file fallback.

Production scope resolution now skips assigning diagnostic declaration IDs.
Diagnostic scan/replay retains its deterministic IDs, including the existing
source-offset/spelling tie break. Production resolves captures by name/scope
and orders declarations at emission; its former identity sort was redundant.

There are no new allocations, caches or retained roots. Removed maps were
already temporary, so an RSS reduction was not assumed. AST group limits,
oversized-statement behavior and the 2 MiB scratch retirement limits remain.
Remaining costs include parsing, static-name union/interning, symbolic capture
linking, emitted catalogs/data, and fixed runtime/code memory.

## Correctness

- Streaming parser/catalog/executable/parallel units: **19 passed, 3 ignored**.
- Filtered `tier0-stream` corpus, encode-checked at threshold 2:
  **16 cases, 184 interpreter entries, 38 native compilations, zero failures**.
- Independent linking at inf: **16 cases, zero regressions**, including the
  assertion against native compilation below the threshold.
- Test262: **2,561/2,561 variants pass at both optimization settings** across
  1,348 files. [Optimized record](../tests/test262-progress/e8767a8986147c52e01d6dec52c931ebd3fc8057aedcbd3e3dd8acaa8e421388.json).

Test262 commands explicitly set `FERROSCRIPT_TIER_THRESHOLD=2` as well as
`FERROSCRIPT_STREAM_SCOPE_BODIES=''`; the latter alone does not enable tiering.
Queue `language/expressions/object` and `language/statements/variable`.
No full corpus, full Test262, checkpoint or performance gate was run.

## Measurements

Frozen binaries and receipts: `target/mem-prep-cost/`, including `cargo.sh`,
`measure.sh`, `measure-finish.sh`, `binaries.sha256` and the raw JSON files.
All reported measurements held CPU 15's prescribed lock. The concurrent
validation build/tests excluded 14, 15 and their sibling threads. Runtime/engine caches were seeded with
absolute paths; script caches were cold. Probe uses the system allocator;
CLI uses jemalloc. Runtime compilation is excluded from measured RSS runs.

Build: agent test262 profile, crate opt-level 3, thin LTO, 16 codegen units,
debug assertions/overflow checks disabled, JAWSM opt-level 3, one Cargo job.
Other package profile overrides remain. Published main probes are frozen at
`92eb6800`; this session's base includes later merged work and changed
build/dependency layout. Only the local before/after pair isolates this patch.

Preparation instruction medians (Bowser): five local before/after runs,
three published-main runs; billions:

| Source | Local before | Branch | Change | Published main | QuickJS-NG |
| --- | ---: | ---: | ---: | ---: | ---: |
| base | .924810 | .915700 | -0.99% | .901230 | 1.587881 |
| TypeScript | 1.388240 | 1.380652 | -0.55% | 1.355485 | 2.250812 |

Same-build off/on, separate three-run batch:
base **.870839 -> .915599G (+5.14%)**;
TypeScript **1.320229 -> 1.380738G (+4.58%)**.
Base still needs approximately **1.22M** instructions removed to reach 5%.
Published main remains faster in instructions; that cross-build difference is
not attributed to this patch. Linked Wasm stays **285,282 / 355,904 bytes**.
CLI ELF text grows **14,464 bytes (+0.033%)**.

Seven-run repeated interleaved memory: least peak MiB / median process faults:

| Source | Local before | Branch |
| --- | ---: | ---: |
| print(0) | 32.61 / 2,090 | 32.83 / 2,112 |
| base | 61.37 / 10,607 | 61.87 / 10,618 |
| TypeScript | 85.07 / 18,785 | 85.36 / 18,796 |

The first batch shifted roughly 3 MiB across both the small control and large
scripts; its small fault reduction also tracked the control. The repeat did
not establish an RSS or fault win. Base retains the approximately 10.6k target.
Lower allocation traffic alone is not a resident-memory result.

Seven-run standard head-to-head: wall seconds / least peak MiB / median process
faults (the measured CLI page includes preparation and execution):

| Source | Branch | Published main | QuickJS-NG in branch batch |
| --- | --- | --- | --- |
| print(0) | .015 / 33.0 / 2,130 | .013 / 33.9 / 2,055 | .002 / 3.7 / 260 |
| base | .142 / 62.0 / 10,635 | .141 / 62.9 / 10,556 | .167 / 34.9 / 8,630 |
| TypeScript | .247 / 83.4 / 18,838 | .239 / 86.4 / 18,737 | .253 / 66.2 / 16,666 |
| page | .251 / 65.4 / 11,857 | .253 / 65.5 / 11,686 | .180 / 35.1 / 8,678 |

QuickJS page wall was .285s in the separate main batch; local-before page was
.220s. Timing lead changes between batches; no durable wall-time gain is claimed.
Five-run whole-process user instruction medians for the page:
local before **1.241023G**, branch **1.233795G (-0.58%)**, published main
**1.195108G**, QuickJS-NG **1.656660G**. Page cycles increased despite fewer
instructions, reinforcing that the observed wall differences are not causal.

The first page-counter harness stopped on a stdout assertion: QuickJS's wrapper
returns timing JSON rather than application stdout. The corrected run checks
Ferro before/after/main output equality, clears script caches, and reruns all
four policies; only that completed run is reported.

## Handoff

Next: remove the remaining 1.22M base instruction margin, then the lexical and
other-statement fallbacks. Profiled short-name union/interning lookups remain
candidates; changing the syntax group request above 32 does not increase the
parser's hard cap. Preserve the current AST bounds.

Base's process-fault gap to QuickJS is 2,005 versus 1,870 for print(0), suggesting
fixed startup remains a larger memory/fault target than these temporary maps.
This control comparison is not an allocation or resident-memory attribution.
RSS and page wall time still exceed QuickJS-NG; the overnight goal is unfinished.
