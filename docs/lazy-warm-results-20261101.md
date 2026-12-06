# Lazy warm-path results, 2026-11-01

The candidate reduces retired user instructions for learned-native lazy execution
by **6.80% on Base** and **5.23% on Network** against the shipping reference.
Acorn is not fixed: its lazy instruction count increases by about **0.012%**.
Lazy still uses **3.75%, 2.77%, and 0.91%** more instructions than the candidate's
own eager mode on Base, Network, and Acorn respectively. These are bounded
application results, not a universal advantage or a change to compiler defaults.

Instruction counts are the primary metric. Time, cycles, CPU and full peak RSS
remain recorded as secondary context because the host was not consistently
quiet. Warm comparisons use complete same-window cohorts; the cold instruction
analysis explicitly retains its interrupted and contended cohort labels.

## Source and scope

Measurements compare shipping source `9ef884f11cc8db1472227d30c2877ec60f49fc9c`
(release SHA256 `6a25305093491fa8d29c6b8cd1000db85a6d3c068b64d4e9d4330b827fecead9`)
with candidate `b712cbf677952031ebeaf7f78fa392b7f8daa550`
(release SHA256 `fc3e7d81b16d1dd1e89d2a6e17b0cb2b451ff9d88224addc2f22aeac8b123474`).
Every measured engine executes the same frozen v3 classic-script input and
checks the same output, stage order, iteration count and digest.

The candidate combines these production changes:

- Native type registration delays speculative type copies until a miss and
  borrows unchanged singleton keys. Exact type identity, ownership, reference
  counts and validation remain in place.
- Instance startup selects code already owned by the instance's Module instead
  of repeating two registry lookups for each defined function reference. The
  private-debug-code policy retains its existing lookup path. The final view
  borrows code without adding a retained Module cache.
- Runtime import lookup reuses bounded, Store/runtime-specific export handles
  and argument storage. It caches handles rather than mutable export values.
- Canonical-name linking reuses immutable hash work and reserves bounded index
  headroom. Exact positive/negative dependency checks and conservative fallback
  paths remain.
- Closure creation can use an already installed body without compiling a
  missing one; guarded direct calls can recover targets through inherited
  canonical names. General trampolines, scopes and fresh closure identity remain.

The approximately **16.5 KiB positive-name memo prototype is excluded** from
`b712`. Its representative benefit remained unproven after the combined screen;
the prototype and its measurements remain preserved separately. The StringPool
optimization is also deferred; no new environ vendor package was added.

See the implementation notes for [native metadata and startup](lazy-warm-native-20261101.md),
[imports](lazy-warm-imports-20261101.md), and
[canonical names](lazy-warm-names-20261101.md).

Offscript remains eager by default. The measured lazy mode is explicitly requested;
Full bootstrap, the existing quick body tier and 64 KiB batches are unchanged.
No eager-profile training is introduced.

## Same-window shipping warm comparison

Each cell retains five interleaved fresh processes on CPU 9, with the controller
on CPU 0 and a 4 GiB/swap-zero scope. Normal rows disable timing/load/native
logging. Logged before/after visits prove native hits with zero compiler
attempts, and complete cache contents remain unchanged. Quiet-process hits are
inferred from those brackets and cache checks, not directly observed through
logging in each timed process. Candidate population is separate setup.

| Case | Shipping eager instructions | Candidate eager | Shipping lazy instructions | Candidate lazy | Lazy change | Candidate lazy/eager overhead |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Network | 50.276 M | 47.626 M | 51.643 M | 48.943 M | −5.23% | +2.77% |
| Base | 279.627 M | 265.623 M | 295.707 M | 275.593 M | −6.80% | +3.75% |
| Acorn | 22.993505 G | 22.999069 G | 23.205361 G | 23.208234 G | +0.012% | +0.91% |

The Base eager/lazy gap narrows from 16.081 M to 9.970 M instructions, about
38%, but is not closed. Acorn remains dominated by work outside the small
native-request overhead targeted here. Its fixture parses jQuery four times
with locations, ranges, tokens and comments, then checks a structural/token
checksum; it retains its first AST throughout in every engine. Browser fixtures
use an inert normalized shim, not a running browser/network/layout environment.

The zero-request input is a measurement control, not a target-program win.
All five values, ranges, user/system CPU, cycles, RSS and entry/library/result/
verification/later-work/done/exit milestones remain in the warm artifacts.

## Cold instruction qualification

All **59 valid collected normal-protocol instruction samples** are retained, giving 3–4
observations in every one of 18 cells. The analysis combines two interrupted
cohorts, including one observer-rejected row independently revalidated as a
contended instruction sample. No valid count or outlier from that protocol was discarded; control and setup
observations remain preserved separately.
This is **not a completed quiet three-repetition latency qualification**.

Each visit has a fresh application cache. `all_empty` includes runtime, source
and native compilation/publication. `runtime_only` has exact own-build runtime
artifacts but no program/source/batch artifacts. Neither state claims an OS
cache flush or physical-disk coldness.

| Case / state | n ref/E/L | Shipping lazy G instructions | Candidate lazy G | Candidate eager G | Lazy vs shipping lazy | Lazy vs own eager |
| --- | ---: | ---: | ---: | ---: | ---: | ---: |
| Network / all_empty | 3/3/3 | 46.946143 | 46.946045 | 47.069500 | −0.000% | −0.262% |
| Network / runtime_only | 3/3/3 | 4.111889 | 4.109300 | 4.230195 | −0.063% | −2.858% |
| Base / all_empty | 4/3/4 | 204.421087 | 204.479934 | 305.341989 | +0.029% | −33.032% |
| Base / runtime_only | 4/4/4 | 161.603585 | 161.662455 | 262.487699 | +0.036% | −38.411% |
| Acorn / all_empty | 3/3/3 | 74.849120 | 74.864913 | 75.445479 | +0.021% | −0.770% |
| Acorn / runtime_only | 3/3/3 | 32.001405 | 32.015747 | 32.604826 | +0.045% | −1.807% |

Here n is shipping lazy / candidate eager / candidate lazy. Across all six
combinations, candidate lazy medians are within **0.063%** of
shipping lazy. Base uses **33–38% fewer instructions than candidate eager**.
Exact prestates, source/binary/input identities, outputs and raw counter events
were revalidated. Source-cold work in normal logging-off rows is inferred from
that prestate. Separately logged controls prove source/native compilation and
reconcile 128 actual native misses and 128 compiler attempts; their counts are
excluded from the primary table. Those traces do not become per-process traces
for the separate logging-off rows.

Timing, cycles and RSS retain their cohort/contention labels. Cold peak RSS
includes compilation plus application execution and retention; it is not an
isolated compiler peak, JS heap measurement or steady-runtime memory result.

## Same-window stock QuickJS-ng comparison

This separate five-process-per-cell comparison uses the same v3 inputs and
final Offscript release against standard, unpatched QuickJS-ng 0.16.2: source tree
`be7aaa16bbe96f785db3d92980817d71594343e0`, binary SHA256
`fdad083813a5c57dacc58f4ec3e82daeec8d3a5619965b5bb508e2dc2f7ef3be`.
NG runs `--script` and parses/compiles source per fresh process. Offscript loads
learned native artifacts. No persistent NG bytecode artifact is loaded by this
control, so it does not establish an advantage over the separately preserved
known-bytecode control or compare first-ever compilation costs.

| Case | Offscript eager instructions | Offscript lazy | Stock NG | Lazy/NG instruction ratio | Lazy / NG peak MiB |
| --- | ---: | ---: | ---: | ---: | ---: |
| Network | 47.626 M | 48.942 M | 22.168 M | 2.208× | 25.484 / 3.953 |
| Base | 265.623 M | 275.580 M | 1.909502 G | 0.144× | 64.121 / 35.004 |
| Acorn | 22.999064 G | 23.208233 G | 21.143308 G | 1.098× | 438.348 / 152.707 |

Base lazy uses 85.57% fewer instructions under this cache model. NG uses fewer
instructions on Network and Acorn and **much less resident memory in every
case**. Time and RSS remain secondary context, not a latency-winner headline.
All five ranges, raw rusage, milestones and cache footprints are retained.
The bounded build observer recorded 210 polls, no detected builds/errors and a
0.515 s maximum gap; it is sampled observation, not an exhaustive process trace.

## Costs that remain

The diagnostic on production83 measured 44.952 M gross Base request
instructions: map work 20.589 M, including metadata decode 11.990 M and type
registration 6.680 M; instance creation 11.778 M, including startup 10.544 M.
These are **inclusive gross phase costs**, measured on an earlier diagnostic
build. Parents and children must not be added, or equated to the final net
eager/lazy gap. Final `b712` has whole-process measurements, not a fresh claim
that every earlier phase was eliminated or retimed.

Native module/instance metadata, exact guards, type canonicalization, function
location queries, table/reference initialization and guest work remain. The
StringPool census finds only 3,275 avoidable repeated hash calls over about
78 KiB in the measured Base pools; it does not attribute the entire 11.990 M
decode phase to that opportunity.

Retained memory also counts:

- Import reuse is bounded to 1,024 entries and 64 KiB of names per Store/runtime;
  retained argument capacity above 1,024 values is dropped. An earlier a745
  census measured 559 entries, capacity 896, 14,079 name bytes and argument
  capacity 343 with 32-byte Extern values. That is not a fresh b712 census or
  an exact RSS attribution.
- Name-index headroom adds at most 64 KiB of linear payload. New-name hashes
  use four request-local bytes per name. The positive memo is absent.
- Registered code, types, tables and instances still live as required by their
  Store. Borrowing stable metadata avoids temporary work, not all retention.

RSS is sensitive to file-backed residency. A separate unsampled control held
the startup binary and all artifact bytes fixed: eager peak RSS was 68.871 MiB
with original cache files versus 62.645 MiB with fresh files. Logged end
anonymous residency stayed 20.0 MiB; file-backed residency changed from
49.4/49.1 to 43.2/43.0 MiB. This supports a cache-associated file-residency
effect, but does not identify the OS mechanism or exactly decompose every
normal peak. Original observations remain retained and full RSS still counts.
Logical cache bytes and SHA-deduplicated native payload bytes are not unique
physical reflink storage, write traffic or resident pages.

## Evidence

The [published evidence manifest](https://github.com/jeromegn/ferro/blob/736311619d94c3303065fb084d4d37f46c12b001/lazy-warm-fix-20261101-v1-manifest.json)
indexes the source bundle and archived evidence with per-member digests.
Artifact IDs below are paths relative to `$OFFSCRIPT_AGENT_ROOT` after restore;
they do not depend on a developer's absolute checkout path.

| Evidence | Artifact ID |
| --- | --- |
| Final shipping warm report and all five-value spreads | `lazy-warm-fix-20261101/measurements/final-shipping-warm-v1/` |
| Final stock NG report, milestones, footprints and observer | `lazy-warm-fix-20261101/measurements/final-quickjs-v2/` |
| All 59 cold instruction rows, medians/ranges and cohort labels | `lazy-warm-fix-20261101/measurements/final-cold-instruction-analysis/` |
| Earlier native phase counters | `lazy-warm-fix-20261101/native-profile/measure-fd55715f-v1/` |
| Source/dependency cost bounds | `lazy-warm-fix-20261101/metadata/string-pool-count-and-footprint.md` |
| Import overlap/retention census | `lazy-warm-fix-20261101/measurements/census-combined-a745-v1/` |
| Same-binary, unsampled original-file/fresh-file control | `lazy-warm-fix-20261101/measurements/startup-cache-inode-control-v1/` |
| Sampled memory diagnostics and capture-gap limits | `lazy-warm-fix-20261101/measurements/startup-memory-83-055-v1/` |
| Focused source reviews and final source manifest | `lazy-warm-fix-20261101/reviews/` |

Instruction counters are `instructions:u` from the unchanged launcher/engine
process tree, including common helper work without subtraction. Application counter
availability is 100% at perf CSV printed precision, not a full-precision
enabled-time claim. Detailed source/build/helper/input identities and all
attempted rows remain with each artifact. Gate outcomes are separate from
these application measurements.

## Qualification status

Forced-lazy qualification completed all 22,946 selected variants with exact
status agreement against both source-equivalent baselines: 22,906 passes,
36 inherited runtime failures and four inherited unsupported cases. Two
fresh-process cache replays passed all 64 variants each and produced 140 native
hits with zero translations. The raw request/key/placement multisets matched
the candidate's own population. The evidence distinguishes observed lazy
requests from any unmarked successful whole-module fallback.

The normal queue also passed 185 library tests (14 intentionally ignored),
490 JavaScript regressions across default/unoptimized configurations and
56 native integration tests. Its optimized Test262 sample covered 559
variants and its targeted selection covered 22,946, with no passing-status
regressions. Final complete report snapshots are identified in
`final-report-index.json`; earlier incomplete atomic snapshots remain preserved.

The unchanged merge queue completed on its first performance attempt. All
34 comparisons passed, including all 21 required non-timing checks. Execution
instructions remained within 0.0042% of the reference on the six steady-state
Zoo workloads; compilation instructions decreased by 0.029–0.057%. Every Wasm
output size was unchanged, and string-append instruction scaling was 4.01572
against the 4.5 limit.

Per the instruction-primary decision, correctness, execution instructions (3%),
compilation instructions (15%), output size (2%) and instruction scaling remained
binding. Only named score/compile-seconds metrics were secondary. All timed
comparisons also passed their recorded thresholds, so no exception was actually
needed. Raw timings and comparisons are retained. See artifact
`lazy-warm-fix-20261101/final-instruction-merge-gate-b712cbf6/`, including
`non-time-audit.json` and `independent-final-gate-review.json`.

The qualified runtime merged as
`d278d25a3ff56ea10bb44f3b87d7dd211e1c064b`. Its complete tracked tree equals
reviewed candidate `b712`, and its ordinary release executable is byte-identical
to the measured `fc3e7d81…` release (87,116,936 bytes). The status ledger and
golden target were advanced by the queue. This results document adds no
runtime or default change.

The immutable performance checkpoint above precedes the final correctness
runs. Their final supplement is named
`lazy-warm-fix-20261101-v2-final-manifest.json` on branch
`backup/recovery-20261031`; restore the listed artifact IDs from that supplement.
The full qualification is under `lazy-warm-fix-20261101/qualification-b712cbf6/`.
