# Small-script preparation

Base: b37f81a8; lane agent/prep-wall. Goal: each small script at or below
QuickJS-NG compile-only. **Not yet achieved.** Emission policy and deferred
native contexts were not changed. Unit format, cache identity, descriptor
order, relocation offsets and recipe call IDs are unchanged.

## Changes and cost model

- The recipe ABI call index is immutable and process-wide, bounded by the
  fixed CALLS vocabulary. This replaces a linear vocabulary search per call.
  One paired release sample: dom-shim 6.266M -> 6.215M CLI instructions;
  Bowser 6.269M -> 6.208M. Other scripts gained little from this alone.
- Static UTF-16 prefix placement copies contiguous words on little-endian
  hosts; big-endian hosts retain explicit LE conversion. ASCII names use
  exact-size stores. Short ASCII name lookups probe a 128-byte stack buffer
  before allocating bytes. Unicode and long-name fallbacks remain general.
  The existing per-emission UTF-8/address cache still owns distinct spellings.
- Descriptor IDs and fixed-stride site offsets follow the already-sorted
  active order: two temporary hash indexes and their lookups are removed.
- Independent requests carry no prior canonical names. They now skip the
  empty canonical-name layer and lookup dependency tracking, including its
  hash set, sorted scratch vector and filtering. Requests with prior names
  keep the complete dependency tracking path.
- Consolidation moves name buffers into the returned unit after copying data,
  rather than cloning them. Raw segment buffers are released during copying.
  The canonical byte-key map and final contiguous data copy still remain.

An isolated bulk-copy/ownership step (before short stack probes/index removal
and dependency pruning), medians of three Bowser runs: dom-shim
6.226M -> 5.768M (-7.36%), intersection 3.620M -> 3.506M (-3.14%),
network 9.550M -> 9.304M (-2.58%), spf 27.238M -> 26.701M (-1.97%),
webcomponents 42.715M -> 41.492M (-2.86%).

## Final paired measurements

Release tier0_prepare, built only through scripts/agent-cargo.sh. Driver:
bench/tier0/prepare-measure.py --phases=total --details=none; CPU 12,
three source-cold processes per binary/configuration, cached runtime, one
compiler thread. Table is Bowser; both CLI and Bowser receipts are in
target/prep-wall/s4/final-measure/results.json. Wall times are noisy.

| Script | Before | After | QuickJS-NG | After vs QJS |
| --- | ---: | ---: | ---: | ---: |
| floor.js | 195.335K | 192.106K | 24.579K | +681.6% |
| dom-shim.js | 6.260M | 5.476M | 2.460M | +122.6% |
| intersection-observer.min.js | 3.610M | 3.407M | 3.165M | +7.7% |
| inline2.js | 3.023M | 3.012M | 4.822M | -37.5% |
| scheduler.js | 5.603M | 5.397M | 5.139M | +5.0% |
| network.js | 9.535M | 9.109M | 9.077M | +0.4% |
| spf.js | 27.242M | 26.294M | 25.448M | +3.3% |
| webcomponents-sd.js | 42.712M | 41.095M | 45.752M | -10.2% |
| base.js | 1070.103M | 1049.583M | 1587.878M | -33.9% |

The one-statement floor was initially 0.195–0.198M instructions against
QuickJS's 0.0246M. It is too small to explain dom-shim's multi-million gap.
The total windows include snapshot/key creation, preparation, shared-module
lookup and independent linking; runtime/engine creation and file I/O are out.

## Attribution and next owner

Single baseline phase samples, Bowser (M instructions; windows overlap):

| Script | Parse | Scopes | Catalog | Reachable emission | Setup | Link |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| dom-shim | 0.406 | 0.260 | 0.480 | 0.483 | 2.425 | 0.546 |
| intersection | 0.438 | 0.333 | 0.347 | 0.938 | — | — |
| network | 1.326 | 1.041 | 1.045 | 2.700 | 1.932 | 0.540 |
| spf | 3.622 | 3.092 | 3.237 | 8.146 | 5.315 | 1.470 |
| base.js | 207.244 | 154.705 | 161.179 | 242.970 | 157.355 | 51.572 |

Dom-shim additionally spends 0.571M emitting its root; the others' root
emission windows are only 0.007–0.009M. Baseline total instructions/byte:
network 665, spf 708, webcomponents 541, base 403. This is source-dependent
work, not a large constant runtime allocation. Reachable function emission
alone is larger than the original network/spf gaps (0.47M/1.79M): lazy-emit
has sufficient budget to close those gaps, but these samples do not prove
that changing emission policy alone can close dom-shim's gap.

A temporary probe ran 100 preparations of dom-shim under perf record.
486 worker samples after filtering: malloc/copy/free/realloc dominate;
UTF-16 flat-map growth, string/address map insertion and direct emission
are visible. This is a repeated-work attribution profile, not a cold timing
comparison. The temporary example was removed. Early controlled recordings
under-sampled the worker; those are not used for attribution.

## Memory and verification

There is less allocation/copy traffic, not a demonstrated RSS saving.
Two alternating cached-runtime whole-process dom-shim peak-RSS samples:
before 65,052/65,880 KiB; after 66,888/66,160 KiB. Fixed runtime/compiler
memory and allocator retention dominate this measurement. The ABI index
adds bounded process memory; no new source, Store or request roots persist.
Assembly shows unrolled ASCII stores; prefix copies use contiguous data.
Probe text grows 3,380 bytes; bss grows 1,000 bytes. Unit sizes are checked
against the paired receipt; shared native entry text stays 4,096 bytes.

Final focused direct-preparation tests: 2 pass. Linked and independent
corpora at inf and 2: 14 cases each, both compiler configurations, all pass;
independent inf preserves its no-native assertion. Filter:
oxc-preparation-names,oxc-source-positions,tier0-factory,tier0-linked-units,
tier0-syntax. Three linked layout/namespace/restore tests pass. Ordinary
oxc-preparation-names passes default and unoptimized (2 cases).

Integrator Test262 selections: language/expressions/object,
language/expressions/function, language/expressions/arrow-function,
language/expressions/class, language/eval-code.
No checkpoint gates or Test262 campaigns were run. A mistakenly unfiltered
library run was stopped; focused checks above were then run correctly.
Pre-existing Cargo.lock ordering change remains uncommitted.

Next: integrator lane-check; then coordinate measured emission budgets with
lazy-emit. Remaining recurring costs include eager body emission, static
name/catalog construction, source hashing, canonical byte-key ownership,
final data consolidation, relocation and guest name registration.
