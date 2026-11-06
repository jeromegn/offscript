# Preparation working memory

Merged main 06c35bd3 with the bounded preparation pool (merge 9d4f4361).
The combined tiered cache identity is v70. This session changes cold preparation
ownership and relocation scratch, without changing the unit wire format.

## Implementation

The previous session's pool remains: per compiler thread, at most 64 MiB of
returned parse/semantic/catalog capacity; expiry after two seconds idle and
`target::release_preparation_memory()` for host batch boundaries. Active leases
own their data. No borrowed AST/name, semantic binding, or execution root enters
the pool. Parse working sets over 24 MiB are released; smaller arenas reset.
Semantic dependents are destroyed before arena reset. Flat stores and numeric
catalog scratch can be reused. The CLI releases scratch before execution.

Cold-script changes:

- Lazy snapshot compilation borrows the source rather than cloning the whole
  DynamicRequest just to rebase it. Independent direct preparation derives data
  and table placement separately and excludes realm canonical names. Linked
  preparation retains its supplied placement/names. Native/non-script fallback
  still receives an owned, rebased request. Snapshot serialization is unchanged.
- Body placement reserves relocation space from existing fixup/layout counts
  and writes records directly into the unit's vector. Names/literals have already
  been placed, so the body base is final. This removes the second per-body
  relocation vector and its final copy; record order and values are preserved.
- No new cache or retained allocation was introduced. The remaining source
  registry copy supplies the program's independently owned lifetime.

## Attribution and rejected experiments

Main base.js phase windows, one diagnostic repetition (faults): parse 10,929;
semantics 3,733; function catalog 1,005; direct setup 4,146; total 27,208.
The full AST accounts for about 44.8 MB on base.js and 53.9 MB on TypeScript.
Semantic references, unresolved-reference scratch, scope headers, bytecode growth,
unit data segments and relocation/name-use vectors are remaining allocation sites.
A release realloc/backtrace probe confirms megabyte growth copies in emission,
placement and final custom-section encoding. Allocation movement varies with ASLR
and allocator reuse; eliminating an allocation alone does not establish fewer
faults or lower RSS.

The source clone has a predictable first-touch cost: about 650 pages for base.js
and 2,190 for TypeScript. The measured per-step fault reductions match those sizes.
The relocation change reduces instructions by 0.6–0.9%; base faults were unchanged,
while TypeScript saved about 255 window faults in its per-step comparison.

Rejected, with no production code retained:

- MADV_HUGEPAGE on full, aligned 2 MiB regions inside large allocations, including
  arenas and emission buffers, via a disposable allocator interceptor. Fault
  savings were inconsistent (none on TypeScript), and cycles generally rose.
- Writing custom-section payloads directly into the final Wasm buffer: faults
  barely changed and instructions rose about 2%. The bulk encoder stays.
- Priming eager bytecode buffers from a bounded source-size estimate: base window
  faults rose from 26,231 to 27,001 despite slightly fewer instructions. Compact
  initial reservations stay. Spare capacity and allocator reuse matter here.

## Measurements

Release tier0_prepare, cached runtime, one CPU, fresh process per script.
Official prepare-measure.py windows use instructions:u,cycles:u,page-faults,
--phases=total --details=none. Per-step comparisons use three repetitions; the
final main comparison uses five. Main reference is
/data/ferro-agents/probes/tier0_prepare-main (same hash as -06c35bd3).
The host was busy; repeat cycles in the integrator's quieter gate.

The following Bowser windows compare main -> both retained changes (CPU 2):

| Source | Instructions | Cycles | Faults |
|---|---:|---:|---:|
| base.js | 1.00220G -> 1.00002G | 1.19399G -> 1.15854G | 27,206 -> 26,233 |
| typescript.js | 1.61669G -> 1.61409G | 1.90253G -> 1.91804G | 39,511 -> 38,896 |

The narrow dom-shim window was 3.69932M -> 3.70235M instructions,
3.51981M -> 3.79997M cycles, and 47 -> 54 faults. The pool baseline already
measured 57–60 faults here. Check the small cycle window in the quiet gate.

Whole-process wait4 medians, main -> final; seven repetitions for the two small
inputs, three for base.js and TypeScript:

| Source | Peak KiB | Minor faults |
|---|---:|---:|
| print(0) | 59,220 -> 59,120 | 4,426 -> 4,432 |
| dom-shim.js | 59,620 -> 59,692 | 4,471 -> 4,486 |
| base.js | 138,420 -> 140,768 | 32,279 -> 31,258 |
| typescript.js | 175,956 -> 174,272 | 46,119 -> 45,448 |

RSS varied across runs: an earlier three-sample small-script comparison showed
about +5% peak RSS; the seven-sample repeat above did not reproduce it. Base RSS
also moved in both directions between series. No stable base RSS win is claimed.
ELF text grew only 31.2 KiB versus main (58,172,769 -> 58,204,693 bytes).

The rss-measure.py CLI was also run. Its peak summary uses a minimum; the table
above uses medians of raw samples obtained through its wait4 helper instead.
Per-step receipts and rejected probes are under target/mem-prep/session2/.
Those scratch artifacts are not required to build or run the changes.

## Validation and handoff

Focused independent corpus: tier0-relocation-layouts and tier0-linked-units,
thresholds inf and 2, FERROSCRIPT_CHECK_ENCODE=1, both optimization settings.
Both runs passed. Ordinary relocation-layout regression passed default and
unoptimized. The cross-script tier0_linked_units matrix (48 combinations) and native lazy
placement/independent relocation test also passed on the final source.
An initial invocation placed its filter before `--`, so the wrapper ran unrelated
ignored audits, which failed for missing environment variables. Clean focused
reruns supersede that invalid selection; no audit/gate changes were made.

Test262 directories for lane-check: language/statements/for and
language/statements/try. No Test262 selection or checkpoint gate was run here.
Remaining costs: full eager AST/semantic construction, the owned registry source,
bytecode buffer growth, name materialization, and final placement/encoding copies.
The next focused ownership experiment is a shared source handle for snapshots
and registry: it could avoid another 2.7/8.9 MB copy. Its peak-RSS benefit is
uncertain because registration follows AST release. Keep existing borrowed APIs
compatible; profile AST/table representations before introducing a preparser.
